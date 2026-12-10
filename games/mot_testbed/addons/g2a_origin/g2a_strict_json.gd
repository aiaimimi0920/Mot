class_name G2AStrictJson
extends RefCounted
## Wire parser: Godot's permissive JSON parser alone does not reject duplicate keys.

const MAX_DEPTH := 64
var _text: String
var _pos := 0
var _error := ""

static func parse(text: String) -> Dictionary:
	var parser := G2AStrictJson.new()
	parser._text = text
	var value: Variant = parser._value(0)
	parser._space()
	if parser._pos != text.length():
		parser._fail("Trailing JSON content")
	return {"ok": parser._error == "", "data": value, "error": parser._error}

static func is_json_value(value: Variant, depth: int = 0) -> bool:
	if depth > MAX_DEPTH:
		return false
	match typeof(value):
		TYPE_NIL, TYPE_BOOL:
			return true
		TYPE_INT:
			return value >= -9007199254740991 and value <= 9007199254740991
		TYPE_FLOAT:
			return not is_nan(value) and not is_inf(value)
		TYPE_STRING, TYPE_STRING_NAME:
			var text: String = value
			for i in range(text.length()):
				var code := text.unicode_at(i)
				if code >= 0xD800 and code <= 0xDFFF:
					return false
			return true
		TYPE_ARRAY:
			for item in value:
				if not is_json_value(item, depth + 1):
					return false
			return true
		TYPE_DICTIONARY:
			for key in value:
				if typeof(key) != TYPE_STRING or not is_json_value(key, depth + 1) or not is_json_value(value[key], depth + 1):
					return false
			return true
	return false

func _fail(message: String) -> void:
	if _error == "":
		_error = message

func _space() -> void:
	var length := _text.length()
	while _pos < length:
		var code := _text.unicode_at(_pos)
		if code != 0x20 and code != 0x09 and code != 0x0A and code != 0x0D:
			return
		_pos += 1

func _take_code(code: int) -> bool:
	if _pos < _text.length() and _text.unicode_at(_pos) == code:
		_pos += 1
		return true
	return false

func _take(expected: String) -> bool:
	if _text.substr(_pos, expected.length()) == expected:
		_pos += expected.length()
		return true
	return false

func _value(depth: int) -> Variant:
	_space()
	if depth > MAX_DEPTH or _pos >= _text.length():
		_fail("Missing value or excessive JSON nesting")
		return null
	var code := _text.unicode_at(_pos)
	match code:
		0x7B: # {
			return _object(depth + 1)
		0x5B: # [
			return _array(depth + 1)
		0x22: # "
			return _string()
		0x74: # t
			if _take("true"):
				return true
		0x66: # f
			if _take("false"):
				return false
		0x6E: # n
			if _take("null"):
				return null
		_:
			if code == 0x2D or (code >= 0x30 and code <= 0x39):
				var number: Variant = _number()
				if number != null:
					return number
	_fail("Invalid JSON value")
	return null

## Scan the RFC 8259 grammar before invoking the exact binary64 converter.
func _number() -> Variant:
	var start := _pos
	_take_code(0x2D) # -
	var digits_start := _pos
	var length := _text.length()
	if _take_code(0x30): # leading zero may not be followed by another digit
		if _pos < length:
			var next := _text.unicode_at(_pos)
			if next >= 0x30 and next <= 0x39:
				return null
	elif not _take_digits(length):
		return null
	var integer_end := _pos
	if _take_code(0x2E) and not _take_digits(length): # .
		return null
	if _take_code(0x65) or _take_code(0x45): # e/E
		if not _take_code(0x2B): # +
			_take_code(0x2D)
		if not _take_digits(length):
			return null
	if integer_end == _pos and _pos - digits_start <= 16:
		var integer := _text.substr(start, _pos - start).to_int()
		if integer >= -9007199254740991 and integer <= 9007199254740991:
			return float(integer)
	return G2AJcsNumber.parse_decimal(_text.substr(start, _pos - start))

func _take_digits(length: int) -> bool:
	var start := _pos
	while _pos < length:
		var code := _text.unicode_at(_pos)
		if code < 0x30 or code > 0x39:
			break
		_pos += 1
	return _pos != start

func _object(depth: int) -> Dictionary:
	_pos += 1
	var result := {}
	_space()
	if _take_code(0x7D):
		return result
	while _error == "":
		_space()
		if _pos >= _text.length() or _text.unicode_at(_pos) != 0x22:
			_fail("Object key must be a string")
			break
		var key := _string()
		if result.has(key):
			_fail("Duplicate object key")
			break
		_space()
		if not _take_code(0x3A):
			_fail("Missing object colon")
			break
		result[key] = _value(depth)
		_space()
		if _take_code(0x7D):
			break
		if not _take_code(0x2C):
			_fail("Missing object separator")
			break
	return result

func _array(depth: int) -> Array:
	_pos += 1
	var result: Array = []
	_space()
	if _take_code(0x5D):
		return result
	while _error == "":
		result.append(_value(depth))
		_space()
		if _take_code(0x5D):
			break
		if not _take_code(0x2C):
			_fail("Missing array separator")
			break
	return result

func _hex_unit() -> int:
	if _pos + 4 > _text.length():
		_fail("Incomplete Unicode escape")
		return -1
	var token := _text.substr(_pos, 4)
	_pos += 4
	for c in token:
		if c not in "0123456789abcdefABCDEF":
			_fail("Invalid Unicode escape")
			return -1
	return token.hex_to_int()

func _string() -> String:
	var start := _pos
	_pos += 1
	var has_escape := false
	var length := _text.length()
	while _pos < length and _error.is_empty():
		var code := _text.unicode_at(_pos)
		_pos += 1
		if code == 0x22:
			if not has_escape:
				return _text.substr(start + 1, _pos - start - 2)
			var decoded: Variant = JSON.parse_string(_text.substr(start, _pos - start))
			if typeof(decoded) == TYPE_STRING:
				return decoded
			_fail("Invalid JSON string")
			return ""
		if code < 0x20 or (code >= 0xD800 and code <= 0xDFFF):
			_fail("Invalid string character")
		elif code == 0x5C:
			has_escape = true
			if _pos >= length:
				break
			var escape := _text[_pos]
			_pos += 1
			if escape == "u":
				var unit := _hex_unit()
				if unit >= 0xD800 and unit <= 0xDBFF:
					if not _take("\\u"):
						_fail("Unpaired Unicode surrogate")
					else:
						var low := _hex_unit()
						if low < 0xDC00 or low > 0xDFFF:
							_fail("Unpaired Unicode surrogate")
				elif unit >= 0xDC00 and unit <= 0xDFFF:
					_fail("Unpaired Unicode surrogate")
			elif escape not in ["\"", "\\", "/", "b", "f", "n", "r", "t"]:
				_fail("Invalid string escape")
	_fail("Unterminated JSON string")
	return ""
