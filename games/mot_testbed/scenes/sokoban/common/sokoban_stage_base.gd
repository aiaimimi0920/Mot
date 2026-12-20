class_name MotSokobanStageBase
extends MotTestSceneBase
## Streamlined Pixel-Art Sokoban sub-scene controller (`@export` configurable per `.tscn` level).

const SokobanCanvas = preload("res://scenes/sokoban/common/sokoban_canvas.gd")

const DIRS := {
	"up": Vector2i(0, -1),
	"down": Vector2i(0, 1),
	"left": Vector2i(-1, 0),
	"right": Vector2i(1, 0),
}

const DIR_ZH := {
	"up": "上",
	"down": "下",
	"left": "左",
	"right": "右",
}

@export var stage_id: String = "sokoban_01_workshop"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 自由工坊"
@export var stage_description: String = ""
@export var primary_goal_command: String = "将所有箱子推到目标位置"
@export var board_rows: PackedStringArray = PackedStringArray([
	"#########",
	"#   .   #",
	"# .   . #",
	"#  $ $  #",
	"#   @   #",
	"#   $   #",
	"#       #",
	"#########",
])

var grid_w: int = 0
var grid_h: int = 0
var walls: Dictionary = {}
var goals: Dictionary = {}
var boxes: Dictionary = {}
var player_pos: Vector2i = Vector2i.ZERO
var moves: int = 0
var pushes: int = 0
var won: bool = false
var last_feedback: String = "准备就绪"
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = SokobanCanvas.new()
	_canvas.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
	_canvas.size_flags_horizontal = Control.SIZE_EXPAND_FILL
	_canvas.size_flags_vertical = Control.SIZE_EXPAND_FILL
	add_child(_canvas)
	_parse_board()

func get_scene_id() -> String:
	return stage_id

func get_scene_title() -> String:
	return stage_title

func get_scene_description() -> String:
	return stage_description

func get_default_slot_id() -> String:
	return "slot-mot-01-sokoban"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 自动通关", "command": primary_goal_command, "primary": true},
		{"label": "推好一箱", "command": "先帮我把最近的一个箱子推到目标点", "primary": false},
		{"label": "退一步", "command": "往旁边空位退一步", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("sokoban", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.register_capability({
		"method_id": "#20",
		"name": "sokoban_move",
		"description": "Move player one grid cell (up, down, left, right). Pushing an adjacent crate moves the crate one cell forward if the cell beyond is free.",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("direction", ["up", "down", "left", "right"]).build(),
		"sustained": true,
		"risk_flags": [],
		"default_policy": "allow",
	}, Callable(self, "effect_move"))
	_sync_visuals_and_status()

func reset_scene() -> void:
	_parse_board()

func _parse_board() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	walls.clear()
	goals.clear()
	boxes.clear()
	grid_h = board_rows.size()
	grid_w = board_rows[0].length() if grid_h > 0 else 0
	for y in range(grid_h):
		var r: String = board_rows[y]
		for x in range(r.length()):
			var ch := r.substr(x, 1)
			var p := Vector2i(x, y)
			if ch == "#":
				walls[p] = true
			if ch in [".", "+", "*"]:
				goals[p] = true
			if ch in ["$", "*"]:
				boxes[p] = true
			if ch in ["@", "+"]:
				player_pos = p
	moves = 0
	pushes = 0
	won = _check_won()
	step_busy = false
	last_feedback = "准备就绪"
	emit_feedback("准备就绪 · " + stage_title, false)
	_sync_visuals_and_status()

func snapshot_world() -> Dictionary:
	var board: Array[String] = []
	var crate_list: Array = []
	var goal_list: Array = []
	for y in range(grid_h):
		var line := ""
		for x in range(grid_w):
			var p := Vector2i(x, y)
			var is_goal := goals.has(p)
			var is_box := boxes.has(p)
			if is_goal:
				goal_list.append({"pos": [x, y], "occupied": is_box})
			if is_box:
				crate_list.append({"pos": [x, y], "on_goal": is_goal})
			var ch := "." if is_goal else " "
			if walls.has(p):
				ch = "#"
			elif is_box:
				ch = "*" if is_goal else "$"
			elif player_pos == p:
				ch = "+" if is_goal else "@"
			line += ch
		board.append(line)
	return {
		"format": "sokoban/ascii-v1",
		"level": stage_number,
		"stage_id": stage_id,
		"grid_size": [grid_w, grid_h],
		"coords_and_rules": "[x,y] 0-indexed top-left (up=[0,-1],down=[0,1],left=[-1,0],right=[1,0]); moving into crate pushes it 1 cell if beyond cell is ' ' or '.'; win when unplaced_crates_count==0 (#=wall .=goal $=crate *=crate_on_goal @=player +=player_on_goal)",
		"board": board,
		"player_pos": [player_pos.x, player_pos.y],
		"crates": crate_list,
		"goals": goal_list,
		"unplaced_crates_count": boxes.size() - _count_on_goal(),
		"moves": moves,
		"pushes": pushes,
		"won": won,
		"last_feedback": last_feedback,
	}

func active_methods() -> Array:
	return [{
		"method_id": "#20",
		"actor": "player",
		"readiness": "ready" if not won else "staged",
		"targets": [],
	}]

func effect_move(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("movement_in_progress")
	var direction: String = str(args.get("direction", ""))
	if not DIRS.has(direction):
		return G2AOriginSDK.immediate_failed("invalid_direction")
	if won:
		return G2AOriginSDK.immediate_failed("level_already_completed")

	var delta: Vector2i = DIRS[direction]
	var dz: String = DIR_ZH[direction]
	var next_pos := player_pos + delta

	if _is_wall(next_pos):
		step_busy = true
		var tok_wall := bound_sdk.create_step_token(execution_id)
		_record_feedback("受阻：向" + dz + "撞墙", true, true)
		_canvas.play_bump_anim(player_pos, delta, false, Vector2i.ZERO, next_pos, func():
			step_busy = false
			if tok_wall.is_in_flight():
				tok_wall.complete_succeeded({"direction": direction, "moved": false, "pushed": false, "bumped": true, "reason": "wall_collision"})
		)
		return G2AOriginSDK.started_executing(func():
			step_busy = false
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	if boxes.has(next_pos):
		var beyond := next_pos + delta
		if _is_wall(beyond) or boxes.has(beyond):
			step_busy = true
			var tok_blk := bound_sdk.create_step_token(execution_id)
			_record_feedback("受阻：向" + dz + "推不动箱子", true, true)
			_canvas.play_bump_anim(player_pos, delta, true, next_pos, beyond, func():
				step_busy = false
				if tok_blk.is_in_flight():
					tok_blk.complete_succeeded({"direction": direction, "moved": false, "pushed": false, "bumped": true, "reason": "box_blocked"})
			)
			return G2AOriginSDK.started_executing(func():
				step_busy = false
				if _canvas != null:
					_canvas.cancel_active_anim()
			)

		step_busy = true
		var prev_player := player_pos
		var box_from := next_pos
		var box_to := beyond
		boxes.erase(box_from)
		boxes[box_to] = true
		player_pos = next_pos
		moves += 1
		pushes += 1
		won = _check_won()
		var on_goal := goals.has(box_to)
		var msg_push := ("★ 木箱就位 (%d,%d)" % [box_to.x, box_to.y]) if on_goal else ("▸ 向%s推箱 → (%d,%d)" % [dz, box_to.x, box_to.y])
		_record_feedback("本关已完成！" if won else msg_push, false, true)
		_sync_visuals_and_status()

		var tok_push := bound_sdk.create_step_token(execution_id)
		_canvas.play_move_anim(prev_player, player_pos, delta, true, box_from, box_to, func():
			step_busy = false
			if tok_push.is_in_flight():
				tok_push.complete_succeeded({
					"direction": direction,
					"moved": true,
					"pushed": true,
					"box_to": [box_to.x, box_to.y],
					"on_goal": on_goal,
					"won": won,
				})
		)
		return G2AOriginSDK.started_executing(func():
			step_busy = false
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	step_busy = true
	var prev_p := player_pos
	player_pos = next_pos
	moves += 1
	_record_feedback("向%s移动 → (%d,%d)" % [dz, player_pos.x, player_pos.y], false, false)
	_sync_visuals_and_status()
	var tok_walk := bound_sdk.create_step_token(execution_id)
	_canvas.play_move_anim(prev_p, player_pos, delta, false, Vector2i.ZERO, Vector2i.ZERO, func():
		step_busy = false
		if tok_walk.is_in_flight():
			tok_walk.complete_succeeded({
				"direction": direction,
				"moved": true,
				"pushed": false,
				"player": [player_pos.x, player_pos.y],
				"won": won,
			})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func _unhandled_key_input(event: InputEvent) -> void:
	if not (event is InputEventKey) or not event.pressed or event.echo:
		return
	if is_text_input_focused() or step_busy or won:
		return
	var key_map := {
		KEY_UP: "up", KEY_W: "up",
		KEY_DOWN: "down", KEY_S: "down",
		KEY_LEFT: "left", KEY_A: "left",
		KEY_RIGHT: "right", KEY_D: "right",
	}
	var dir: String = key_map.get(event.physical_keycode, key_map.get(event.keycode, ""))
	if dir != "":
		_manual_step(dir)
		get_viewport().set_input_as_handled()

func _manual_step(direction: String) -> void:
	var delta: Vector2i = DIRS[direction]
	var dz: String = DIR_ZH[direction]
	var nxt := player_pos + delta
	if _is_wall(nxt):
		step_busy = true
		_record_feedback("向" + dz + "撞墙", true, false)
		_canvas.play_bump_anim(player_pos, delta, false, Vector2i.ZERO, nxt, func(): step_busy = false)
		return
	if boxes.has(nxt):
		var beyond := nxt + delta
		if _is_wall(beyond) or boxes.has(beyond):
			step_busy = true
			_record_feedback("箱子被挡住", true, false)
			_canvas.play_bump_anim(player_pos, delta, true, nxt, beyond, func(): step_busy = false)
			return
		step_busy = true
		var prev_p := player_pos
		boxes.erase(nxt)
		boxes[beyond] = true
		player_pos = nxt
		moves += 1
		pushes += 1
		won = _check_won()
		_record_feedback("向%s推箱" % dz, false, false)
		_sync_visuals_and_status()
		_canvas.play_move_anim(prev_p, player_pos, delta, true, nxt, beyond, func():
			step_busy = false
			if not won and _is_non_goal_wall_corner(beyond):
				emit_feedback("箱子卡在非目标角落，可重置本关", true)
			if bound_sdk != null:
				bound_sdk.notify_module_changed("sokoban", true)
		)
		return
	step_busy = true
	var prev := player_pos
	player_pos = nxt
	moves += 1
	_sync_visuals_and_status()
	_canvas.play_move_anim(prev, player_pos, delta, false, Vector2i.ZERO, Vector2i.ZERO, func():
		step_busy = false
		if bound_sdk != null:
			bound_sdk.notify_module_changed("sokoban", true)
	)

func _record_feedback(msg: String, is_blocked: bool, also_log: bool) -> void:
	last_feedback = msg
	emit_feedback(msg, is_blocked)
	if also_log:
		emit_log(msg)

func _is_wall(p: Vector2i) -> bool:
	return p.x < 0 or p.y < 0 or p.x >= grid_w or p.y >= grid_h or walls.has(p)

func _is_non_goal_wall_corner(p: Vector2i) -> bool:
	return not goals.has(p) and (_is_wall(p + Vector2i.LEFT) or _is_wall(p + Vector2i.RIGHT)) \
		and (_is_wall(p + Vector2i.UP) or _is_wall(p + Vector2i.DOWN))

func _check_won() -> bool:
	if boxes.is_empty():
		return false
	for b in boxes.keys():
		if not goals.has(b):
			return false
	return true

func _count_on_goal() -> int:
	var c := 0
	for b in boxes.keys():
		if goals.has(b):
			c += 1
	return c

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		_canvas.sync_board(grid_w, grid_h, walls, goals, boxes, player_pos, won)
	emit_status("步数 %d    ·    推箱 %d    ·    目标 %d / %d%s" % [
		moves,
		pushes,
		_count_on_goal(),
		boxes.size(),
		"    ★ 已过关" if won else "",
	])
