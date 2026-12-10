package store

import "github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"

// ReserveQueueStep commits the execution ID, receipt state and consumption
// together, before the caller invokes the Origin. The prepare callback must
// only read the ledger and return a non-empty ID only for a valid reservation.
func ReserveQueueStep[T any](p *PersistencePort, sessionID, queueID string, stepIndex int, prepare func(*HubStoreData) (T, string)) (T, *model.G2AError) {
	p.mu.Lock()
	defer p.mu.Unlock()

	out, executionID := prepare(p.data)
	if executionID == "" {
		return out, nil
	}

	sess := p.data.Sessions[sessionID]
	rec := p.data.Queues[QueueKey(sessionID, queueID)]
	receipt := &rec.StepReceipts[stepIndex]
	previousID, previousState, previousConsumption := rec.CurrentExecutionID, receipt.State, sess.ConsumptionUsed
	rec.CurrentExecutionID = &executionID
	receipt.State = "executing"
	sess.ConsumptionUsed++

	if p.filePath != "" {
		if err := p.persistLocked(); err != nil {
			// Only these three fields changed; preserve all other live state and
			// any dirty flag from earlier volatile updates.
			rec.CurrentExecutionID, receipt.State, sess.ConsumptionUsed = previousID, previousState, previousConsumption
			var zero T
			return zero, model.NewError(model.ErrUnavailable, 503, "Failed to persist ledger")
		}
		p.dirty = false
	}
	return out, nil
}
