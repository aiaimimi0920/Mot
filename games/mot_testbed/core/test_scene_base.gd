class_name MotTestSceneBase
extends Control
## Unified base class for all reusable G2A test scenes in `games/mot_testbed`.
## Supports both dynamic mounting inside `res://main.tscn` (`TestbedShell`) and direct
## `F6` ("Run Current Scene") execution from the MiDot / Godot Editor.

signal status_updated(text: String)
signal feedback_updated(text: String, is_blocked: bool)
signal log_requested(text: String)
signal epoch_reset_requested(reason: String)

static var f6_pending_scene_path: String = ""
static var disable_f6_redirect: bool = false

var _is_f6_redirecting: bool = false
var bound_sdk: G2AOriginSDK = null

func _enter_tree() -> void:
	size_flags_horizontal = Control.SIZE_EXPAND_FILL
	size_flags_vertical = Control.SIZE_EXPAND_FILL
	if not disable_f6_redirect and get_tree() != null and get_parent() == get_tree().root and scene_file_path != "":
		_is_f6_redirecting = true
		f6_pending_scene_path = scene_file_path
		get_tree().change_scene_to_file.call_deferred("res://main.tscn")

## Subclasses should check `if is_f6_redirecting(): return` at the start of `_ready()`.
func is_f6_redirecting() -> bool:
	return _is_f6_redirecting

## Returns true when any LineEdit or TextEdit in the window currently owns keyboard focus.
func is_text_input_focused() -> bool:
	var vp := get_viewport()
	if vp == null:
		return false
	var focused := vp.gui_get_focus_owner()
	return focused is LineEdit or focused is TextEdit

## Unique scene identifier matching `core/scene_registry.gd`.
func get_scene_id() -> String:
	return "unnamed_scene"

## Display title shown in the host shell header & stats bar.
func get_scene_title() -> String:
	return "未命名测试场景"

## Brief test objective summary displayed beneath the header.
func get_scene_description() -> String:
	return ""

## Default G2A slot_id isolated per test scene to prevent capability digest collisions.
func get_default_slot_id() -> String:
	return "slot-mot-testbed"

## Quick test command chips displayed in the right-hand companion console.
## Each entry: `{"label": String, "command": String, "primary": bool}`.
func get_quick_commands() -> Array:
	return []

## Bind actor subjects, state modules, and capabilities onto the freshly created G2AOriginSDK.
func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	bound_sdk = sdk

## Reset the active test scene to a clean baseline state (called by the host shell Reset button).
func reset_scene() -> void:
	pass

## Emit status bar summary to the host shell.
func emit_status(text: String) -> void:
	status_updated.emit(text)

## Emit physical/gameplay feedback banner update to the host shell.
func emit_feedback(text: String, is_blocked: bool = false) -> void:
	feedback_updated.emit(text, is_blocked)

## Emit a log line to the host shell's bidirectional log console.
func emit_log(text: String) -> void:
	log_requested.emit(text)

## Request the host shell to advance G2A epoch after an internal level switch or reset.
func request_epoch_reset(reason: String = "") -> void:
	epoch_reset_requested.emit(reason)
