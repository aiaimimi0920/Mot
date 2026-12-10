extends SceneTree
## Renders the live Mot Testbed Shell with the new Dual-Mode Voice Control Card connected
## to `mot-voiced` (127.0.0.1:19450) and `mot-platform` (127.0.0.1:19210), saving a PNG preview.
## Pass the output PNG path as the only user argument after `--`.

var _shell: Control = null
var _elapsed: float = 0.0
var _captured: bool = false
var _out_path: String

func _init() -> void:
	var args := OS.get_cmdline_user_args()
	if args.size() != 1 or args[0].is_empty():
		push_error("Expected one output PNG path after --")
		quit(2)
		return
	_out_path = args[0]

func _process(delta: float) -> bool:
	if _out_path.is_empty():
		return true
	if _shell == null:
		var packed := load("res://main.tscn") as PackedScene
		_shell = packed.instantiate() as Control
		root.add_child(_shell)
		var pair := MotSceneRegistry.find_by_query("arcane_expedition")
		if pair.x >= 0:
			_shell.call("_select_and_mount", pair.x, 0, false)
		return false

	_elapsed += delta
	var vc: MotVoiceCompanionController = _shell.get("voice_ctrl")
	var ready_now: bool = bool(_shell.get("hub_connected")) and vc != null and vc.online
	if not _captured and ((ready_now and _elapsed >= 1.1) or _elapsed >= 3.0):
		_captured = true
		var img := root.get_texture().get_image()
		var save_result := img.save_png(_out_path) if img != null else ERR_CANT_CREATE
		if save_result == OK:
			print("SAVED_VOICE_UI_PREVIEW=" + _out_path)
		else:
			push_error("Cannot save voice UI preview: " + error_string(save_result))
		var sdk_inst: G2AOriginSDK = _shell.get("sdk")
		if sdk_inst != null:
			sdk_inst.report_player_presence(false, 0)
		var ln: G2ALoopbackServer = _shell.get("listener")
		if ln != null:
			ln.stop_listener()
		quit(0 if save_result == OK else 1)
		return true
	return false
