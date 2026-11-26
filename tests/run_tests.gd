extends SceneTree

# Dependency-free headless tests for pure GDScript helpers that the Verus proof
# does not cover. Run from the repository root with:
#   godot --headless --path . --script res://tests/run_tests.gd
#
# Exits non-zero on failure so a shell or git hook can treat it as a check.

const AppPaths = preload("res://src/utils/paths.gd")
const GameVideoSync = preload("res://src/utils/game_video_settings_sync.gd")

var _passed := 0
var _failed: Array[String] = []


func _initialize() -> void:
	call_deferred("_run")


func _run() -> void:
	_test_dir_names()
	_test_background_paths()
	_test_join_contained()
	_properties()
	_test_game_video_sync()
	_report()


func _expect(label: String, condition: bool) -> void:
	if condition:
		_passed += 1
	else:
		_failed.append(label)


func _test_dir_names() -> void:
	_expect("dir name: empty rejected", not AppPaths.is_safe_dir_name(""))
	_expect("dir name: dot rejected", not AppPaths.is_safe_dir_name("."))
	_expect("dir name: double dot rejected", not AppPaths.is_safe_dir_name(".."))
	_expect("dir name: plain accepted", AppPaths.is_safe_dir_name("profile_abc"))
	_expect("dir name: forward slash rejected", not AppPaths.is_safe_dir_name("a/b"))
	_expect("dir name: backslash rejected", not AppPaths.is_safe_dir_name("a\\b"))
	_expect("dir name: drive colon rejected", not AppPaths.is_safe_dir_name("C:temp"))


func _test_background_paths() -> void:
	_expect("background: empty allowed", AppPaths.is_safe_background_path(""))
	_expect("background: bundled res allowed", AppPaths.is_safe_background_path("res://assets/bg.png"))
	_expect("background: res traversal rejected", not AppPaths.is_safe_background_path("res://assets/../secret.png"))
	_expect("background: local file allowed", AppPaths.is_safe_background_path("user://backgrounds/bg.png"))
	_expect("background: nested rejected", not AppPaths.is_safe_background_path("user://backgrounds/nested/bg.png"))
	_expect("background: backslash rejected", not AppPaths.is_safe_background_path("user://backgrounds/bg\\evil.png"))
	_expect("background: colon rejected", not AppPaths.is_safe_background_path("user://backgrounds/bg:evil.png"))
	_expect("background: folder itself rejected", not AppPaths.is_safe_background_path("user://backgrounds/"))
	_expect("background: parent rejected", not AppPaths.is_safe_background_path("user://backgrounds/.."))
	_expect("background: outside folder rejected", not AppPaths.is_safe_background_path("user://data/configs.json"))


func _test_join_contained() -> void:
	const base := "user://profiles/"
	_expect("join: simple", AppPaths.join_contained(base, "profile_1") == "user://profiles/profile_1")
	_expect("join: nested", AppPaths.join_contained(base, "a/b.txt") == "user://profiles/a/b.txt")
	_expect("join: empty rejected", AppPaths.join_contained(base, "") == "")
	_expect("join: absolute rejected", AppPaths.join_contained(base, "/etc/passwd") == "")
	_expect("join: drive letter rejected", AppPaths.join_contained(base, "C:/evil") == "")
	_expect("join: parent rejected", AppPaths.join_contained(base, "..") == "")
	_expect("join: backslash parent rejected", AppPaths.join_contained(base, "..\\evil") == "")
	_expect("join: embedded parent rejected", AppPaths.join_contained(base, "a/../b") == "")
	_expect("join: embedded backslash parent rejected", AppPaths.join_contained(base, "a/..\\b") == "")


# Generated inputs instead of only hand-picked examples: assert the containment
# invariant for every accepted path, and that separators/colon never pass the
# directory-name guard.
func _properties() -> void:
	var rng := RandomNumberGenerator.new()
	rng.seed = 20261124
	var alphabet := "abcXYZ019._-/\\: "
	for i in 1000:
		var sample := ""
		for j in rng.randi_range(1, 12):
			sample += alphabet[rng.randi_range(0, alphabet.length() - 1)]
		const base := "user://profiles/"
		var joined := AppPaths.join_contained(base, sample)
		if not joined.is_empty():
			var relative_part := joined.substr(base.length())
			_expect("property: joined path stays contained: %s" % sample, \
					joined.begins_with(base) and not relative_part.contains(":") and not relative_part.contains("\\"))
		if sample.contains("/") or sample.contains("\\") or sample.contains(":"):
			_expect("property: separator rejected as dir name: %s" % sample, not AppPaths.is_safe_dir_name(sample))


func _test_game_video_sync() -> void:
	var tft := GameVideoSync.TFT
	var header := "[/Script/TFTSettings.TFTUserSettings]"
	var source := header + "\nFrameRateLimit=120.000000\nGraphicsSettings=(Opaque=1)\n"
	source += "LastPlayedRankedGameId=synthetic\n[ScalabilityGroups]\nsg.ShadowQuality=2\n"
	source += "[/Script/Engine.GameUserSettings]\nFrameRateLimit=30\n"
	var snapshot := GameVideoSync.capture_text(tft, source)
	_expect("video snapshot contains only allowlisted scalars", snapshot == {
		"target": tft, "values": {
			"/script/tftsettings.tftusersettings:frameratelimit": "120.000000",
			"scalabilitygroups:sg.shadowquality": "2",
		},
	})
	var destination := "\ufeff" + header + "\r\n FrameRateLimit = 60.000000  \r\n"
	destination += "; keep comment\nGraphicsSettings=(Opaque=2)\r\nLastPlayedRankedGameId=other"
	var expected := destination.replace("60.000000", "120.000000")
	_expect("video merge preserves BOM, mixed newlines, unknown entries and missing keys",
		GameVideoSync.merge_text(tft, destination, snapshot) == expected)
	_expect("video merge is idempotent", GameVideoSync.merge_text(tft, expected, snapshot) == expected)
	var duplicate := destination + "\nframeratelimit=90\n"
	_expect("video duplicate key is not patched", GameVideoSync.merge_text(tft, duplicate, snapshot) == duplicate)
	var array_op := destination + "\n+FrameRateLimit=90\n"
	_expect("video Unreal array directive is not patched", GameVideoSync.merge_text(tft, array_op, snapshot) == array_op)
	_expect("video duplicate section is rejected", GameVideoSync.capture_text(tft, source + header).is_empty())
	snapshot.values["/script/tftsettings.tftusersettings:frameratelimit"] = "90\nSecret=injected"
	_expect("video snapshot injection rejected", GameVideoSync.merge_text(tft, destination, snapshot) == destination)
	var shooter := "[/Script/ShooterGame.ShooterGameUserSettings]\nFullscreenMode=2\nResolutionSizeX=99999"
	var host := GameVideoSync.VALORANT_HOST
	var host_snapshot := GameVideoSync.capture_text(host, shooter)
	_expect("Valorant rejects out-of-range resolution", host_snapshot.get("values", {}).size() == 1)
	var host_ini := shooter.replace("FullscreenMode=2", "FullscreenMode=1")
	_expect("Valorant host video settings merge", GameVideoSync.merge_text(host, host_ini, host_snapshot) == shooter)
	_expect("Valorant account-scoped target is unsupported", GameVideoSync.capture_text("valorant_scoped", shooter).is_empty())
	_expect("Valorant snapshot cannot be used for TFT", GameVideoSync.merge_text(tft, destination, host_snapshot) == destination)


func _report() -> void:
	for label in _failed:
		push_error("FAIL: " + label)
	print("tests: %d passed, %d failed" % [_passed, _failed.size()])
	quit(1 if not _failed.is_empty() else 0)
