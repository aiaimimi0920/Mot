package hub_test

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/hub"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

func boundOriginReply(requestID, executionID, change string) hub.OutboundReplyEnvelope {
	reply := hub.OutboundReplyEnvelope{
		G2AVersion: model.WireVersion, RequestID: requestID,
		Acceptance: model.AcceptanceAccepted,
	}
	state := "succeeded"
	switch change {
	case "version":
		reply.G2AVersion = "invalid"
	case "request_id":
		reply.RequestID = "another-request"
	case "execution_id":
		executionID = "another-execution"
	case "state":
		state = "completed"
	case "acceptance":
		reply.Acceptance = "invalid"
	case "unknown":
		reply.Acceptance = model.AcceptanceUnknown
	case "accepted_error":
		reply.Error = model.NewError(model.ErrPermissionDenied, 403, "inconsistent")
	}
	reply.Result, _ = json.Marshal(model.OriginExecuteReply{ExecutionID: executionID, State: state})
	if change == "duplicate_result" {
		reply.Result = json.RawMessage(`{"execution_id":"another","execution_id":"` + executionID + `","state":"succeeded"}`)
	}
	return reply
}

func TestHTTPOriginReplyBindsRequestExecutionAndState(t *testing.T) {
	for _, change := range []string{"valid", "version", "request_id", "execution_id", "state", "acceptance", "unknown", "accepted_error", "http_status", "duplicate_result"} {
		t.Run(change, func(t *testing.T) {
			srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				var env model.RequestEnvelope
				if err := json.NewDecoder(r.Body).Decode(&env); err != nil {
					t.Error(err)
					return
				}
				if change == "http_status" {
					w.WriteHeader(http.StatusInternalServerError)
				}
				_ = json.NewEncoder(w).Encode(boundOriginReply(env.RequestID, "exec", change))
			}))
			defer srv.Close()
			reply, err := hub.NewHTTPOriginClient("").Execute(srv.URL, model.OriginExecuteRequest{ExecutionID: "exec", Kind: "invoke"})
			if change == "valid" {
				if err != nil || reply.ExecutionID != "exec" || reply.State != "succeeded" {
					t.Fatalf("valid reply rejected: %+v %v", reply, err)
				}
			} else if err == nil || err.Code != model.ErrOutcomeUnknown {
				t.Fatalf("invalid response must remain outcome_unknown: %+v %v", reply, err)
			}
		})
	}
}

func TestStreamOriginReplyUsesSameBindingChecks(t *testing.T) {
	for _, change := range []string{"valid", "version", "request_id", "execution_id", "state", "acceptance", "unknown", "accepted_error", "duplicate_result"} {
		t.Run(change, func(t *testing.T) {
			broker := hub.NewOriginOutboundStreamBroker(50 * time.Millisecond)
			requests, unsub := broker.SubscribeSlot("slot")
			defer unsub()
			done := make(chan *model.G2AError, 1)
			go func() {
				_, err := broker.DispatchOverStream(model.OriginExecuteRequest{SlotID: "slot", ExecutionID: "exec", Kind: "invoke"})
				done <- err
			}()
			var request model.RequestEnvelope
			select {
			case request = <-requests:
			case <-time.After(time.Second):
				t.Fatal("no outbound stream request")
			}
			delivered := broker.DeliverReply(boundOriginReply(request.RequestID, "exec", change))
			if change == "request_id" && delivered {
				t.Fatal("unrelated request_id matched waiter")
			}
			select {
			case err := <-done:
				if change == "valid" && err != nil {
					t.Fatal(err)
				}
				if change != "valid" && (err == nil || err.Code != model.ErrOutcomeUnknown) {
					t.Fatalf("invalid stream response did not remain unknown: %v", err)
				}
			case <-time.After(time.Second):
				t.Fatal("stream result never settled")
			}
		})
	}
}

func TestMisboundRepliesKeepQueueUnresolvedForOriginalIDReconciliation(t *testing.T) {
	_, p, _, sid, queue := queueFixture(t, "", "allow", nil)
	var mu sync.Mutex
	var executions []string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var env model.RequestEnvelope
		var execute model.OriginExecuteRequest
		_ = json.NewDecoder(r.Body).Decode(&env)
		_ = json.Unmarshal(env.Payload, &execute)
		mu.Lock()
		executions = append(executions, execute.ExecutionID)
		mu.Unlock()
		_ = json.NewEncoder(w).Encode(boundOriginReply(env.RequestID, execute.ExecutionID, "execution_id"))
	}))
	defer srv.Close()
	_, err := store.Atomic(p, func(d *store.HubStoreData) (bool, *model.G2AError) {
		d.Slots["slot-queue"].OriginExecuteURL = srv.URL
		return true, nil
	})
	if err != nil {
		t.Fatal(err)
	}
	eng := hub.NewEngine(hub.DefaultConfig(), p, hub.NewHTTPOriginClient(""), nil, nil)
	if _, err := eng.HandleQueueSubmit("core-queue", sid, queue); err == nil || err.Code != model.ErrOutcomeUnknown {
		t.Fatalf("misbound execution was treated as settled: %v", err)
	}
	receipt, err := eng.HandleQueueQuery("core-queue", sid, queue.QueueID)
	if err != nil || receipt.QueueState != "running" || receipt.StepReceipts[0].State != "executing" {
		t.Fatalf("unresolved queue lost reconciliation state: %+v %v", receipt, err)
	}
	mu.Lock()
	defer mu.Unlock()
	if len(executions) != 2 || executions[0] == "" || executions[0] != executions[1] {
		t.Fatalf("reconciliation retry changed execution identity: %v", executions)
	}
}
