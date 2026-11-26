extends RefCounted

const COUNT := 24

static func path_for(index: int) -> String:
	var extension := "webp" if index <= 20 else "svg"
	return "res://assets/backgrounds/profiles_bg/%d.%s" % [index, extension]
