class_name SettingsMenuController
extends Control

# Settings view controller.

@onready var _title_label: Label = $Label if has_node("Label") else null
@onready var _container: Container = $GridContainer if has_node("GridContainer") else ($VBoxContainer if has_node("VBoxContainer") else null)

var _cascade_tweens: Array[Tween] = []


func _ready() -> void:
	_ensure_app_audio_card()
	_reorder_cards()
	var title_lbl: Label = _title_label if _title_label else get_node_or_null("Label") as Label
	if title_lbl:
		title_lbl.offset_left = 133.0
		title_lbl.offset_top = 45.0
		title_lbl.offset_right = 600.0
		title_lbl.offset_bottom = 105.0
		title_lbl.add_theme_font_size_override("font_size", 42)
		title_lbl.vertical_alignment = VERTICAL_ALIGNMENT_TOP
	var main_div := get_node_or_null("Panel/title_divider") as TextureRect
	if main_div:
		main_div.offset_left = 53.0
		main_div.offset_top = 72.0
		main_div.offset_right = 363.0
		main_div.offset_bottom = 78.0
		main_div.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
		main_div.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_CENTERED
	# Colors and StyleBoxes remain authored in the scene.


func _ensure_app_audio_card() -> void:
	if not _container or _container.get_node_or_null("AppAudio"):
		return
	var card := Control.new()
	card.name = "AppAudio"
	card.custom_minimum_size = Vector2(0, 68)
	var panel := Panel.new()
	panel.name = "Panel"
	panel.set_anchors_preset(Control.PRESET_FULL_RECT)
	card.add_child(panel)

	var title := Label.new()
	title.name = "Label"
	title.text = "App audio"
	title.set_anchors_preset(Control.PRESET_TOP_LEFT)
	title.offset_left = 14.0
	title.offset_top = 8.0
	title.offset_right = 380.0
	title.offset_bottom = 30.0
	title.add_theme_font_size_override("font_size", 15)
	panel.add_child(title)

	var hint := Label.new()
	hint.name = "Label2"
	hint.text = "Enable or disable interface sound effects."
	hint.set_anchors_preset(Control.PRESET_TOP_LEFT)
	hint.offset_left = 14.0
	hint.offset_top = 32.0
	hint.offset_right = 400.0
	hint.offset_bottom = 58.0
	hint.add_theme_font_size_override("font_size", 11)
	panel.add_child(hint)

	var check := CheckButton.new()
	check.name = "CheckButton"
	check.button_pressed = bool(ConfigManager.get_value("AppAudioEnabled", true))
	check.set_anchors_preset(Control.PRESET_TOP_RIGHT)
	check.offset_left = -150.0
	check.offset_top = 12.0
	check.offset_right = -14.0
	check.offset_bottom = 44.0
	check.toggled.connect(func(enabled: bool) -> void:
		if ConfigManager.set_value_and_save("AppAudioEnabled", enabled):
			SfxManager.set_enabled(enabled)
		else:
			printerr("Settings: Failed to save 'AppAudioEnabled'.")
	)
	panel.add_child(check)
	_container.add_child(card)


func _reorder_cards() -> void:
	if not _container:
		return
	var preferred: Array[String] = ["cleanlogs", "resolution", "AppearOffline", "syncsettings", "vanguard", "lang", "deleteall"]
	var index: int = 0
	for card_name in preferred:
		var card := _container.get_node_or_null(card_name)
		if card:
			_container.move_child(card, index)
			index += 1


# Plays a crisp, staggered cascade entrance animation for all settings cards.
func play_cascade_entrance() -> void:
	for tw in _cascade_tweens:
		if tw and tw.is_valid():
			tw.kill()
	_cascade_tweens.clear()

	# Title animation
	var title_lbl: Label = _title_label if _title_label else get_node_or_null("Label")
	if title_lbl and is_instance_valid(title_lbl):
		title_lbl.modulate.a = 0.0
		var title_has_offset: bool = "offset_transform_enabled" in title_lbl
		if title_has_offset:
			title_lbl.set("offset_transform_enabled", true)
			title_lbl.set("offset_transform_position", Vector2(0.0, -8.0))
			title_lbl.set("offset_transform_visual_only", true)
		else:
			title_lbl.position.y = 37.0

		var title_tween := title_lbl.create_tween().set_parallel(true)
		_cascade_tweens.append(title_tween)
		title_tween.tween_property(title_lbl, "modulate:a", 1.0, 0.16).set_trans(Tween.TRANS_QUAD).set_ease(Tween.EASE_OUT)
		if title_has_offset:
			title_tween.tween_property(title_lbl, "offset_transform_position", Vector2.ZERO, 0.18).set_trans(Tween.TRANS_QUAD).set_ease(Tween.EASE_OUT)
		else:
			title_tween.tween_property(title_lbl, "position:y", 45.0, 0.18).set_trans(Tween.TRANS_QUAD).set_ease(Tween.EASE_OUT)

	# Cards cascade inside GridContainer / VBoxContainer
	var container_node: Container = _container if _container else (get_node_or_null("GridContainer") if get_node_or_null("GridContainer") else get_node_or_null("VBoxContainer"))
	if not container_node or not is_instance_valid(container_node):
		return

	var children := container_node.get_children()
	for i in range(children.size()):
		var child = children[i]
		if not child is Control or not is_instance_valid(child):
			continue

		child.modulate.a = 0.0

		var has_offset: bool = "offset_transform_enabled" in child
		if has_offset:
			child.set("offset_transform_enabled", true)
			child.set("offset_transform_pivot_ratio", Vector2(0.5, 0.5))
			child.set("offset_transform_scale", Vector2(0.96, 0.96))
			child.set("offset_transform_visual_only", false)
		else:
			var sz: Vector2 = child.size
			if sz.x <= 0 or sz.y <= 0:
				sz = child.get_combined_minimum_size()
			if sz.x > 0 and sz.y > 0:
				child.pivot_offset = Vector2(sz.x * 0.5, sz.y * 0.5)
			child.scale = Vector2(0.96, 0.96)

		var delay: float = 0.03 + (i * 0.04) # Stagger 40ms per card
		var tween := child.create_tween().set_parallel(true)
		_cascade_tweens.append(tween)

		tween.tween_property(child, "modulate:a", 1.0, 0.16).set_delay(delay).set_trans(Tween.TRANS_QUAD).set_ease(Tween.EASE_OUT)
		if has_offset:
			tween.tween_property(child, "offset_transform_scale", Vector2.ONE, 0.20).set_delay(delay).set_trans(Tween.TRANS_BACK).set_ease(Tween.EASE_OUT)
		else:
			tween.tween_property(child, "scale", Vector2.ONE, 0.20).set_delay(delay).set_trans(Tween.TRANS_BACK).set_ease(Tween.EASE_OUT)
