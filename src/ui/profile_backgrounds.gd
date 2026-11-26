extends RefCounted

const COUNT := 40

static func path_for(index: int) -> String:
	var extension := "svg" if index >= 21 and index <= 24 else "webp"
	return "res://assets/backgrounds/profiles_bg/%d.%s" % [index, extension]
