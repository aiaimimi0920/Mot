extends Control
## Board renderer. Coordinates are column/right and row/down.

var _rows: Array = []

func _ready() -> void:
	custom_minimum_size = Vector2(480, 220)
	size_flags_horizontal = Control.SIZE_EXPAND_FILL
	size_flags_vertical = Control.SIZE_EXPAND_FILL
	mouse_filter = Control.MOUSE_FILTER_IGNORE
	resized.connect(queue_redraw)

func show_board(rows: Array) -> void:
	_rows = rows.duplicate()
	queue_redraw()

func _draw() -> void:
	if _rows.is_empty():
		return
	var columns: int = _rows[0].length()
	var cell := minf((size.x - 20.0) / columns, (size.y - 20.0) / _rows.size())
	var origin := (size - Vector2(columns, _rows.size()) * cell) * 0.5
	for row in range(_rows.size()):
		for col in range(columns):
			var symbol: String = _rows[row].substr(col, 1)
			var top_left := origin + Vector2(col, row) * cell
			var tile := Rect2(top_left + Vector2.ONE * 2, Vector2.ONE * (cell - 4))
			draw_style_box(_tile_style(Color("#17263b"), 9), tile)
			if symbol == "#":
				draw_style_box(_tile_style(Color("#33485f"), 8, Color("#52677d")), tile)
				draw_line(tile.position + Vector2(7, cell * 0.35), tile.end - Vector2(7, cell * 0.55), Color("#445d76"), 2)
				continue
			var center := top_left + Vector2.ONE * cell * 0.5
			if symbol in [".", "+", "*"]:
				draw_circle(center, cell * 0.23, Color("#285651"))
				draw_arc(center, cell * 0.18, 0, TAU, 28, Color("#78e2ba"), 2, true)
			if symbol in ["$", "*"]:
				var crate := Rect2(top_left + Vector2.ONE * cell * 0.17, Vector2.ONE * cell * 0.66)
				var fill := Color("#5baa83") if symbol == "*" else Color("#c39158")
				draw_style_box(_tile_style(fill, 7, fill.lightened(0.18)), crate)
				draw_line(crate.position + Vector2.ONE * 7, crate.end - Vector2.ONE * 7, fill.darkened(0.35), 3, true)
				draw_line(Vector2(crate.position.x + 7, crate.end.y - 7), Vector2(crate.end.x - 7, crate.position.y + 7), fill.darkened(0.35), 3, true)
			if symbol in ["@", "+"]:
				draw_circle(center + Vector2(0, 3), cell * 0.28, Color("#101c2e"))
				draw_circle(center, cell * 0.27, Color("#83bdff"))
				draw_circle(center + Vector2(-cell * 0.08, -cell * 0.03), cell * 0.025, Color("#17324d"))
				draw_circle(center + Vector2(cell * 0.08, -cell * 0.03), cell * 0.025, Color("#17324d"))

func _tile_style(color: Color, radius: int, border: Color = Color.TRANSPARENT) -> StyleBoxFlat:
	var style := StyleBoxFlat.new()
	style.bg_color = color
	style.set_corner_radius_all(radius)
	style.border_color = border
	style.set_border_width_all(1 if border.a > 0 else 0)
	return style
