class_name ResolutionSettingController
extends Control

# Window-size presets are optional shortcuts; the native window can also be
# resized freely. The current size is reflected as Custom when it is not a preset.
#
# Every preset uses the same 1280x720 reference resolution so the UI scales
# consistently as the window is resized.

const CONFIG_KEY := "WindowResolution"

# Matching project.godot (window/size/viewport_width/height).
const DESIGN_SIZE := Vector2i(1280, 720)

const RESOLUTIONS: Array[Vector2i] = [
	Vector2i(1024, 576),   # Small, 16:9
	Vector2i(1280, 720),   # Default, 16:9
	Vector2i(1440, 810),   # 16:9
	Vector2i(1600, 900),   # 16:9
	Vector2i(1920, 1080),  # Full HD, 16:9
	Vector2i(2560, 1080),  # Ultrawide Full HD, 21:9
	Vector2i(3440, 1440),  # Ultrawide 1440p, 21:9 (the common 21:9 monitor size)
	Vector2i(3840, 1600),  # Ultrawide 4K, 21:9
	Vector2i(5120, 2160),  # Super Ultrawide, 32:9
]

const RESOLUTION_LABELS: Array[String] = [
	"1024 × 576 (Small)",
	"1280 × 720 (Default)",
	"1440 × 810",
	"1600 × 900",
	"1920 × 1080 (Full HD)",
	"2560 × 1080 (Ultrawide)",
	"3440 × 1440 (Ultrawide 1440p)",
	"3840 × 1600 (Ultrawide 4K)",
	"5120 × 2160 (Super Ultrawide)",
]

const DEFAULT_INDEX := 1 # 1280x720

@onready var _option: OptionButton = $Panel/OptionButton if has_node("Panel/OptionButton") else null


func _ready() -> void:
	if not _option:
		return
	_option.clear()
	for i in range(RESOLUTION_LABELS.size()):
		_option.add_item(RESOLUTION_LABELS[i], i)
	_option.add_item("Custom")
	_option.item_selected.connect(_on_resolution_selected)
	var win := get_window()
	if win and not win.size_changed.is_connected(_sync_selected_size):
		win.size_changed.connect(_sync_selected_size)
	_load_and_apply_saved_resolution()
	call_deferred("_sync_selected_size")


func _on_resolution_selected(index: int) -> void:
	if index < 0 or index >= RESOLUTIONS.size():
		return
	var res := RESOLUTIONS[index]
	_apply_resolution(res)
	_save_resolution(index)


func _apply_resolution(res: Vector2i) -> void:
	var win := get_window()
	if not win:
		return
	win.size = res

	# One reference resolution for all presets: 1440x810 scales by 1.125,
	# 1920x1080 by 1.5, 3440x1440 by 2. The UI therefore grows with the window
	# instead of suddenly doubling between presets. EXPAND keeps ultrawide
	# windows filled instead of letterboxing the 16:9 reference.
	win.content_scale_size = DESIGN_SIZE
	win.content_scale_aspect = Window.CONTENT_SCALE_ASPECT_EXPAND

	# Center the window on the current screen.
	var screen_id := win.current_screen
	var screen_pos := DisplayServer.screen_get_position(screen_id)
	var screen_size := DisplayServer.screen_get_size(screen_id)
	var center_offset := Vector2i(
		int((screen_size.x - res.x) / 2.0),
		int((screen_size.y - res.y) / 2.0)
	)
	win.position = screen_pos + center_offset


func _load_and_apply_saved_resolution() -> void:
	var saved_index: int = DEFAULT_INDEX
	var config = JsonFile.load_data(AppPaths.CONFIG_FILE)
	var has_saved_size := false
	if config is Dictionary:
		var loaded: Variant = config.get(CONFIG_KEY, DEFAULT_INDEX)
		if loaded is int or loaded is float:
			var idx := int(loaded)
			if idx >= 0 and idx < RESOLUTIONS.size():
				saved_index = idx
		var saved_size: Variant = config.get("WindowSize", [])
		if saved_size is Array and saved_size.size() >= 2:
			has_saved_size = (saved_size[0] is int or saved_size[0] is float) and (saved_size[1] is int or saved_size[1] is float)
	if _option:
		_option.select(saved_index)
	if not has_saved_size:
		_apply_resolution(RESOLUTIONS[saved_index])


func _sync_selected_size() -> void:
	if not _option:
		return
	var window := get_window()
	if not window:
		return
	var selected_index := RESOLUTIONS.find(window.size)
	_option.select(selected_index if selected_index >= 0 else RESOLUTIONS.size())


func _save_resolution(index: int) -> void:
	var config = JsonFile.load_data(AppPaths.CONFIG_FILE)
	if not config is Dictionary:
		config = {}
	config[CONFIG_KEY] = index
	if not JsonFile.save_data(AppPaths.CONFIG_FILE, config):
		printerr("Resolution: Failed to save resolution setting.")
