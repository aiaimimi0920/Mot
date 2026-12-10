class_name MotTestbedTheme
extends RefCounted
## Pixel-Arcade Dark Studio Theme for MiDot / Godot 4.x.
## Features crisp pixel-beveled 2px frames (`corner_radius = 2` + tactile bottom shadow edge),
## native high-clarity Windows CJK typography, and explicit `PopupMenu` overrides that defeat
## MiDot's built-in light-mode Material color scheme on dropdowns.

const BG_APP := Color("#10131F")
const BG_CARD := Color("#181D2E")
const BG_INSET := Color("#121624")
const BG_BTN := Color("#242D46")
const BG_BTN_HOVER := Color("#303C5C")
const BG_BTN_PRESSED := Color("#1B2236")
const BG_BTN_DISABLED := Color("#171C2B")

const BORDER_CARD := Color("#2F3A56")
const BORDER_SHADOW := Color("#0B0E17")
const BORDER_CONTROL := Color("#45567D")
const BORDER_FOCUS := Color("#7DD3FC")

const TEXT_PRIMARY := Color("#F8FAFC")
const TEXT_BODY := Color("#E2E8F0")
const TEXT_MUTED := Color("#93A4C3")
const TEXT_ACCENT := Color("#FBBF24")

static var _regular_font: Font = null
static var _semibold_font: Font = null
static var _cached_theme: Theme = null

enum PixelSkin { PTT_IDLE, PTT_HELD, PTT_LISTENING, GREEN, MUTED, TTS_IDLE, TTS_SPEAKING, ENDPOINT_OFFLINE }

const _SKIN_PALETTES := [
	[Color("#1E3A8A"), Color("#2563EB"), Color("#172554"), Color("#60A5FA"), Color.WHITE],
	[Color("#991B1B"), Color("#B91C1C"), Color("#7F1D1D"), Color("#F87171"), Color.WHITE],
	[Color("#065F46"), Color("#047857"), Color("#064E3B"), Color("#34D399"), Color.WHITE],
	[Color("#133326"), Color("#194533"), Color("#0E261C"), Color("#34D399"), Color("#A7F3D0")],
	[Color("#1E293B"), Color("#334155"), Color("#0F172A"), Color("#475569"), TEXT_MUTED],
	[Color("#1E293B"), Color("#334155"), Color("#0F172A"), Color("#64748B"), TEXT_PRIMARY],
	[Color("#3B2810"), Color("#4F3515"), Color("#291B0B"), Color("#FBBF24"), Color("#FDE68A")],
	[Color("#362813"), Color("#4A3719"), Color("#291E0E"), Color("#FBBF24"), Color("#FDE68A")],
]

# These are shared, read-only visual resources. The generic style_box
# builders still return fresh resources for callers that customize them.
static var _pixel_skins: Array = []
static var _feedback_cards: Array[StyleBoxFlat] = []

static func apply_pixel_skin(btn: Button, skin: PixelSkin) -> void:
	if btn.get_meta(&"_mot_pixel_skin", -1) == skin:
		return
	if _pixel_skins.is_empty():
		for palette in _SKIN_PALETTES:
			_pixel_skins.append([
				make_pixel_btn_box(palette[0], palette[3], 4, 14, 9),
				make_pixel_btn_box(palette[1], palette[3].lightened(0.22), 4, 14, 9),
				make_pixel_btn_box(palette[2], palette[3], 2, 14, 10),
			])
	var boxes: Array = _pixel_skins[skin]
	btn.set_meta(&"_mot_pixel_skin", skin)
	btn.add_theme_stylebox_override(&"normal", boxes[0])
	btn.add_theme_stylebox_override(&"hover", boxes[1])
	btn.add_theme_stylebox_override(&"pressed", boxes[2])
	btn.add_theme_color_override(&"font_color", _SKIN_PALETTES[skin][4])
	btn.add_theme_color_override(&"font_hover_color", Color.WHITE)
	btn.add_theme_color_override(&"font_pressed_color", Color.WHITE)

static func apply_feedback_card(panel: PanelContainer, blocked: bool) -> void:
	var index := int(blocked)
	if panel.get_meta(&"_mot_feedback_skin", -1) == index:
		return
	if _feedback_cards.is_empty():
		_feedback_cards.append(make_pixel_card_box(Color("#152338"), Color("#38BDF8"), 14, 10))
		_feedback_cards.append(make_pixel_card_box(Color("#3B1520"), Color("#FB7185"), 14, 10))
	panel.set_meta(&"_mot_feedback_skin", index)
	panel.add_theme_stylebox_override(&"panel", _feedback_cards[index])

static func regular_font() -> Font:
	if _regular_font == null:
		var sf := SystemFont.new()
		sf.font_names = PackedStringArray([
			"Microsoft YaHei UI",
			"Microsoft YaHei",
			"PingFang SC",
			"Noto Sans CJK SC",
			"SimHei",
			"Segoe UI Emoji",
		])
		sf.font_weight = 500
		sf.antialiasing = TextServer.FONT_ANTIALIASING_GRAY
		sf.hinting = TextServer.HINTING_NORMAL
		sf.subpixel_positioning = TextServer.SUBPIXEL_POSITIONING_AUTO
		sf.multichannel_signed_distance_field = false
		_regular_font = sf
	return _regular_font

static func semibold_font() -> Font:
	if _semibold_font == null:
		var sf := SystemFont.new()
		sf.font_names = PackedStringArray([
			"Microsoft YaHei UI",
			"Microsoft YaHei",
			"PingFang SC",
			"Noto Sans CJK SC",
			"SimHei",
			"Segoe UI Emoji",
		])
		sf.font_weight = 650
		sf.antialiasing = TextServer.FONT_ANTIALIASING_GRAY
		sf.hinting = TextServer.HINTING_NORMAL
		sf.subpixel_positioning = TextServer.SUBPIXEL_POSITIONING_AUTO
		sf.multichannel_signed_distance_field = false
		_semibold_font = sf
	return _semibold_font

static func build_dark_theme() -> Theme:
	if _cached_theme != null:
		return _cached_theme

	var t := Theme.new()
	var reg := regular_font()
	var semi := semibold_font()

	t.default_font = reg
	t.default_font_size = 18

	# Label
	t.set_font("font", "Label", reg)
	t.set_font_size("font_size", "Label", 18)
	t.set_color("font_color", "Label", TEXT_PRIMARY)
	t.set_color("font_outline_color", "Label", Color.TRANSPARENT)
	t.set_constant("outline_size", "Label", 0)
	t.set_constant("line_spacing", "Label", 5)

	# Pixel-beveled Buttons & OptionButtons
	var btn_normal := make_pixel_btn_box(BG_BTN, BORDER_CONTROL, 3, 14, 9)
	var btn_hover := make_pixel_btn_box(BG_BTN_HOVER, BORDER_FOCUS, 3, 14, 9)
	var btn_pressed := make_pixel_btn_box(BG_BTN_PRESSED, BORDER_FOCUS, 1, 14, 10)
	var btn_disabled := make_pixel_btn_box(BG_BTN_DISABLED, BORDER_CARD, 2, 14, 9)
	var btn_focus := make_pixel_card_box(Color.TRANSPARENT, BORDER_FOCUS, 14, 9)
	btn_focus.draw_center = false

	for ctrl in ["Button", "OptionButton"]:
		t.set_font("font", ctrl, semi)
		t.set_font_size("font_size", ctrl, 18)
		t.set_color("font_color", ctrl, TEXT_PRIMARY)
		t.set_color("font_hover_color", ctrl, Color("#FFFFFF"))
		t.set_color("font_pressed_color", ctrl, Color("#FFFFFF"))
		t.set_color("font_hover_pressed_color", ctrl, Color("#FFFFFF"))
		t.set_color("font_focus_color", ctrl, TEXT_PRIMARY)
		t.set_color("font_disabled_color", ctrl, Color("#64748B"))
		t.set_constant("outline_size", ctrl, 0)
		t.set_constant("h_separation", ctrl, 8)
		t.set_stylebox("normal", ctrl, btn_normal)
		t.set_stylebox("hover", ctrl, btn_hover)
		t.set_stylebox("pressed", ctrl, btn_pressed)
		t.set_stylebox("disabled", ctrl, btn_disabled)
		t.set_stylebox("focus", ctrl, btn_focus)

	# PopupMenu in Theme (also reinforced directly via `style_option_button`)
	var popup_panel := make_pixel_card_box(Color("#1A2136"), BORDER_FOCUS, 10, 10)
	var popup_hover := make_pixel_card_box(Color("#2F3E63"), Color("#7DD3FC"), 10, 8)
	t.set_font("font", "PopupMenu", semi)
	t.set_font_size("font_size", "PopupMenu", 18)
	t.set_color("font_color", "PopupMenu", TEXT_PRIMARY)
	t.set_color("font_hover_color", "PopupMenu", Color("#FDE047"))
	t.set_color("font_disabled_color", "PopupMenu", TEXT_MUTED)
	t.set_color("font_separator_color", "PopupMenu", TEXT_MUTED)
	t.set_constant("outline_size", "PopupMenu", 0)
	t.set_constant("v_separation", "PopupMenu", 14)
	t.set_stylebox("panel", "PopupMenu", popup_panel)
	t.set_stylebox("hover", "PopupMenu", popup_hover)

	# LineEdit
	var input_normal := make_pixel_card_box(BG_INSET, BORDER_CONTROL, 14, 10)
	var input_focus := make_pixel_card_box(Color("#161C2E"), BORDER_FOCUS, 14, 10)
	t.set_font("font", "LineEdit", reg)
	t.set_font_size("font_size", "LineEdit", 18)
	t.set_color("font_color", "LineEdit", TEXT_PRIMARY)
	t.set_color("font_placeholder_color", "LineEdit", TEXT_MUTED)
	t.set_color("caret_color", "LineEdit", Color("#FBBF24"))
	t.set_color("selection_color", "LineEdit", Color(0.23, 0.51, 0.96, 0.40))
	t.set_constant("outline_size", "LineEdit", 0)
	t.set_stylebox("normal", "LineEdit", input_normal)
	t.set_stylebox("focus", "LineEdit", input_focus)
	t.set_stylebox("read_only", "LineEdit", input_normal)

	# RichTextLabel
	var log_box := make_pixel_card_box(BG_INSET, BORDER_CARD, 14, 12)
	t.set_font("normal_font", "RichTextLabel", reg)
	t.set_font("bold_font", "RichTextLabel", semi)
	t.set_font_size("normal_font_size", "RichTextLabel", 17)
	t.set_font_size("bold_font_size", "RichTextLabel", 17)
	t.set_color("default_color", "RichTextLabel", TEXT_BODY)
	t.set_color("selection_color", "RichTextLabel", Color(0.23, 0.51, 0.96, 0.35))
	t.set_constant("outline_size", "RichTextLabel", 0)
	t.set_constant("line_separation", "RichTextLabel", 6)
	t.set_stylebox("normal", "RichTextLabel", log_box)

	_cached_theme = t
	return t

## Directly overrides PopupMenu colors & styleboxes so MiDot's built-in Material 3 light scheme
## never renders black text inside OptionButton dropdowns!
static func style_option_button(ob: OptionButton) -> void:
	var pm := ob.get_popup()
	if pm == null:
		return
	pm.theme = build_dark_theme()
	pm.add_theme_font_override("font", semibold_font())
	pm.add_theme_font_size_override("font_size", 18)
	pm.add_theme_color_override("font_color", TEXT_PRIMARY)
	pm.add_theme_color_override("font_hover_color", Color("#FDE047"))
	pm.add_theme_color_override("font_accelerator_color", TEXT_MUTED)
	pm.add_theme_color_override("font_disabled_color", Color("#64748B"))
	pm.add_theme_color_override("font_separator_color", TEXT_MUTED)
	pm.add_theme_color_override("font_outline_color", Color.TRANSPARENT)
	pm.add_theme_constant_override("outline_size", 0)
	pm.add_theme_constant_override("v_separation", 16)
	pm.add_theme_constant_override("item_start_padding", 14)
	pm.add_theme_constant_override("item_end_padding", 14)
	pm.add_theme_stylebox_override("panel", make_pixel_card_box(Color("#192036"), BORDER_FOCUS, 12, 12))
	pm.add_theme_stylebox_override("hover", make_pixel_card_box(Color("#2D3B5E"), Color("#7DD3FC"), 10, 8))

static func make_pixel_card_box(
	bg_col: Color,
	border_col: Color,
	pad_h: int = 14,
	pad_v: int = 12
) -> StyleBoxFlat:
	var st := StyleBoxFlat.new()
	st.bg_color = bg_col
	st.border_color = border_col
	st.set_border_width_all(2)
	st.set_corner_radius_all(2)
	st.shadow_color = Color(0.03, 0.04, 0.08, 0.55)
	st.shadow_size = 0
	st.content_margin_left = pad_h
	st.content_margin_right = pad_h
	st.content_margin_top = pad_v
	st.content_margin_bottom = pad_v
	return st

static func make_pixel_btn_box(
	bg_col: Color,
	border_col: Color,
	bottom_bevel: int = 4,
	pad_h: int = 14,
	pad_v: int = 9
) -> StyleBoxFlat:
	var st := StyleBoxFlat.new()
	st.bg_color = bg_col
	st.border_color = border_col
	st.border_width_left = 2
	st.border_width_top = 2
	st.border_width_right = 2
	st.border_width_bottom = maxi(bottom_bevel, 2)
	st.set_corner_radius_all(2)
	st.content_margin_left = pad_h
	st.content_margin_right = pad_h
	st.content_margin_top = pad_v
	st.content_margin_bottom = pad_v
	return st

static func style_pixel_button(
	btn: Button,
	normal_bg: Color,
	hover_bg: Color,
	pressed_bg: Color,
	border_col: Color,
	text_col: Color = Color("#FFFFFF")
) -> void:
	btn.add_theme_stylebox_override("normal", make_pixel_btn_box(normal_bg, border_col, 4, 14, 9))
	btn.add_theme_stylebox_override("hover", make_pixel_btn_box(hover_bg, border_col.lightened(0.22), 4, 14, 9))
	btn.add_theme_stylebox_override("pressed", make_pixel_btn_box(pressed_bg, border_col, 2, 14, 10))
	btn.add_theme_color_override("font_color", text_col)
	btn.add_theme_color_override("font_hover_color", Color("#FFFFFF"))
	btn.add_theme_color_override("font_pressed_color", Color("#FFFFFF"))
