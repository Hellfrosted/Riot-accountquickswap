class_name LaunchPicker
extends HBoxContainer

var _group := ButtonGroup.new()
var _default := Button.new()
var _live := Button.new()
var _pbe := Button.new()


func _ready() -> void:
	add_theme_constant_override("separation", 6)
	var caption := Label.new()
	caption.text = "Channel"
	add_child(caption)

	var selected_style := StyleBoxFlat.new()
	selected_style.bg_color = Color(0.25, 0.20, 0.11)
	selected_style.border_color = Color(0.88, 0.74, 0.42)
	selected_style.set_border_width_all(2)
	selected_style.content_margin_left = 14.0
	selected_style.content_margin_right = 14.0
	var selected_text := Color(0.94, 0.90, 0.82)
	for button in [_default, _live, _pbe]:
		button.toggle_mode = true
		button.button_group = _group
		button.custom_minimum_size = Vector2(56, 34)
		button.add_theme_stylebox_override("pressed", selected_style)
		button.add_theme_stylebox_override("hover_pressed", selected_style)
		button.add_theme_color_override("font_pressed_color", selected_text)
		button.add_theme_color_override("font_hover_pressed_color", selected_text)
		add_child(button)
	_default.text = "Default"
	_default.tooltip_text = "Follow the default channel in Settings."
	_live.text = "Live"
	_pbe.text = "PBE"
	_pbe.tooltip_text = "Public Beta Environment"
	load_value(false)


func load_value(use_pbe: Variant, allow_default: bool = false) -> void:
	_default.visible = allow_default
	var button := _default if use_pbe == null and allow_default else (_pbe if bool(use_pbe) else _live)
	for choice in [_default, _live, _pbe]:
		choice.set_pressed_no_signal(choice == button)


func selected_pbe() -> Variant:
	if _default.button_pressed:
		return null
	return _pbe.button_pressed
