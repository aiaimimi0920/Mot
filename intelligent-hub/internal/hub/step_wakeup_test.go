package hub

import (
	"testing"
	"time"
)

func TestPreparedStepWakeupRetainsBroadcastBeforeWait(t *testing.T) {
	var e Engine
	armed := e.prepareWakeup()
	e.broadcastWakeup()
	start := time.Now()
	e.awaitPreparedWakeup(armed, 25*time.Millisecond)
	if elapsed := time.Since(start); elapsed >= 5*time.Millisecond {
		t.Fatalf("waiting after a broadcast took %v; want <5ms", elapsed)
	}
	select {
	case <-armed:
	default:
		t.Fatal("broadcast did not close the prepared channel")
	}
	select {
	case <-e.prepareWakeup():
		t.Fatal("next probe received a stale wakeup")
	default:
	}
}
