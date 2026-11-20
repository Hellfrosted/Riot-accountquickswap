class_name RiotClientSettingsSync
extends RefCounted

# Shares the Riot Client's own settings across every profile.
#
# RiotSwitcher already backs up the per-profile *session* files (login tokens,
# Sessions folder) so accounts stay separate. Those must never be shared. The
# files handled here are user preferences only: language, volume, window
# behaviour and the client's UI settings. When enabled, whichever profile is
# closed last updates a single shared snapshot that is deployed before the
# next profile starts.

const CONFIG_KEY_ENABLED := "SyncRiotClientSettings"
const MASTER_DIR := "user://shared_riot_client_settings/"

# [filename, base] - "local_app_data" resolves under %LOCALAPPDATA%,
# "install_dir" is the configured Riot Client installation folder.
const SHARED_FILES: Array[Dictionary] = [
	{
		"filename": "RiotClientSettings.yaml",
		"base": "local_app_data",
		"rel_path": "Riot Games/Riot Client/Config/RiotClientSettings.yaml",
	},
	{
		"filename": "client.settings.yaml",
		"base": "install_dir",
		"rel_path": "Config/client.settings.yaml",
	},
]

static var _io_mutex := Mutex.new()


static func is_enabled() -> bool:
	return bool(ConfigManager.get_value(CONFIG_KEY_ENABLED, false))


static func has_master() -> bool:
	for file_def in SHARED_FILES:
		if FileAccess.file_exists(MASTER_DIR.path_join(str(file_def["filename"]))):
			return true
	return false


# Resolves live paths. Returns a Dictionary of filename -> absolute path for
# files that exist (or whose parent directory exists).
static func live_paths(riot_install_dir: String) -> Dictionary:
	var result := {}
	var local_app_data := OS.get_environment("LOCALAPPDATA")
	for file_def in SHARED_FILES:
		var base_path := ""
		match str(file_def["base"]):
			"local_app_data":
				if local_app_data.is_empty():
					continue
				base_path = local_app_data
			"install_dir":
				if riot_install_dir.is_empty():
					continue
				base_path = riot_install_dir
		if base_path.is_empty():
			continue
		var path := base_path.path_join(str(file_def["rel_path"]))
		if FileAccess.file_exists(path) or DirAccess.dir_exists_absolute(path.get_base_dir()):
			result[str(file_def["filename"])] = path
	return result


# Copies the live Riot Client preferences into the shared master snapshot.
static func capture_from_live(riot_install_dir: String) -> bool:
	_io_mutex.lock()
	var ok := _capture_unlocked(riot_install_dir)
	_io_mutex.unlock()
	return ok


static func _capture_unlocked(riot_install_dir: String) -> bool:
	if not is_enabled():
		return false
	var paths := live_paths(riot_install_dir)
	if paths.is_empty():
		return false
	if DirAccess.make_dir_recursive_absolute(MASTER_DIR) != OK:
		printerr("[RiotClientSettings] Could not create master directory.")
		return false

	var captured := false
	for filename in paths.keys():
		var src := str(paths[filename])
		if not FileAccess.file_exists(src):
			continue
		var dst := MASTER_DIR.path_join(str(filename))
		if DirAccess.copy_absolute(src, dst) == OK:
			captured = true
		else:
			printerr("[RiotClientSettings] Failed to capture '%s'." % filename)
	if captured:
		print("[RiotClientSettings] Shared Riot Client settings captured.")
	return captured


# Deploys the shared snapshot over the live Riot Client preferences.
static func deploy_to_live(riot_install_dir: String) -> bool:
	_io_mutex.lock()
	var ok := _deploy_unlocked(riot_install_dir)
	_io_mutex.unlock()
	return ok


static func _deploy_unlocked(riot_install_dir: String) -> bool:
	if not is_enabled() or not has_master():
		return false
	var paths := live_paths(riot_install_dir)
	var deployed := false
	for filename in paths.keys():
		var src := MASTER_DIR.path_join(str(filename))
		if not FileAccess.file_exists(src):
			continue
		var dst := str(paths[filename])
		DirAccess.make_dir_recursive_absolute(dst.get_base_dir())
		if DirAccess.copy_absolute(src, dst) == OK:
			deployed = true
		else:
			printerr("[RiotClientSettings] Failed to deploy '%s'." % filename)
	if deployed:
		print("[RiotClientSettings] Shared Riot Client settings applied.")
	return deployed
