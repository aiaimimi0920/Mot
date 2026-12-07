package store

import "fmt"

// Reject corrupt persistent records before rebuilding indexes or sanitizing
// restart state; neither operation may dereference untrusted null entries.
func validateLedgerRecords(d *HubStoreData) error {
	for key, rec := range d.Slots {
		if rec == nil {
			return fmt.Errorf("slots[%q] must not be null", key)
		}
	}
	for key, rec := range d.SlotViews {
		if rec == nil {
			return fmt.Errorf("slot_views[%q] must not be null", key)
		}
	}
	for key, rec := range d.Sessions {
		if rec == nil {
			return fmt.Errorf("sessions[%q] must not be null", key)
		}
	}
	for key, rec := range d.Queues {
		if rec == nil {
			return fmt.Errorf("queues[%q] must not be null", key)
		}
	}
	return nil
}
