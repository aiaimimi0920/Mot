package hub_test

import (
	"bytes"
	"encoding/json"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/server"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func TestCompletionCommitHTTP(t *testing.T) {
	for _, mode := range []string{"healthy", "transient", "persistent"} {
		t.Run(mode, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "ledger.json")
			p, err := store.NewPersistencePort(path)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() {
				// Stop the background flusher before TempDir removes the ledger.
				// In the persistent fault case the staging-path blocker remains.
				if err := p.Close(); err != nil && mode != "persistent" {
					t.Errorf("close fixture ledger: %v", err)
				}
			})
			cfg := hub.DefaultConfig()
			cfg.AutoApproveScope = true
			origin := &fakeOrigin{handler: func(r model.OriginExecuteRequest) model.OriginExecuteReply {
				if mode != "healthy" {
					// Occupy only this test's atomic-write staging filename, after dispatch.
					if err := os.Mkdir(path+".tmp", 0700); err != nil {
						t.Fatal(err)
					}
				}
				return model.OriginExecuteReply{ExecutionID: r.ExecutionID, State: "succeeded", EffectSummary: map[string]any{"marked": true}}
			}}
			e := hub.NewEngine(cfg, p, origin, nil, nil)
			caps := []model.CapabilityEntry{{MethodID: "#01", Name: "mark", PermittedActors: []string{"companion"}, DefaultPolicy: "allow", ParamsSchema: map[string]any{"type": "object"}}}
			digest, err := jcs.DigestSHA256("g2a.cap.v1", caps)
			if err != nil {
				t.Fatal(err)
			}
			if ge := e.HandleOriginCapabilities(model.OriginCapabilitiesPayload{SlotID: "lab", RoleKind: "companion", BillingMode: "player_metered", CapabilityTableDigest: digest, Capabilities: caps, OriginExecuteURL: "mem://fixture"}); ge != nil {
				t.Fatal(ge)
			}
			if ge := e.HandleOriginSync(model.OriginSyncFrame{SlotID: "lab", Epoch: 1, Rev: 1, Mode: "full", UpsertedMethods: []model.ActiveMethodGrant{{MethodID: "#01", Actor: "companion", Readiness: "ready"}}}); ge != nil {
				t.Fatal(ge)
			}
			a, ge := e.HandleSessionAuthorize(model.WireVersion, "test-core", model.AuthorizeRequest{SlotID: "lab"})
			if ge != nil {
				t.Fatal(ge)
			}
			handler := server.NewCoreHandler(e, server.AuthRegistry{CoreTokens: map[string]string{"fixture": "test-core"}})
			qid := "original-" + mode
			call := func(op string, payload any, unknown bool) {
				t.Helper()
				body, err := json.Marshal(map[string]any{"g2a_version": model.WireVersion, "request_id": "r-" + op, "session_id": a.SessionID, "operation": op, "payload": payload})
				if err != nil {
					t.Fatal(err)
				}
				req := httptest.NewRequest("POST", "/g2a/v1/core", bytes.NewReader(body))
				req.Header.Set("Authorization", "Bearer fixture")
				w := httptest.NewRecorder()
				handler.ServeHTTP(w, req)
				var v struct {
					Acceptance model.AcceptanceState
					Error      *model.G2AError
					Result     *model.QueueReceipt
				}
				if err := json.Unmarshal(w.Body.Bytes(), &v); err != nil {
					t.Fatal(err)
				}
				t.Logf("%s HTTP %d acceptance=%s error=%v result=%+v calls=%d", op, w.Code, v.Acceptance, v.Error, v.Result, len(origin.calls))
				if len(origin.calls) != 1 {
					t.Fatal("expected exactly one Origin call")
				}
				if unknown {
					if w.Code != 504 || v.Acceptance != model.AcceptanceUnknown || v.Result != nil || v.Error == nil || v.Error.Code != model.ErrOutcomeUnknown || !strings.Contains(v.Error.Message, qid) {
						t.Fatal("expected outcome_unknown with original queue ID")
					}
				} else if w.Code != 200 || v.Error != nil || v.Acceptance != model.AcceptanceAccepted || v.Result == nil || v.Result.QueueID != qid || v.Result.QueueState != "completed" || len(v.Result.StepReceipts) != 1 || v.Result.StepReceipts[0].State != "succeeded" || v.Result.StepReceipts[0].EffectSummary["marked"] != true {
					t.Fatal("missing committed effect")
				}
			}
			query := model.QueueIDPayload{QueueID: qid}
			call("queue.submit", model.MethodCallQueue{QueueID: qid, Epoch: 1, BasedOnRev: 1, Trigger: "player_command", Steps: []model.QueueStep{{StepIndex: 0, Actor: "companion", MethodID: "#01"}}}, mode != "healthy")
			diskState := func() string {
				t.Helper()
				b, err := os.ReadFile(path)
				if err != nil {
					t.Fatal(err)
				}
				var d store.HubStoreData
				if err := json.Unmarshal(b, &d); err != nil {
					t.Fatal(err)
				}
				r := d.Queues[store.QueueKey(a.SessionID, qid)]
				if r == nil {
					t.Fatal("missing original queue")
				}
				if r.State == "completed" && (len(r.StepReceipts) != 1 || r.StepReceipts[0].State != "succeeded" || r.StepReceipts[0].EffectSummary["marked"] != true) {
					t.Fatal("missing durable step effect")
				}
				return r.State
			}
			if mode != "healthy" {
				if diskState() != "running" {
					t.Fatal("failed commit changed disk state")
				}
				if mode == "transient" {
					if err := os.Rename(path+".tmp", path+".unblocked"); err != nil {
						t.Fatal(err)
					}
				}
			}
			for i := 0; i < 2; i++ {
				call("queue.query", query, mode == "persistent")
			}
			want := "completed"
			if mode == "persistent" {
				want = "running"
			}
			if got := diskState(); got != want {
				t.Fatalf("disk=%s want=%s", got, want)
			}
		})
	}
}
