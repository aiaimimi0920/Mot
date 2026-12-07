extends Control
## Facelet renderer only: three visible faces plus six independent outer views.

const COLORS := {
	"U": Color("#eeeef0"), "R": Color("#e36162"), "F": Color("#57bf91"),
	"D": Color("#f0d05c"), "L": Color("#ee9c50"), "B": Color("#6197e3"),
}
const NET := {
	"U": Vector2i(1, 0), "L": Vector2i(0, 1), "F": Vector2i(1, 1),
	"R": Vector2i(2, 1), "B": Vector2i(3, 1), "D": Vector2i(1, 2),
}

var _faces: Dictionary = {}

func _ready() -> void:
	custom_minimum_size = Vector2(520, 150)
	size_flags_horizontal = Control.SIZE_EXPAND_FILL
	size_flags_vertical = Control.SIZE_EXPAND_FILL
	mouse_filter = Control.MOUSE_FILTER_IGNORE
	resized.connect(queue_redraw)

func show_faces(faces: Dictionary) -> void:
	_faces = faces.duplicate()
	queue_redraw()

func _draw() -> void:
	if _faces.is_empty():
		return
	var font := ThemeDB.fallback_font
	var span := minf(size.x * 0.15, size.y * 0.34)
	var center := Vector2(size.x * 0.23, (size.y - span * 2.0) * 0.5 + 7)
	var right_down := Vector2(span, span * 0.5)
	var left_down := Vector2(-span, span * 0.5)
	var vertical := Vector2(0, span)
	_draw_face("U", center, right_down, left_down)
	_draw_face("F", center + left_down, right_down, vertical)
	_draw_face("R", center + right_down + left_down, -left_down, vertical, 0.88)
	draw_string(font, Vector2(center.x - 68, size.y - 5), "U / F / R", HORIZONTAL_ALIGNMENT_LEFT, -1, 14, Color("#9db4d0"))
	var cell := minf(size.x * 0.115, (size.y - 36.0) / 3.0)
	var net_origin := Vector2(size.x * 0.50, (size.y - cell * 3.0) * 0.5)
	for face in NET:
		var anchor := net_origin + Vector2(NET[face]) * cell
		_draw_face(face, anchor + Vector2.ONE * 3, Vector2(cell - 6, 0), Vector2(0, cell - 6))
		draw_string(font, anchor + Vector2(cell * 0.44, cell * 0.61), face, HORIZONTAL_ALIGNMENT_LEFT, -1, 14, Color("#152334"))

func _draw_face(face: String, origin: Vector2, col_axis: Vector2, row_axis: Vector2, shade: float = 1.0) -> void:
	var stickers: String = _faces.get(face, "")
	if stickers.length() != 9:
		return
	var outline := PackedVector2Array([origin, origin + col_axis, origin + col_axis + row_axis, origin + row_axis])
	draw_colored_polygon(outline, Color("#0a1220"))
	for row in range(3):
		for col in range(3):
			var left := (col + 0.055) / 3.0
			var right := (col + 0.945) / 3.0
			var top := (row + 0.055) / 3.0
			var bottom := (row + 0.945) / 3.0
			var polygon := PackedVector2Array([
				origin + col_axis * left + row_axis * top,
				origin + col_axis * right + row_axis * top,
				origin + col_axis * right + row_axis * bottom,
				origin + col_axis * left + row_axis * bottom,
			])
			var color: Color = COLORS.get(stickers.substr(row * 3 + col, 1), Color("#6f7785"))
			draw_colored_polygon(polygon, color.darkened(1.0 - shade))
