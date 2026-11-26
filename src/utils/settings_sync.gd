class_name SettingsSync
extends RefCounted

const MASTER_KEY := "SyncSettingsEnabled"
const TFT_KEY := "SyncTftSettings"
const VALORANT_KEY := "SyncValorantSettings"
const GameVideo := preload("res://src/utils/game_video_settings_sync.gd")
const VIDEO_TARGETS := {TFT_KEY: GameVideo.TFT, VALORANT_KEY: GameVideo.VALORANT_HOST}


static func master_enabled() -> bool:
	# Existing installations keep their choices until they use the master switch.
	return bool(ConfigManager.get_value(MASTER_KEY,
		bool(ConfigManager.get_value("SyncGameSettings", false))
		or bool(ConfigManager.get_value("SyncRiotClientSettings", false))
		or bool(ConfigManager.get_value(TFT_KEY, false))
		or bool(ConfigManager.get_value(VALORANT_KEY, false))))


static func enabled(key: String) -> bool:
	return master_enabled() and bool(ConfigManager.get_value(key, false))


# Only machine-level files are eligible. We cannot map VALORANT account folders to
# Switcher profiles, so never deploy to a scoped folder.
static func capture_game_video() -> void:
	for key: String in VIDEO_TARGETS:
		if not enabled(key):
			continue
		var target: String = VIDEO_TARGETS[key]
		var snapshot := GameVideo.capture(target)
		if not snapshot.is_empty():
			JsonFile.save_data(_snapshot_path(target), snapshot)


static func deploy_game_video() -> void:
	for key: String in VIDEO_TARGETS:
		if not enabled(key):
			continue
		var target: String = VIDEO_TARGETS[key]
		var snapshot: Variant = JsonFile.load_data(_snapshot_path(target))
		if snapshot is Dictionary:
			var result := GameVideo.deploy(target, snapshot)
			if result != OK and result != ERR_BUSY and result != ERR_UNAVAILABLE:
				push_warning("Could not apply %s video settings (error %d)." % [target, result])


static func _snapshot_path(target: String) -> String:
	return AppPaths.SHARED_GAME_SETTINGS_DIR.get_base_dir().path_join("shared_video").path_join(target + ".json")
