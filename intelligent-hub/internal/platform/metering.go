package platform

import (
	"log"
	"time"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/providerbridge"
)

func (g *Gateway) StartMeteringWorker(stopCh <-chan struct{}) {
	lifecycleWake, unsubLifecycle := g.engine.SubscribeLifecycleWake()
	activityWake, unsubActivity := g.bridge.SubscribeActivityWake()
	go func() {
		defer unsubLifecycle()
		defer unsubActivity()
		ticker := time.NewTicker(1200 * time.Millisecond)
		defer ticker.Stop()
		for {
			select {
			case <-stopCh:
				return
			default:
			}
			g.runMeteringPass()
			select {
			case <-stopCh:
				return
			case <-lifecycleWake:
			case <-activityWake:
			case <-ticker.C:
			}
		}
	}()
}

func (g *Gateway) runMeteringPass() {
	// Auto-bind incoming online slots unless the active user explicitly unbound them.
	if user, prov, ok := g.store.DefaultActiveUserAndProvider(); ok {
		for _, sl := range providerbridge.InspectOnlineSlots(g.engine) {
			if !sl.PlayerOnline || g.isManuallyUnbound(sl.SlotID) || g.bridge.HasLiveBinding(sl.SlotID) {
				continue
			}
			_, _ = g.bridge.AttachSlot(providerbridge.AttachRequest{
				OnlyIfMissing:     true,
				SlotID:            sl.SlotID,
				TenantID:          user.UserID,
				UserID:            user.UserID,
				ProviderID:        prov.ProviderID,
				ProviderURL:       prov.BaseURL,
				ProviderAPIKey:    prov.APIKey,
				AllowInsecureHTTP: prov.AllowInsecureHTTP,
				HubID:             g.hubID,
				CoreID:            prov.ProviderID,
				CoreToken:         prov.ProviderID,
				PlannerMode:       prov.PlannerMode,
			})
		}
	}

	for _, b := range g.bridge.ListBindings() {
		if b.UserID != "" {
			g.meterBinding(b.SlotID)
		}
	}
}

// Failed pauses never mark the binding suspended. Preserve the cursor and
// retry on the next metering wake; keep credentials and commands out of logs.
func (g *Gateway) suspendBinding(b providerbridge.SlotBinding) bool {
	if b.State == "suspended" {
		return true
	}
	if err := g.bridge.SetBoundState(b, "suspended"); err != nil {
		log.Printf("[mot-platform] metering_suspend_unconfirmed after_seq=%d", b.LastMeteredSeq)
		return false
	}
	return true
}

func (g *Gateway) meterBinding(slotID string) {
	acts, b, err := g.bridge.ReadNewActivities(slotID)
	if b == nil || b.UserID == "" {
		return
	}
	if err != nil {
		if b.MeteringError != "" {
			g.suspendBinding(*b)
		}
		return
	}
	for _, act := range acts {
		if !act.Usage.UnusedCancellation(act.GoalStatus) {
			_, _, exhausted, err := g.store.ChargeUsage(
				b.UserID, b.ProviderID, b.SlotID, b.ProviderSessionID, act.Seq, act.Usage, act.IntentSummary,
			)
			if err != nil {
				g.bridge.MarkChargePending(*b, act.Seq)
				g.suspendBinding(*b)
				return
			}
			if exhausted {
				if !g.suspendBinding(*b) {
					return
				}
				b.State = "suspended"
			}
		}
		g.bridge.AcknowledgeActivity(b.SlotID, b.ProviderSessionID, act.Seq)
	}
	g.confirmDesktopActivities(*b, acts)
}
