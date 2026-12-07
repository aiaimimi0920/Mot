extends RefCounted

var _sdk: Node
var execution_id: String

func _init(sdk: Node, eid: String) -> void:
	_sdk = sdk
	execution_id = eid

func is_in_flight() -> bool:
	return is_instance_valid(_sdk) and _sdk.is_step_in_flight(execution_id)

func complete_succeeded(summary: Dictionary = {}) -> void:
	if is_instance_valid(_sdk):
		_sdk.complete_step(execution_id, true, summary, "")

func complete_failed(reason: String) -> void:
	if is_instance_valid(_sdk):
		_sdk.complete_step(execution_id, false, {}, reason)
