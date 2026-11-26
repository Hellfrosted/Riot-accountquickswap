extends RefCounted

## Call after the games have stopped and serialize with game launches and other
## sync operations. The caller owns the master toggle and snapshot persistence.
## Keep each capture under its named target; never save the live INI as a snapshot.
const TFT := "tft"
const VALORANT_HOST := "valorant_host"
const INI := "WindowsClient/GameUserSettings.ini"
const MAX_INI_BYTES := 4 * 1024 * 1024
const VIDEO_SECTIONS := {
	TFT: "/script/tftsettings.tftusersettings",
	VALORANT_HOST: "/script/shootergame.shootergameusersettings",
}
const DISPLAY_KEYS := {
	"busevsync": "bool", "busedynamicresolution": "bool",
	"resolutionsizex": "size", "resolutionsizey": "size",
	"lastuserconfirmedresolutionsizex": "size", "lastuserconfirmedresolutionsizey": "size",
	"fullscreenmode": "mode", "lastconfirmedfullscreenmode": "mode",
	"preferredfullscreenmode": "mode", "frameratelimit": "fps",
}
const QUALITY_KEYS := {
	"sg.resolutionquality": "scale", "sg.viewdistancequality": "quality",
	"sg.antialiasingquality": "quality", "sg.shadowquality": "quality",
	"sg.globalilluminationquality": "quality", "sg.reflectionquality": "quality",
	"sg.postprocessquality": "quality", "sg.texturequality": "quality",
	"sg.effectsquality": "quality", "sg.foliagequality": "quality",
	"sg.shadingquality": "quality", "sg.landscapequality": "quality",
}


## Empty means unavailable, busy, or no eligible values; keep the previous snapshot.
static func capture(target: String) -> Dictionary:
	var path := _target_path(target)
	if path.is_empty() or not _game_stopped(target):
		return {}
	return capture_text(target, _read_ini(path))


## Returns OK for a no-op; never creates a missing game config. The target is
## re-resolved before publication. ERR_BUSY also covers process-query failure.
static func deploy(target: String, snapshot: Dictionary) -> Error:
	if not _game_stopped(target):
		return ERR_BUSY
	var path := _target_path(target)
	if path.is_empty():
		return ERR_UNAVAILABLE
	var original := _read_ini(path)
	if original.is_empty():
		return ERR_FILE_CANT_READ
	var updated := merge_text(target, original, snapshot)
	if updated == original:
		return OK
	var temp := path + ".riotswitcher-" + Crypto.new().generate_random_bytes(16).hex_encode() + ".tmp"
	var file := FileAccess.open(temp, FileAccess.WRITE)
	if file == null:
		return FileAccess.get_open_error()
	file.store_buffer(updated.to_utf8_buffer())
	file.flush()
	var result := file.get_error()
	file.close()
	if result == OK:
		if not _game_stopped(target) or _target_path(target) != path or _read_ini(path) != original:
			result = ERR_BUSY
		else:
			result = DirAccess.rename_absolute(temp, path)
	if result != OK:
		DirAccess.remove_absolute(temp)
	return result


## Pure: snapshot contains only validated scalar strings, bound to a named target.
static func capture_text(target: String, ini: String) -> Dictionary:
	var values := {}
	var entries := _entries(target, ini.split("\n"))
	for id in entries:
		var entry: Dictionary = entries[id]
		if not entry.is_empty() and _valid_value(entry.kind, entry.value):
			values[id] = entry.value
	return {} if values.is_empty() else {"target": target, "values": values}


## Pure: only replaces existing, unambiguous scalar assignments.
static func merge_text(target: String, ini: String, snapshot: Dictionary) -> String:
	var values: Variant = snapshot.get("values")
	if snapshot.get("target") != target or not values is Dictionary:
		return ini
	var lines := ini.split("\n")
	var entries := _entries(target, lines)
	for id in entries:
		var entry: Dictionary = entries[id]
		var value: Variant = values.get(id)
		if entry.is_empty() or not value is String or not _valid_value(entry.kind, value):
			continue
		if _valid_value(entry.kind, entry.value) and value != entry.value:
			lines[entry.index] = entry.prefix + value + entry.suffix
	return "\n".join(lines)


static func _entries(target: String, lines: PackedStringArray) -> Dictionary:
	var entries := {}
	if not VIDEO_SECTIONS.has(target):
		return entries
	var section := ""
	var seen_sections := {}
	for i in lines.size():
		var line := lines[i]
		var start := 1 if i == 0 and line.begins_with("\ufeff") else 0
		var trimmed := line.substr(start).strip_edges()
		if trimmed.begins_with("["):
			section = trimmed.substr(1, trimmed.length() - 2).to_lower() if trimmed.ends_with("]") else ""
			if section == VIDEO_SECTIONS[target] or section == "scalabilitygroups":
				if seen_sections.has(section):
					return {}
				seen_sections[section] = true
			continue
		var keys: Dictionary
		if section == VIDEO_SECTIONS[target]:
			keys = DISPLAY_KEYS
		elif section == "scalabilitygroups":
			keys = QUALITY_KEYS
		else:
			continue
		var equals := line.find("=", start)
		if equals < 0:
			continue
		var key := line.substr(start, equals - start).strip_edges().to_lower()
		var operator := not key.is_empty() and key[0] in ["+", "-", ".", "!"]
		if operator:
			key = key.substr(1).strip_edges()
		if not keys.has(key):
			continue
		var id := section + ":" + key
		if operator or entries.has(id):
			entries[id] = {}
			continue
		var tail := line.substr(equals + 1)
		var left := tail.strip_edges(true, false)
		var value := left.strip_edges(false, true)
		entries[id] = {
			"index": i, "kind": keys[key], "value": value,
			"prefix": line.left(line.length() - left.length()),
			"suffix": left.substr(value.length()),
		}
	return entries


static func _valid_value(kind: String, value: String) -> bool:
	if kind == "bool":
		return value.to_lower() in ["true", "false"]
	if value.is_empty() or value.length() > 16:
		return false
	var dots := 0
	for c in value:
		if c == "." and kind in ["scale", "fps"]:
			dots += 1
		elif c < "0" or c > "9":
			return false
	if dots > 1 or not value.is_valid_float():
		return false
	var number := value.to_float()
	match kind:
		"size": return number >= 1 and number <= 32768
		"mode": return number <= 2
		"fps": return number <= 10000
		"scale": return number <= 100
		"quality": return number <= 4
	return false


static func _target_path(target: String) -> String:
	var local := OS.get_environment("LOCALAPPDATA")
	if OS.get_name() != "Windows" or not local.is_absolute_path():
		return ""
	match target:
		TFT:
			return _existing_ini(local, "TFT/Saved/Config/" + INI)
		VALORANT_HOST:
			return _existing_ini(local, "VALORANT/Saved/Config/" + INI)
	return ""


static func _existing_ini(base: String, relative: String) -> String:
	var path := base
	for component in relative.split("/"):
		var parent := DirAccess.open(path)
		if parent == null or parent.is_link(component):
			return ""
		path = path.path_join(component)
	return path if FileAccess.file_exists(path) else ""


static func _game_stopped(target: String) -> bool:
	if OS.get_name() != "Windows" or not VIDEO_SECTIONS.has(target):
		return false
	var output: Array = []
	if OS.execute("tasklist.exe", ["/FO", "CSV", "/NH"], output, true) != 0 or output.is_empty():
		return false
	var rows := str(output[0]).strip_edges().split("\n", false)
	for row in rows:
		var end := row.find('\",\"')
		if not row.begins_with('"') or end <= 1:
			return false
		var image := row.substr(1, end - 1).to_lower()
		if target == TFT and image in ["tftclient.exe", "tftclient-win64-shipping.exe"]:
			return false
		if target == VALORANT_HOST and image in ["valorant.exe", "valorant-win64-shipping.exe"]:
			return false
	return not rows.is_empty()


static func _read_ini(path: String) -> String:
	var file := FileAccess.open(path, FileAccess.READ)
	if file == null:
		return ""
	var length := file.get_length()
	if length == 0 or length > MAX_INI_BYTES:
		return ""
	var bytes := file.get_buffer(length)
	if bytes.size() != length or bytes.has(0):
		return ""
	var decoded := bytes.get_string_from_utf8()
	# Some decoders strip a UTF-8 BOM; restore it before the round-trip check.
	if bytes.size() >= 3 and bytes[0] == 239 and bytes[1] == 187 and bytes[2] == 191:
		if not decoded.begins_with("\ufeff"):
			decoded = "\ufeff" + decoded
	return decoded if decoded.to_utf8_buffer() == bytes else ""
