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
	for button in [_default, _live, _pbe]:
		button.toggle_mode = true
		button.button_group = _group
		button.custom_minimum_size = Vector2(56, 34)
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
