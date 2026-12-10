class_name G2AJcs
extends RefCounted
## RFC 8785 (JCS) Canonical JSON & Domain-Separated SHA-256 Utility for Godot 4.x (G2A V0.0.1).

static func compute_sha256(domain_tag: String, value: Variant, depth: int = 0) -> String:
	var canonical := canonicalize(value, depth)
	if canonical == "":
		return ""
	var canon_utf8 := canonical.to_utf8_buffer()
	var ctx := HashingContext.new()
	ctx.start(HashingContext.HASH_SHA256)
	ctx.update(domain_tag.to_utf8_buffer())
	ctx.update(PackedByteArray([0]))
	ctx.update(canon_utf8)
	return "sha256:" + ctx.finish().hex_encode()

## depth accounts for containers already present in an enclosing wire payload.
static func canonicalize(val: Variant, depth: int = 0) -> String:
	# Assertions are disabled in release exports; invalid input must fail closed there too.
	if depth < 0:
		return ""
	return _canonicalize(val, depth)

static func _canonicalize(val: Variant, depth: int) -> String:
	if depth > G2AStrictJson.MAX_DEPTH:
		return ""
	match typeof(val):
		TYPE_NIL:
			return "null"
		TYPE_BOOL:
			return "true" if val else "false"
		TYPE_INT:
			if val < -9007199254740991 or val > 9007199254740991:
				return ""
			return str(val)
		TYPE_FLOAT:
			var f: float = val
			if is_nan(f) or is_inf(f):
				return ""
			if f == 0.0:
				return "0"
			if f == floor(f) and abs(f) <= 9007199254740991.0:
				return str(int(f))
			return G2AJcsNumber.format_float(f)
		TYPE_STRING, TYPE_STRING_NAME:
			var text: String = val
			return _escape_string(text)
		TYPE_ARRAY:
			var parts: PackedStringArray = []
			for item in val:
				var canonical := _canonicalize(item, depth + 1)
				if canonical.is_empty():
					return ""
				parts.append(canonical)
			return "[" + ",".join(parts) + "]"
		TYPE_DICTIONARY:
			var keys: Array = val.keys()
			for k in keys:
				if typeof(k) != TYPE_STRING or depth == G2AStrictJson.MAX_DEPTH:
					return ""
			keys.sort_custom(_less_utf16)
			var kv_parts: PackedStringArray = []
			for k in keys:
				var key := _escape_string(k)
				var canonical := _canonicalize(val[k], depth + 1)
				if key.is_empty() or canonical.is_empty():
					return ""
				kv_parts.append(key + ":" + canonical)
			return "{" + ",".join(kv_parts) + "}"
		_:
			return ""

static func _less_utf16(a: String, b: String) -> bool:
	var a_length := a.length()
	var b_length := b.length()
	for i in range(mini(a_length, b_length)):
		var left := a.unicode_at(i)
		var right := b.unicode_at(i)
		if left != right:
			# Surrogate pairs sort before BMP U+E000..U+FFFF. Within the
			# supplementary range, code-point order is surrogate-pair order.
			if left >= 0x10000 and right >= 0xE000 and right <= 0xFFFF:
				return true
			if right >= 0x10000 and left >= 0xE000 and left <= 0xFFFF:
				return false
			return left < right
	return a_length < b_length

static func _escape_string(s: String) -> String:
	var parts: PackedStringArray
	var start := 0
	for i in range(s.length()):
		var code := s.unicode_at(i)
		if code >= 0xD800 and code <= 0xDFFF:
			return ""
		if code > 0x1F and code != 0x22 and code != 0x5C:
			continue
		if start == 0:
			parts.append("\"")
		if i > start:
			parts.append(s.substr(start, i - start))
		match code:
			0x22: parts.append("\\\"")
			0x5C: parts.append("\\\\")
			0x08: parts.append("\\b")
			0x0C: parts.append("\\f")
			0x0A: parts.append("\\n")
			0x0D: parts.append("\\r")
			0x09: parts.append("\\t")
			_: parts.append("\\u%04x" % code)
		start = i + 1
	if start == 0:
		return "\"" + s + "\""
	parts.append(s.substr(start))
	parts.append("\"")
	return "".join(parts)
