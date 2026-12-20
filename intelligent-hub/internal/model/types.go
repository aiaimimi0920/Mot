package model

import "encoding/json"

const WireVersion = "0.0.1"

type AcceptanceState string

const (
	AcceptanceAccepted    AcceptanceState = "accepted"
	AcceptanceNotAccepted AcceptanceState = "not_accepted"
	AcceptanceUnknown     AcceptanceState = "unknown"
)

type ErrorCode string

const (
	ErrInvalidRequest        ErrorCode = "invalid_request"        // 400
	ErrInvalidArguments      ErrorCode = "invalid_arguments"      // 400
	ErrUnsupportedVersion    ErrorCode = "unsupported_version"    // 400
	ErrUnsupportedCapability ErrorCode = "unsupported_capability" // 400
	ErrUnauthenticated       ErrorCode = "unauthenticated"        // 401
	ErrPermissionDenied      ErrorCode = "permission_denied"      // 403
	ErrRevoked               ErrorCode = "revoked"                // 403
	ErrNotFound              ErrorCode = "not_found"              // 404
	ErrStaleContext          ErrorCode = "stale_context"          // 409
	ErrConflict              ErrorCode = "conflict"               // 409
	ErrConfirmationRequired  ErrorCode = "confirmation_required"  // 409
	ErrResourceLimit         ErrorCode = "resource_limit"         // 429
	ErrUnavailable           ErrorCode = "unavailable"            // 503
	ErrOutcomeUnknown        ErrorCode = "outcome_unknown"        // 504
)

type G2AError struct {
	Code         ErrorCode         `json:"code"`
	HTTPStatus   int               `json:"http_status"`
	Message      string            `json:"message"`
	RetryAfterMs *int64            `json:"retry_after_ms,omitempty"`
	CooldownMs   *int64            `json:"cooldown_ms,omitempty"`
	FreshContext *ProjectedContext `json:"fresh_context,omitempty"`
}

func (e *G2AError) Error() string {
	return string(e.Code) + ": " + e.Message
}

func NewError(code ErrorCode, status int, msg string) *G2AError {
	return &G2AError{Code: code, HTTPStatus: status, Message: msg}
}

type RequestEnvelope struct {
	G2AVersion  string          `json:"g2a_version"`
	RequestID   string          `json:"request_id"`
	SessionID   *string         `json:"session_id,omitempty"`
	TimestampMs int64           `json:"timestamp_ms"`
	Operation   string          `json:"operation"`
	Payload     json.RawMessage `json:"payload"`
	Extensions  map[string]any  `json:"extensions,omitempty"`
}

type ReplyEnvelope struct {
	G2AVersion  string          `json:"g2a_version"`
	RequestID   string          `json:"request_id"`
	SessionID   *string         `json:"session_id,omitempty"`
	TimestampMs int64           `json:"timestamp_ms"`
	Acceptance  AcceptanceState `json:"acceptance"`
	Result      any             `json:"result"`
	Error       *G2AError       `json:"error"`
}

type EventEnvelope struct {
	G2AVersion  string `json:"g2a_version"`
	EventID     string `json:"event_id"`
	SessionID   string `json:"session_id"`
	TimestampMs int64  `json:"timestamp_ms"`
	Event       string `json:"event"`
	Payload     any    `json:"payload"`
}

type CapabilityEntry struct {
	MethodID        string         `json:"method_id"`
	Name            string         `json:"name"`
	Description     string         `json:"description"`
	PermittedActors []string       `json:"permitted_actors"`
	ParamsSchema    map[string]any `json:"params_schema"`
	Sustained       bool           `json:"sustained"`
	RiskFlags       []string       `json:"risk_flags"`
	DefaultPolicy   string         `json:"default_policy"` // "allow" | "confirm" | "prohibit"
}

type TargetCandidate struct {
	TargetID         string  `json:"target_id"`
	Label            string  `json:"label"`
	Readiness        string  `json:"readiness"` // "ready" | "staged"
	PrerequisiteHint *string `json:"prerequisite_hint,omitempty"`
	ActorAnchor      *string `json:"actor_anchor,omitempty"`
	PlayerAnchor     *string `json:"player_anchor,omitempty"`
	AlertTag         *string `json:"alert_tag,omitempty"`
}

type ActiveMethodGrant struct {
	MethodID  string            `json:"method_id"`
	Actor     string            `json:"actor"`
	Readiness string            `json:"readiness"`
	Targets   []TargetCandidate `json:"targets"`
}

type MethodActorKey struct {
	MethodID string `json:"method_id"`
	Actor    string `json:"actor"`
}

type OriginExecuteRequest struct {
	SlotID      string         `json:"slot_id"`
	Epoch       int64          `json:"epoch"`
	Kind        string         `json:"kind"` // "invoke" | "cancel" | "deliver_chat"
	ExecutionID string         `json:"execution_id"`
	MethodID    *string        `json:"method_id,omitempty"`
	Actor       *string        `json:"actor,omitempty"`
	Args        map[string]any `json:"args"`
}

type OriginExecuteReply struct {
	ExecutionID   string         `json:"execution_id"`
	State         string         `json:"state"` // "executing" | "succeeded" | "failed" | "cancelled"
	EffectSummary map[string]any `json:"effect_summary,omitempty"`
	FailureReason *string        `json:"failure_reason,omitempty"`
}

type OriginCapabilitiesPayload struct {
	SlotID                string            `json:"slot_id"`
	RoleKind              string            `json:"role_kind"`    // "companion" | "independent_npc"
	BillingMode           string            `json:"billing_mode"` // "player_metered" | "developer_sponsored"
	CapabilityTableDigest string            `json:"capability_table_digest"`
	Capabilities          []CapabilityEntry `json:"capabilities"`
	OriginExecuteURL      string            `json:"origin_execute_url,omitempty"`
	GameInstanceID        string            `json:"game_instance_id,omitempty"`
	RoomID                string            `json:"room_id,omitempty"`
	FactionID             string            `json:"faction_id,omitempty"`
	PlayerID              string            `json:"player_id,omitempty"`
	Disabled              bool              `json:"disabled,omitempty"`
	MaxSessions           int               `json:"max_sessions,omitempty"`
	SharedCooldownMs      int64             `json:"shared_cooldown_ms,omitempty"`
	AllowlistedCores      []string          `json:"allowlisted_cores,omitempty"`
	AllowlistCriteriaURL  string            `json:"allowlist_criteria_url,omitempty"`
}

type OriginSyncFrame struct {
	SlotID              string                    `json:"slot_id"`
	Epoch               int64                     `json:"epoch"`
	Rev                 int64                     `json:"rev"`
	BaseRev             *int64                    `json:"base_rev,omitempty"`
	Mode                string                    `json:"mode"` // "full" | "delta"
	SignificantEvent    bool                      `json:"significant_event"`
	StateBrief          map[string]any            `json:"state_brief"`
	UpsertedMethods     []ActiveMethodGrant       `json:"upserted_methods"`
	RemovedMethods      []MethodActorKey          `json:"removed_methods"`
	SettledExecutions   []OriginExecuteReply      `json:"settled_executions"`
	VisualRef           map[string]any            `json:"visual_ref,omitempty"`
	AudioRef            map[string]any            `json:"audio_ref,omitempty"`
	AllowedTimelineTags []string                    `json:"allowed_timeline_tags,omitempty"`
	ExtensionsData      map[string]map[string]any   `json:"extensions_data,omitempty"`
	ColdSlices          map[string]ColdCatalogSlice `json:"cold_slices,omitempty"`
}

type ColdCatalogSlice struct {
	SliceKey    string           `json:"slice_key"`
	Title       string           `json:"title"`
	Description string           `json:"description,omitempty"`
	Tags        []string         `json:"tags,omitempty"`
	Entries     []map[string]any `json:"entries"`
}

type OriginColdSyncPayload struct {
	SlotID string                      `json:"slot_id"`
	Epoch  int64                       `json:"epoch"`
	Mode   string                      `json:"mode"` // "full" | "upsert"
	Slices map[string]ColdCatalogSlice `json:"slices"`
}

type ColdSliceDescriptor struct {
	SliceKey    string   `json:"slice_key"`
	Title       string   `json:"title"`
	Description string   `json:"description,omitempty"`
	Tags        []string `json:"tags,omitempty"`
	EntryCount  int      `json:"entry_count"`
}

type ContextQueryRequest struct {
	SliceKeys     []string `json:"slice_keys,omitempty"`
	Keywords      []string `json:"keywords,omitempty"`
	EntryIDs      []string `json:"entry_ids,omitempty"`
	LimitPerSlice int      `json:"limit_per_slice,omitempty"`
}

type ContextQuerySliceHit struct {
	SliceKey     string           `json:"slice_key"`
	Title        string           `json:"title"`
	TotalEntries int              `json:"total_entries"`
	Truncated    bool             `json:"truncated,omitempty"`
	Entries      []map[string]any `json:"entries"`
}

type ContextQueryReply struct {
	SlotID               string                          `json:"slot_id"`
	Epoch                int64                           `json:"epoch"`
	Rev                  int64                           `json:"rev"`
	Slices               map[string]ContextQuerySliceHit `json:"slices"`
	TotalMatched         int                             `json:"total_matched"`
	ServedFromLocalCache bool                            `json:"served_from_local_cache"`
}

type OriginPlayerEvent struct {
	AuthenticatedRequestID string `json:"-"`
	SlotID                string `json:"slot_id"`
	Kind                  string `json:"kind"` // "presence_changed" | "emergency_stop" | "player_command" | "queue_approval" | "host_handoff"
	Online                bool   `json:"online,omitempty"`
	RemainingOnlineHumans int    `json:"remaining_online_humans,omitempty"`
	Text                  string `json:"text,omitempty"`
	SessionID             string `json:"session_id,omitempty"`
	QueueID               string `json:"queue_id,omitempty"`
	QueueDigest           string `json:"queue_digest,omitempty"`
	Fingerprint           string `json:"fingerprint,omitempty"`
	Approved              bool   `json:"approved,omitempty"`
	NewPlayerID           string `json:"new_player_id,omitempty"`
}

type ProjectedContext struct {
	ActionWindow string `json:"mot_action_window,omitempty"`
	ActionWithdrawal bool `json:"mot_action_withdrawal,omitempty"`
	SlotID                string                    `json:"slot_id"`
	Epoch                 int64                     `json:"epoch"`
	Rev                   int64                     `json:"rev"`
	CapabilityTableDigest string                    `json:"capability_table_digest"`
	PlayerCommand         *string                   `json:"player_command,omitempty"`
	StateBrief            map[string]any            `json:"state_brief"`
	ActiveMethods         []ActiveMethodGrant       `json:"active_methods"`
	VisualRef             map[string]any            `json:"visual_ref,omitempty"`
	AudioRef              map[string]any            `json:"audio_ref,omitempty"`
	AllowedTimelineTags   []string                        `json:"allowed_timeline_tags,omitempty"`
	ExtensionsData        map[string]map[string]any       `json:"extensions_data,omitempty"`
	ColdCatalogIndex      []ColdSliceDescriptor           `json:"cold_catalog_index,omitempty"`
	MatchedColdSlices     map[string]ContextQuerySliceHit `json:"matched_cold_slices,omitempty"`
}

type QueueStep struct {
	StepIndex int            `json:"step_index"`
	MethodID  string         `json:"method_id"`
	Actor     string         `json:"actor"`
	Args      map[string]any `json:"args"`
}

type MethodCallQueue struct {
	ActionWindow string `json:"mot_action_window,omitempty"`
	QueueID       string      `json:"queue_id"`
	Epoch         int64       `json:"epoch"`
	BasedOnRev    int64       `json:"based_on_rev"`
	Trigger       string      `json:"trigger"` // "player_command" | "proactive"
	Supersedes    bool        `json:"supersedes"`
	IntentSummary string      `json:"intent_summary"`
	Steps         []QueueStep `json:"steps"`
}

type StepReceipt struct {
	StepIndex     int            `json:"step_index"`
	MethodID      string         `json:"method_id"`
	Actor         string         `json:"actor"`
	State         string         `json:"state"` // "pending" | "executing" | "succeeded" | "failed" | "cancelled" | "aborted"
	EffectSummary map[string]any `json:"effect_summary,omitempty"`
	FailureReason *string        `json:"failure_reason,omitempty"`
}

type QueueReceipt struct {
	QueueID       string            `json:"queue_id"`
	QueueState    string            `json:"queue_state"` // "awaiting_confirmation" | "running" | "completed" | "aborted" | "cancelled"
	StepReceipts  []StepReceipt     `json:"step_receipts"`
	LatestContext *ProjectedContext `json:"latest_context,omitempty"`
}

type FrozenScope struct {
	PlayerID              string              `json:"player_id"`
	CoreID                string              `json:"core_id"`
	GameInstanceID        string              `json:"game_instance_id"`
	SlotID                string              `json:"slot_id"`
	RoleKind              string              `json:"role_kind"`
	BillingMode           string              `json:"billing_mode"`
	PermittedMethods      map[string][]string `json:"permitted_methods"`
	CapabilityTableDigest string              `json:"capability_table_digest"`
	AllowVisual           bool                `json:"allow_visual"`
	AllowAudio            bool                `json:"allow_audio"`
	AllowChat             bool                `json:"allow_chat"`
}

type RequestedScopeSpec struct {
	PermittedMethods map[string][]string `json:"permitted_methods,omitempty"`
	AllowVisual      bool                `json:"allow_visual"`
	AllowAudio       bool                `json:"allow_audio"`
	AllowChat        bool                `json:"allow_chat"`
}

type ExtensionSpec struct {
	Name     string `json:"name"`
	Required bool   `json:"required"`
}

type AuthorizeRequest struct {
	SlotID                 string             `json:"slot_id"`
	PlayerID               string             `json:"player_id,omitempty"`
	FactionID              string             `json:"faction_id,omitempty"`
	RequestedScope         RequestedScopeSpec `json:"requested_scope"`
	CachedCapabilityDigest *string            `json:"cached_capability_digest,omitempty"`
	ConsumptionCap         *int64             `json:"consumption_cap,omitempty"`
	Extensions             []ExtensionSpec    `json:"extensions,omitempty"`
}

type AuthorizeReply struct {
	SessionID             string            `json:"session_id"`
	ScopeDigest           string            `json:"scope_digest"`
	FrozenScope           FrozenScope       `json:"frozen_scope"`
	CapabilityTableDigest string            `json:"capability_table_digest"`
	CapabilityTable       []CapabilityEntry `json:"capability_table,omitempty"`
	NegotiatedExtensions  []string          `json:"negotiated_extensions,omitempty"`
}

type ResumeReply struct {
	ActionsPaused bool              `json:"actions_paused"`
	LatestContext *ProjectedContext `json:"latest_context,omitempty"`
}

type HeartbeatReply struct {
	LeaseDeadlineMs int64  `json:"lease_deadline_ms"`
	State           string `json:"state"`
	Ready           bool   `json:"ready"`
	ScopeDigest     string `json:"scope_digest"`
}

type ChatMessage struct {
	MessageID  string `json:"message_id"`
	Audience   string `json:"audience"`
	Text       string `json:"text"`
	Provenance string `json:"provenance"`
}

type QueueIDPayload struct {
	QueueID string `json:"queue_id"`
}
