class_name SettingsMenuController
extends Control

# Settings view controller.

const CARD_WIDTH := 480.0
const CARD_HEIGHT := 86.0
const CATEGORIES := {
	"All settings": [],
	"Appearance": ["cleanlogs", "resolution", "TextScale", "AppAudio", "lang"],
	"Client": ["syncsettings", "SyncRiotClientSettings", "UsePbe", "AppearOffline", "vanguard"],
	"App & data": ["CloseToTray", "CheckForUpdates", "backup_profiles", "deleteall"],
}
const FONT_DISPLAY: FontFile = preload("res://assets/fonts/BeaufortforLoL-Bold.otf")
const FONT_BODY: FontFile = preload("res://assets/fonts/Spiegel-Regular.otf")
const TEXT_SCALES: Array[float] = [1.0, 1.15, 1.25, 1.5, 1.75, 2.0]

@onready var _title_label: Label = $Label if has_node("Label") else null
@onready var _container: Container = $GridContainer if has_node("GridContainer") else ($VBoxContainer if has_node("VBoxContainer") else null)

var _category_picker: OptionButton
var _cascade_tweens: Array[Tween] = []


func _ready() -> void:
	_ensure_scrollable_grid()
	_ensure_pbe_card()
	_ensure_riot_client_sync_card()
	_ensure_close_to_tray_card()
	_ensure_update_card()
	_ensure_app_audio_card()
	_ensure_text_scale_card()
	_reorder_cards()
	_layout_cards()
	_add_category_picker()
	var scroll := get_node_or_null("SettingsScroll") as ScrollContainer
	if scroll:
		scroll.resized.connect(_update_grid_columns)
		scroll.get_v_scroll_bar().visibility_changed.connect(_update_grid_columns)
	_update_grid_columns.call_deferred()
	var title_lbl: Label = _title_label if _title_label else get_node_or_null("Label") as Label
	if title_lbl:
		title_lbl.offset_left = 133.0
		title_lbl.offset_top = 45.0
		title_lbl.offset_right = 600.0
		title_lbl.offset_bottom = 105.0
		title_lbl.add_theme_font_size_override("font_size", 42)
		title_lbl.vertical_alignment = VERTICAL_ALIGNMENT_TOP
		title_lbl.minimum_size_changed.connect(_update_header_clearance)
		_update_header_clearance.call_deferred()
	var main_div := get_node_or_null("Panel/title_divider") as TextureRect
	if main_div:
		main_div.offset_left = 53.0
		main_div.offset_top = 72.0
		main_div.offset_right = 363.0
		main_div.offset_bottom = 78.0
		main_div.expand_mode = TextureRect.EXPAND_IGNORE_SIZE
		main_div.stretch_mode = TextureRect.STRETCH_KEEP_ASPECT_CENTERED
	# Colors and StyleBoxes remain authored in the scene.


func _update_header_clearance() -> void:
	var scroll := get_node_or_null("SettingsScroll") as ScrollContainer
	if _title_label and scroll:
		var header_bottom := 45.0 + _title_label.get_combined_minimum_size().y
		_category_picker.position.y = header_bottom + 12.0
		scroll.offset_top = _category_picker.position.y + _category_picker.size.y + 12.0


func _add_category_picker() -> void:
	_category_picker = OptionButton.new()
	_category_picker.position.x = 133.0
	_category_picker.custom_minimum_size = Vector2(180, 34)
	_category_picker.tooltip_text = "Filter settings by category"
	for title in CATEGORIES:
		_category_picker.add_item(title)
	_category_picker.item_selected.connect(_select_category)
	add_child(_category_picker)


func _select_category(index: int) -> void:
	var show_cards: Array = CATEGORIES.values()[index]
	for card in _container.get_children():
		card.visible = show_cards.is_empty() or String(card.name) in show_cards
	var scroll := get_node("SettingsScroll") as ScrollContainer
	scroll.scroll_vertical = 0


# The grid now holds more cards than fit at once. Wrap it in a scroll container
# while keeping GridContainer as the cards' direct parent.
func _ensure_scrollable_grid() -> void:
	if not _container or _container.get_parent() != self:
		return
	var grid := _container as Control
	if not grid:
		return
	var scroll := ScrollContainer.new()
	scroll.name = "SettingsScroll"
	scroll.set_anchors_preset(Control.PRESET_FULL_RECT)
	scroll.offset_left = grid.offset_left
	scroll.offset_top = grid.offset_top
	scroll.offset_right = grid.offset_right
	scroll.offset_bottom = grid.offset_bottom
	scroll.horizontal_scroll_mode = ScrollContainer.SCROLL_MODE_DISABLED
	var insert_at := grid.get_index()
	add_child(scroll)
	move_child(scroll, insert_at)
	grid.reparent(scroll)
	grid.set_anchors_preset(Control.PRESET_TOP_LEFT)
	grid.offset_left = 0.0
	grid.offset_top = 0.0
	grid.offset_right = 0.0
	grid.offset_bottom = 0.0
	grid.size_flags_vertical = Control.SIZE_FILL
	grid.size_flags_horizontal = Control.SIZE_EXPAND_FILL


# Global fallback for profiles that have no explicit patchline choice.
# Individual profiles can override this in Add/Edit Profile.
func _ensure_pbe_card() -> void:
	if not _container or _container.get_node_or_null("UsePbe"):
		return
	var card := Control.new()
	card.name = "UsePbe"
	card.custom_minimum_size = Vector2(0, 68)
	var panel := Panel.new()
	panel.name = "Panel"
	panel.set_anchors_preset(Control.PRESET_FULL_RECT)
	card.add_child(panel)

	var title := Label.new()
	title.name = "Label"
	title.text = "PBE by default"
	title.set_anchors_preset(Control.PRESET_TOP_LEFT)
	title.offset_left = 14.0
	title.offset_top = 8.0
	title.offset_right = 380.0
	title.offset_bottom = 30.0
	title.add_theme_font_size_override("font_size", 15)
	panel.add_child(title)

	var hint := Label.new()
	hint.name = "Label2"
	hint.text = "Launch PBE for profiles without a patchline choice. Per-profile setting wins."
	hint.set_anchors_preset(Control.PRESET_TOP_LEFT)
	hint.offset_left = 14.0
	hint.offset_top = 32.0
	hint.offset_right = 400.0
	hint.offset_bottom = 58.0
	hint.add_theme_font_size_override("font_size", 11)
	panel.add_child(hint)

	var check := CheckButton.new()
	check.name = "CheckButton"
	check.button_pressed = bool(ConfigManager.get_value("UsePbe", false))
	check.set_anchors_preset(Control.PRESET_TOP_RIGHT)
	check.offset_left = -150.0
	check.offset_top = 12.0
	check.offset_right = -14.0
	check.offset_bottom = 44.0
	check.toggled.connect(func(pressed: bool) -> void:
		ConfigManager.set_value_and_save("UsePbe", pressed)
		LeagueSettingsSync.clear_league_dir_cache()
	)
	panel.add_child(check)
	_container.add_child(card)


# Shares client preferences (language, volume, UI) while keeping login
# sessions separate. The existing "Game settings" card handles League only.
func _ensure_riot_client_sync_card() -> void:
	if not _container or _container.get_node_or_null("SyncRiotClientSettings"):
		return
	var card := Control.new()
	card.name = "SyncRiotClientSettings"
	card.custom_minimum_size = Vector2(0, 68)
	var panel := Panel.new()
	panel.name = "Panel"
	panel.set_anchors_preset(Control.PRESET_FULL_RECT)
	card.add_child(panel)

	var title := Label.new()
	title.name = "Label"
	title.text = "Riot Client settings"
	title.set_anchors_preset(Control.PRESET_TOP_LEFT)
	title.offset_left = 14.0
	title.offset_top = 8.0
	title.offset_right = 380.0
	title.offset_bottom = 30.0
	title.add_theme_font_size_override("font_size", 15)
	panel.add_child(title)

	var hint := Label.new()
	hint.name = "Label2"
	hint.text = "Share client preferences across profiles. Login sessions stay separate."
	hint.set_anchors_preset(Control.PRESET_TOP_LEFT)
	hint.offset_left = 14.0
	hint.offset_top = 32.0
	hint.offset_right = 400.0
	hint.offset_bottom = 58.0
	hint.add_theme_font_size_override("font_size", 11)
	panel.add_child(hint)

	var check := CheckButton.new()
	check.name = "CheckButton"
	check.button_pressed = bool(ConfigManager.get_value(RiotClientSettingsSync.CONFIG_KEY_ENABLED, false))
	check.set_anchors_preset(Control.PRESET_TOP_RIGHT)
	check.offset_left = -150.0
	check.offset_top = 12.0
	check.offset_right = -14.0
	check.offset_bottom = 44.0
	check.toggled.connect(func(pressed: bool) -> void:
		ConfigManager.set_value_and_save(RiotClientSettingsSync.CONFIG_KEY_ENABLED, pressed)
		if pressed:
			RiotClientSettingsSync.capture_from_live(String(ConfigManager.get_value("RiotClientLocation", "")))
	)
	panel.add_child(check)
	_container.add_child(card)


# Keep the existing config key for saved preferences; the supported main-window
# action is minimization, not hiding. The tray icon's Exit entry always quits.
func _ensure_close_to_tray_card() -> void:
	if not _container or _container.get_node_or_null("CloseToTray"):
		return
	var card := Control.new()
	card.name = "CloseToTray"
	card.custom_minimum_size = Vector2(0, 68)
	var panel := Panel.new()
	panel.name = "Panel"
	panel.set_anchors_preset(Control.PRESET_FULL_RECT)
	card.add_child(panel)

	var title := Label.new()
	title.name = "Label"
	title.text = "Minimize on close"
	title.set_anchors_preset(Control.PRESET_TOP_LEFT)
	title.offset_left = 14.0
	title.offset_top = 8.0
	title.offset_right = 380.0
	title.offset_bottom = 30.0
	title.add_theme_font_size_override("font_size", 15)
	panel.add_child(title)

	var hint := Label.new()
	hint.name = "Label2"
	hint.text = "Keep the launcher running when closing its window. Turn off to exit instead."
	hint.set_anchors_preset(Control.PRESET_TOP_LEFT)
	hint.offset_left = 14.0
	hint.offset_top = 32.0
	hint.offset_right = 400.0
	hint.offset_bottom = 58.0
	hint.add_theme_font_size_override("font_size", 11)
	panel.add_child(hint)

	var check := CheckButton.new()
	check.name = "CheckButton"
	check.button_pressed = bool(ConfigManager.get_value("CloseToTray", Constants.DEFAULT_CLOSE_TO_TRAY))
	check.set_anchors_preset(Control.PRESET_TOP_RIGHT)
	check.offset_left = -150.0
	check.offset_top = 12.0
	check.offset_right = -14.0
	check.offset_bottom = 44.0
	check.toggled.connect(func(pressed: bool) -> void:
		ConfigManager.set_value_and_save("CloseToTray", pressed)
	)
	panel.add_child(check)
	_container.add_child(card)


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
	hint.text = ""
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


# The updater only shows a notification with a link to the releases page; it
# never downloads or installs anything on its own.
func _ensure_update_card() -> void:
	if not _container or _container.get_node_or_null("CheckForUpdates"):
		return
	var card := Control.new()
	card.name = "CheckForUpdates"
	card.custom_minimum_size = Vector2(0, 68)
	var panel := Panel.new()
	panel.name = "Panel"
	panel.set_anchors_preset(Control.PRESET_FULL_RECT)
	card.add_child(panel)

	var title := Label.new()
	title.name = "Label"
	title.text = "Check for updates"
	title.set_anchors_preset(Control.PRESET_TOP_LEFT)
	title.offset_left = 14.0
	title.offset_top = 8.0
	title.offset_right = 380.0
	title.offset_bottom = 30.0
	title.add_theme_font_size_override("font_size", 15)
	panel.add_child(title)

	var hint := Label.new()
	hint.name = "Label2"
	hint.text = "Notification only. Nothing is downloaded or installed automatically."
	hint.set_anchors_preset(Control.PRESET_TOP_LEFT)
	hint.offset_left = 14.0
	hint.offset_top = 32.0
	hint.offset_right = 400.0
	hint.offset_bottom = 58.0
	hint.add_theme_font_size_override("font_size", 11)
	panel.add_child(hint)

	var check := CheckButton.new()
	check.name = "CheckButton"
	check.button_pressed = bool(ConfigManager.get_value("CheckForUpdates", true))
	check.set_anchors_preset(Control.PRESET_TOP_RIGHT)
	check.offset_left = -150.0
	check.offset_top = 12.0
	check.offset_right = -14.0
	check.offset_bottom = 44.0
	check.toggled.connect(func(pressed: bool) -> void:
		ConfigManager.set_value_and_save("CheckForUpdates", pressed)
	)
	panel.add_child(check)
	_container.add_child(card)


func _ensure_text_scale_card() -> void:
	if not _container or _container.has_node("TextScale"):
		return
	var card := Control.new()
	card.name = "TextScale"
	var panel := Panel.new()
	panel.name = "Panel"
	panel.set_anchors_preset(Control.PRESET_FULL_RECT)
	card.add_child(panel)
	var title := Label.new()
	title.name = "Label"
	title.text = "Text size"
	panel.add_child(title)
	var option := OptionButton.new()
	option.name = "OptionButton"
	var saved_value: Variant = ConfigManager.get_value("TextScale", 1.0)
	var saved_scale := 1.0
	if saved_value is int or saved_value is float:
		saved_scale = float(saved_value)
	for index in range(TEXT_SCALES.size()):
		option.add_item("%d%%" % roundi(TEXT_SCALES[index] * 100.0))
		if is_equal_approx(saved_scale, TEXT_SCALES[index]):
			option.select(index)
	option.item_selected.connect(func(index: int) -> void:
		ConfigManager.set_value_and_save("TextScale", TEXT_SCALES[index])
	)
	var source := _container.get_node_or_null("resolution/Panel/OptionButton") as OptionButton
	if source:
		for style_name in ["normal", "hover", "pressed", "hover_pressed", "focus", "disabled"]:
			option.add_theme_stylebox_override(style_name, source.get_theme_stylebox(style_name))
	panel.add_child(option)
	_container.add_child(card)


func _layout_cards() -> void:
	if not _container:
		return
	var source := _container.get_node_or_null("syncsettings/Panel") as Panel
	if not source:
		return
	var panel_style := source.get_theme_stylebox("panel")
	var title_color := (source.get_node("Label") as Label).get_theme_color("font_color")
	var hint_color := (source.get_node("Label2") as Label).get_theme_color("font_color")
	# Child controllers have completed _ready and cached their original controls.
	for child in _container.get_children():
		var card := child as Control
		if not card:
			continue
		var panel := card.get_node_or_null("Panel") as Panel
		if not panel:
			continue
		var controls := panel.get_children()
		panel.add_theme_stylebox_override("panel", panel_style)
		card.custom_minimum_size = Vector2(0, CARD_HEIGHT)
		card.size_flags_horizontal = Control.SIZE_EXPAND_FILL
		var margin := MarginContainer.new()
		margin.name = "CardContent"
		panel.add_child(margin)
		margin.set_anchors_and_offsets_preset(Control.PRESET_FULL_RECT)
		for side in ["left", "right"]:
			margin.add_theme_constant_override("margin_" + side, 16)
		for side in ["top", "bottom"]:
			margin.add_theme_constant_override("margin_" + side, 12)
		var content := VBoxContainer.new()
		content.add_theme_constant_override("separation", 4)
		margin.add_child(content)
		var actions := HFlowContainer.new()
		actions.name = "Actions"
		actions.add_theme_constant_override("h_separation", 12)
		actions.add_theme_constant_override("v_separation", 4)
		content.add_child(actions)
		for control in controls:
			if not control is Control:
				continue
			control.set_anchors_and_offsets_preset(Control.PRESET_TOP_LEFT)
			control.custom_minimum_size = Vector2.ZERO
			if control is Label:
				if (control as Label).text.is_empty():
					# Empty hints are redundant filler, not meaningful control states.
					control.queue_free()
					continue
				var is_title: bool = control.name == "Label"
				control.add_theme_font_override("font", FONT_DISPLAY if is_title else FONT_BODY)
				control.add_theme_font_size_override("font_size", 20 if is_title else 13)
				if control.name != "status_label":
					control.add_theme_color_override("font_color", title_color if is_title else hint_color)
				control.autowrap_mode = TextServer.AUTOWRAP_WORD_SMART
				control.size_flags_horizontal = Control.SIZE_EXPAND_FILL
				control.reparent(content, false)
				if is_title:
					content.move_child(control, 0)
			else:
				if control is OptionButton:
					control.fit_to_longest_item = false
					control.clip_text = true
					control.custom_minimum_size.x = 180.0
					control.size_flags_horizontal = Control.SIZE_EXPAND_FILL
				control.custom_minimum_size.y = 32.0
				control.reparent(actions, false)
		# Panel and Control do not propagate content minimum sizes to the grid.
		margin.minimum_size_changed.connect(_update_card_height.bind(card, margin))
		_update_card_height(card, margin)


func _update_card_height(card: Control, content: MarginContainer) -> void:
	card.custom_minimum_size.y = maxf(CARD_HEIGHT, content.get_combined_minimum_size().y)


func _update_grid_columns() -> void:
	var grid := _container as GridContainer
	var scroll := get_node_or_null("SettingsScroll") as ScrollContainer
	if not grid or not scroll:
		return
	var available := scroll.size.x
	var bar := scroll.get_v_scroll_bar()
	if bar.visible:
		available -= bar.size.x
	var separation := float(grid.get_theme_constant("h_separation"))
	grid.columns = clampi(int((available + separation) / (CARD_WIDTH + separation)), 1, 2)
	# A single column may be narrower than the preferred authored card width.
	var control_width := minf(180.0, maxf(0.0, available - 32.0))
	for option in grid.find_children("*", "OptionButton", true, false):
		(option as OptionButton).custom_minimum_size.x = control_width


func _reorder_cards() -> void:
	if not _container:
		return
	var preferred: Array[String] = ["cleanlogs", "resolution", "TextScale", "syncsettings", "SyncRiotClientSettings", "AppAudio", "UsePbe", "CloseToTray", "CheckForUpdates", "AppearOffline", "vanguard", "lang", "deleteall"]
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
