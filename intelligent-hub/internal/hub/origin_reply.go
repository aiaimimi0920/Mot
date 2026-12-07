package hub

import (
	"encoding/json"

	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/jcs"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
)

// Both direct HTTP and outbound streams cross the same execution trust boundary.
// An invalid or misattributed response cannot establish either success or failure.
func validateOriginReply(env OutboundReplyEnvelope, requestID, executionID string, httpStatus int) (model.OriginExecuteReply, *model.G2AError) {
	var zero model.OriginExecuteReply
	unknown := func(message string) (model.OriginExecuteReply, *model.G2AError) {
		return zero, model.NewError(model.ErrOutcomeUnknown, 504, message)
	}
	if env.G2AVersion != model.WireVersion || requestID == "" || env.RequestID != requestID {
		return unknown("Origin reply version or request_id does not match request")
	}
	switch env.Acceptance {
	case model.AcceptanceUnknown:
		return unknown("Origin reports an unresolved execution outcome")
	case model.AcceptanceNotAccepted:
		if env.Error == nil || env.Error.Code == "" || env.Error.HTTPStatus < 400 || env.Error.HTTPStatus >= 600 ||
			(httpStatus != 0 && httpStatus != env.Error.HTTPStatus) {
			return unknown("Origin rejection envelope is inconsistent")
		}
		return zero, env.Error
	case model.AcceptanceAccepted:
		if env.Error != nil || (httpStatus != 0 && (httpStatus < 200 || httpStatus >= 300)) {
			return unknown("Origin acceptance envelope is inconsistent")
		}
	default:
		return unknown("Origin reply has an invalid acceptance state")
	}
	if err := jcs.ValidateStrictJSONBytes(env.Result); err != nil {
		return unknown("Origin result is not strict JSON")
	}
	var result model.OriginExecuteReply
	if err := json.Unmarshal(env.Result, &result); err != nil || executionID == "" || result.ExecutionID != executionID {
		return unknown("Origin result execution_id does not match request")
	}
	switch result.State {
	case "executing", "succeeded", "failed", "cancelled":
		return result, nil
	default:
		return unknown("Origin result has an invalid execution state")
	}
}
