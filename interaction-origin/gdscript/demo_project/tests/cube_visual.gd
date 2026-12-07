extends SceneTree
## Real renderer and production button signals; not native mouse or LLM evidence.

const Scene = preload("res://scenes/cube.tscn")
const Game = preload("res://scripts/cube_scene.gd")

var _game: Game
var _finished := false
var _screenshot := ""

func _initialize() -> void:
	call_deferred("_run")

func _run() -> void:
	var runtime := OS.get_environment("G2A_HUB_RUNTIME_FILE").replace("\\", "/").simplify_path()
	_screenshot = OS.get_environment("G2A_CUBE_SCREENSHOT_FILE").replace("\\", "/").simplify_path()
	if not _local_c_path(runtime) or not _local_c_path(_screenshot):
		_fail("Both explicit paths must be absolute local C: paths")
		return
	var default_runtime := OS.get_environment("LOCALAPPDATA").path_join("G2A/hub.runtime.json").replace("\\", "/").simplify_path()
	if runtime.to_lower() == default_runtime.to_lower():
		_fail("The default user Hub runtime is forbidden")
		return
	if FileAccess.file_exists(runtime) or DirAccess.dir_exists_absolute(runtime) or FileAccess.file_exists(runtime + ".pairing.json"):
		_fail("Visual test requires an unused runtime path with no manifest or pairing sidecar")
		return
	if not _screenshot.to_lower().ends_with(".png") or not DirAccess.dir_exists_absolute(_screenshot.get_base_dir()):
		_fail("Screenshot must be an explicit PNG path in an existing local directory")
		return
	if FileAccess.file_exists(_screenshot) or _screenshot.to_lower() == runtime.to_lower():
		_fail("Screenshot target must be a new file distinct from the runtime path")
		return
	get_root().size = Vector2i(960, 600)
	create_timer(10.0).timeout.connect(func():
		if not _finished:
			_fail("Timed out waiting for real renderer frame_post_draw")
	)
	_game = Scene.instantiate()
	root.add_child(_game)
	if _game.connection.published or _game.is_delivery_ready or _game.origin_sdk.hub_discovery_error != "runtime_missing":
		_fail("Production scene did not fail closed before any Hub publication")
		return
	await process_frame
	await process_frame
	await RenderingServer.frame_post_draw
	if _finished:
		return
	if not _check_layout():
		return
	var input: LineEdit = _game.get_node("Layout/Commands/CommandInput")
	if input.text != "复原魔方":
		_fail("Default Agent command changed")
		return
	var before := _game.snapshot_world()
	var turn_button: Button = _game.get_node("Layout/Manual/TurnR")
	if turn_button.disabled:
		_fail("Offline production manual R button is disabled")
		return
	turn_button.pressed.emit()
	var after := _game.snapshot_world()
	if after["moves"] != before["moves"] + 1 or after["faces"] == before["faces"]:
		_fail("Production R button did not produce exactly one real face turn")
		return
	await process_frame
	await RenderingServer.frame_post_draw
	if _finished or not _check_layout():
		return
	var image := root.get_texture().get_image()
	if image == null or image.is_empty() or image.get_width() != 960 or image.get_height() != 600:
		_fail("Rendered viewport image is not 960x600")
		return
	var error := image.save_png(_screenshot)
	if error != OK:
		_fail("Could not save rendered viewport PNG: %d" % error)
		return
	_finished = true
	print("G2A_CUBE_VISUAL: PASS")
	print("G2A_CUBE_VISUAL_RECEIPT: " + JSON.stringify({"screenshot": _screenshot, "size": [960, 600], "manual_buttons": 18, "world": after}))
	_game.request_shutdown()

func _check_layout() -> bool:
	var viewport := root.get_visible_rect()
	if viewport.size != Vector2(960, 600):
		_fail("Actual viewport is not 960x600")
		return false
	var controls: Array[Control] = []
	var manual := _game.get_node("Layout/Manual")
	if manual.get_child_count() != 18:
		_fail("Production UI does not contain exactly 18 manual turn buttons")
		return false
	for child in manual.get_children():
		var button := child as Button
		if button == null:
			_fail("Manual controls contain a non-button")
			return false
		controls.append(button)
	controls.append(_game.get_node("Layout/Commands/CommandInput") as Control)
	controls.append(_game.get_node("Layout/Commands/RequestAgent") as Control)
	controls.append(_game.get_node("Layout/Commands/EmergencyStop") as Control)
	var exit_button: Button = null
	for node in _game.find_children("*", "Button", true, false):
		var button := node as Button
		if button != null and button.text == "退出":
			exit_button = button
			break
	if exit_button == null:
		_fail("Production exit button is missing")
		return false
	controls.append(exit_button)
	for control in controls:
		var bounds := control.get_global_rect()
		if not control.is_visible_in_tree() or bounds.size.x <= 0 or bounds.size.y <= 0 or not viewport.encloses(bounds):
			_fail("Control outside viewport: %s bounds=%s" % [control.get_path(), str(bounds)])
			return false
	return true

func _local_c_path(path: String) -> bool:
	return path.is_absolute_path() and path.to_lower().begins_with("c:/")

func _fail(reason: String) -> void:
	if _finished:
		return
	_finished = true
	printerr("G2A_CUBE_VISUAL: FAIL: " + reason)
	if is_instance_valid(_game):
		_game.request_shutdown(1)
	else:
		quit(1)
