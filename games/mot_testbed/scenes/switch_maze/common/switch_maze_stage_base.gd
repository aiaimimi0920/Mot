class_name MotSwitchMazeStageBase
extends MotTestSceneBase
## Streamlined Pixel-Art Switch Maze controller (`#30 maze_move` + `#31 pull_lever`).

const SwitchMazeCanvas = preload("res://scenes/switch_maze/common/switch_maze_canvas.gd")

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

@export var stage_id: String = "maze_01_single_gate"
@export var stage_number: int = 1
@export var stage_title: String = "01 · 单门迷宫"
@export var stage_description: String = ""
@export var primary_goal_command: String = "帮我解开所有激光机关并走到终点"
@export var board_rows: PackedStringArray = PackedStringArray([
	"#########",
	"# A   #E#",
	"# ### #1#",
	"# @     #",
	"#########",
])

var grid_w: int = 0
var grid_h: int = 0
var walls: Dictionary = {}
var levers: Dictionary = {}
var lever_cells: Dictionary = {}
var lever_states: Dictionary = {}
var gates: Dictionary = {}
var exit_pos: Vector2i = Vector2i.ZERO
var player_pos: Vector2i = Vector2i.ZERO
var steps_taken: int = 0
var levers_pulled: int = 0
var won: bool = false
var last_feedback: String = "准备就绪"
var step_busy: bool = false

var _canvas: Control = null

func _ready() -> void:
	if is_f6_redirecting():
		return
	_canvas = SwitchMazeCanvas.new()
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
	return "slot-mot-02-maze"

func get_quick_commands() -> Array:
	return [
		{"label": "★ 自动通关", "command": primary_goal_command, "primary": true},
		{"label": "去开拉杆", "command": "先走到未开的拉杆旁并拉下它", "primary": false},
		{"label": "前往终点", "command": "穿过打开的闸门前往终点", "primary": false},
	]

func register_g2a_capabilities(sdk: G2AOriginSDK) -> void:
	super.register_g2a_capabilities(sdk)
	sdk.bind_actor_subject("player", self)
	sdk.bind_state_module("switch_maze", Callable(self, "snapshot_world"), Callable(self, "active_methods"))
	sdk.register_capability({
		"method_id": "#30",
		"name": "maze_move",
		"description": "Move player 1 grid cell (up, down, left, right). Blocked by walls (#) and closed laser gates (1=controlled by lever A, 2=controlled by lever B). Reaching exit E wins.",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("direction", ["up", "down", "left", "right"]).build(),
		"sustained": true,
		"risk_flags": [],
		"default_policy": "allow",
	}, Callable(self, "effect_move"))
	sdk.register_capability({
		"method_id": "#31",
		"name": "pull_lever",
		"description": "Toggle a mechanical lever within Manhattan distance <= 1 of player_pos (same cell or orthogonally adjacent) to unlock its linked laser gate.",
		"permitted_actors": ["player"],
		"params_schema": G2AOriginSDK.schema_builder().string_enum("lever_id", ["nearest", "A", "B"]).build(),
		"sustained": false,
		"risk_flags": [],
		"default_policy": "allow",
	}, Callable(self, "effect_pull_lever"))
	_sync_visuals_and_status()

func reset_scene() -> void:
	_parse_board()

func _parse_board() -> void:
	if _canvas != null:
		_canvas.cancel_active_anim()
	walls.clear()
	levers.clear()
	lever_cells.clear()
	lever_states.clear()
	gates.clear()
	grid_h = board_rows.size()
	grid_w = board_rows[0].length() if grid_h > 0 else 0
	for y in range(grid_h):
		var r: String = board_rows[y]
		for x in range(r.length()):
			var ch := r.substr(x, 1)
			var p := Vector2i(x, y)
			if ch == "#":
				walls[p] = true
			elif ch == "@":
				player_pos = p
			elif ch == "E":
				exit_pos = p
			elif ch in ["A", "B"]:
				levers[p] = ch
				lever_cells[ch] = p
				lever_states[ch] = false
			elif ch == "1":
				gates[p] = "A"
			elif ch == "2":
				gates[p] = "B"
	steps_taken = 0
	levers_pulled = 0
	won = (player_pos == exit_pos)
	step_busy = false
	last_feedback = "准备就绪"
	emit_feedback("准备就绪 · " + stage_title, false)
	_sync_visuals_and_status()

func snapshot_world() -> Dictionary:
	var board: Array[String] = []
	var lever_list: Array = []
	var gate_list: Array = []

	for lid in ["A", "B"]:
		if lever_cells.has(lid):
			var lp: Vector2i = lever_cells[lid]
			var dist: int = absi(lp.x - player_pos.x) + absi(lp.y - player_pos.y)
			lever_list.append({
				"lever_id": lid,
				"pos": [lp.x, lp.y],
				"pulled": bool(lever_states.get(lid, false)),
				"within_pull_range": dist <= 1,
			})

	for gp in gates.keys():
		var gcell: Vector2i = gp
		var glid: String = str(gates[gcell])
		gate_list.append({
			"controlled_by": glid,
			"pos": [gcell.x, gcell.y],
			"open": bool(lever_states.get(glid, false)),
		})

	for y in range(grid_h):
		var line := ""
		for x in range(grid_w):
			var p := Vector2i(x, y)
			var ch := " "
			if walls.has(p):
				ch = "#"
			elif player_pos == p:
				ch = "@"
			elif p == exit_pos:
				ch = "E"
			elif gates.has(p):
				var lid_g: String = str(gates[p])
				if bool(lever_states.get(lid_g, false)):
					ch = "_"
				else:
					ch = "1" if lid_g == "A" else "2"
			elif levers.has(p):
				ch = str(levers[p])
			line += ch
		board.append(line)

	return {
		"format": "switch_maze/ascii-v1",
		"level": stage_number,
		"stage_id": stage_id,
		"grid_size": [grid_w, grid_h],
		"coords_and_rules": "[x,y] 0-indexed top-left (up=[0,-1],down=[0,1],left=[-1,0],right=[1,0]); #=wall, @=player, A/B=lever, 1/2=closed_gate (1 opens when lever A pulled, 2 opens when lever B pulled, _=open_gate), E=exit. Call #31 pull_lever when Manhattan distance to a lever <= 1; win when player reaches exit_pos E.",
		"board": board,
		"player_pos": [player_pos.x, player_pos.y],
		"exit_pos": [exit_pos.x, exit_pos.y],
		"levers": lever_list,
		"gates": gate_list,
		"steps_taken": steps_taken,
		"won": won,
		"last_feedback": last_feedback,
	}

func active_methods() -> Array:
	var state := "ready" if not won else "staged"
	return [
		{"method_id": "#30", "actor": "player", "readiness": state, "targets": []},
		{"method_id": "#31", "actor": "player", "readiness": state, "targets": []},
	]

func effect_move(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("action_in_progress")
	if won:
		return G2AOriginSDK.immediate_failed("stage_already_completed")
	var direction: String = str(args.get("direction", ""))
	if not DIRS.has(direction):
		return G2AOriginSDK.immediate_failed("invalid_direction")

	var delta: Vector2i = DIRS[direction]
	var dz: String = DIR_ZH[direction]
	var nxt := player_pos + delta

	if _is_wall(nxt):
		step_busy = true
		var tok_w := bound_sdk.create_step_token(execution_id)
		_record_feedback("受阻：向" + dz + "撞墙", true, true)
		_canvas.play_bump_anim(player_pos, delta, nxt, func():
			step_busy = false
			if tok_w.is_in_flight():
				tok_w.complete_succeeded({"direction": direction, "moved": false, "bumped": true, "reason": "wall_collision"})
		)
		return G2AOriginSDK.started_executing(func():
			step_busy = false
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	if _is_closed_gate(nxt):
		step_busy = true
		var gate_lid: String = str(gates[nxt])
		var tok_g := bound_sdk.create_step_token(execution_id)
		_record_feedback("受阻：门 " + gate_lid + " 未解锁", true, true)
		_canvas.play_bump_anim(player_pos, delta, nxt, func():
			step_busy = false
			if tok_g.is_in_flight():
				tok_g.complete_succeeded({"direction": direction, "moved": false, "bumped": true, "reason": "closed_laser_gate_" + gate_lid})
		)
		return G2AOriginSDK.started_executing(func():
			step_busy = false
			if _canvas != null:
				_canvas.cancel_active_anim()
		)

	step_busy = true
	var prev := player_pos
	player_pos = nxt
	steps_taken += 1
	won = (player_pos == exit_pos)
	if won:
		_record_feedback("★ 已抵达终点！", false, true)
	else:
		_record_feedback("向%s移动 → (%d,%d)" % [dz, player_pos.x, player_pos.y], false, false)
	_sync_visuals_and_status()

	var tok_ok := bound_sdk.create_step_token(execution_id)
	_canvas.play_walk_anim(prev, player_pos, delta, func():
		step_busy = false
		if tok_ok.is_in_flight():
			tok_ok.complete_succeeded({"direction": direction, "moved": true, "player_pos": [player_pos.x, player_pos.y], "won": won})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func effect_pull_lever(_actor: String, _subject: Variant, args: Dictionary, execution_id: String) -> Dictionary:
	if bound_sdk == null:
		return G2AOriginSDK.immediate_failed("sdk_not_bound")
	if step_busy:
		return G2AOriginSDK.immediate_failed("action_in_progress")
	if won:
		return G2AOriginSDK.immediate_failed("stage_already_completed")

	var req_id := str(args.get("lever_id", "nearest")).strip_edges()
	var target_lid := _find_reachable_lever(req_id)
	if target_lid == "":
		_record_feedback("附近无拉杆", true, true)
		return G2AOriginSDK.immediate_succeeded({"pulled": false, "reason": "lever_out_of_range", "player_pos": [player_pos.x, player_pos.y]})

	step_busy = true
	var new_state := not bool(lever_states.get(target_lid, false))
	lever_states[target_lid] = new_state
	levers_pulled += 1
	var lcell: Vector2i = lever_cells[target_lid]
	_record_feedback("★ 拉杆 %s 已%s" % [target_lid, "开启" if new_state else "关闭"], false, true)
	_sync_visuals_and_status()

	var tok_l := bound_sdk.create_step_token(execution_id)
	_canvas.play_lever_pulse(lcell, func():
		step_busy = false
		if tok_l.is_in_flight():
			tok_l.complete_succeeded({"pulled": true, "lever_id": target_lid, "gate_open": new_state})
	)
	return G2AOriginSDK.started_executing(func():
		step_busy = false
		if _canvas != null:
			_canvas.cancel_active_anim()
	)

func _find_reachable_lever(req_id: String) -> String:
	for lid in ["A", "B"]:
		if not lever_cells.has(lid):
			continue
		if req_id in ["A", "B"] and req_id != lid:
			continue
		var lp: Vector2i = lever_cells[lid]
		if absi(lp.x - player_pos.x) + absi(lp.y - player_pos.y) <= 1:
			return lid
	return ""

func _unhandled_key_input(event: InputEvent) -> void:
	if not (event is InputEventKey) or not event.pressed or event.echo:
		return
	if is_text_input_focused() or step_busy or won:
		return
	if event.keycode in [KEY_SPACE, KEY_E] or event.physical_keycode in [KEY_SPACE, KEY_E]:
		_manual_pull()
		get_viewport().set_input_as_handled()
		return
	var key_map := {
		KEY_UP: "up", KEY_W: "up",
		KEY_DOWN: "down", KEY_S: "down",
		KEY_LEFT: "left", KEY_A: "left",
		KEY_RIGHT: "right", KEY_D: "right",
	}
	var dir: String = key_map.get(event.physical_keycode, key_map.get(event.keycode, ""))
	if dir != "":
		_manual_move(dir)
		get_viewport().set_input_as_handled()

func _manual_move(direction: String) -> void:
	var delta: Vector2i = DIRS[direction]
	var nxt := player_pos + delta
	if _is_wall(nxt) or _is_closed_gate(nxt):
		step_busy = true
		_record_feedback("前方受阻", true, false)
		_canvas.play_bump_anim(player_pos, delta, nxt, func(): step_busy = false)
		return
	step_busy = true
	var prev := player_pos
	player_pos = nxt
	steps_taken += 1
	won = (player_pos == exit_pos)
	_sync_visuals_and_status()
	_canvas.play_walk_anim(prev, player_pos, delta, func():
		step_busy = false
		if bound_sdk != null:
			bound_sdk.notify_module_changed("switch_maze", true)
	)

func _manual_pull() -> void:
	var lid := _find_reachable_lever("nearest")
	if lid == "":
		_record_feedback("周围无拉杆", true, false)
		return
	step_busy = true
	lever_states[lid] = not bool(lever_states.get(lid, false))
	levers_pulled += 1
	_record_feedback("拉杆 " + lid + " 已切换", false, true)
	_sync_visuals_and_status()
	_canvas.play_lever_pulse(lever_cells[lid], func():
		step_busy = false
		if bound_sdk != null:
			bound_sdk.notify_module_changed("switch_maze", true)
	)

func _is_wall(p: Vector2i) -> bool:
	return p.x < 0 or p.y < 0 or p.x >= grid_w or p.y >= grid_h or walls.has(p)

func _is_closed_gate(p: Vector2i) -> bool:
	if not gates.has(p):
		return false
	var lid: String = str(gates[p])
	return not bool(lever_states.get(lid, false))

func _record_feedback(msg: String, is_blocked: bool, also_log: bool) -> void:
	last_feedback = msg
	emit_feedback(msg, is_blocked)
	if also_log:
		emit_log(msg)

func _sync_visuals_and_status() -> void:
	if _canvas != null:
		_canvas.sync_maze(grid_w, grid_h, walls, levers, lever_states, gates, exit_pos, player_pos, won)
	var gate_summary: Array[String] = []
	for lid in ["A", "B"]:
		if lever_cells.has(lid):
			gate_summary.append("闸门%s %s" % [lid, "已开" if bool(lever_states.get(lid, false)) else "锁定"])
	emit_status("步数 %d    ·    %s%s" % [
		steps_taken,
		"  ·  ".join(gate_summary),
		"    ★ 已通关" if won else "",
	])
