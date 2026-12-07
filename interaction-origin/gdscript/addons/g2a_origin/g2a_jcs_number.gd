class_name G2AJcsNumber
extends RefCounted
## Shortest binary64 round-trip decimal, using exact decimal digits for rounding.
## Integer limbs avoid applying an approximate epsilon to a binary64 value.

const BASE := 1000000000
const MAX_FINITE_BITS := 0x7FEFFFFFFFFFFFFF

## Correct Godot's approximate decimal conversion against exact binary64 intervals.
## A null result means overflow or conversion failure, never a silently altered number.
static func parse_decimal(token: String) -> Variant:
	if token.find(".") < 0 and token.to_lower().find("e") < 0 and token.length() <= 16:
		var integer := token.to_int()
		if integer >= -9007199254740991 and integer <= 9007199254740991:
			return float(integer)
	var negative := token.begins_with("-")
	var unsigned := token.substr(1) if negative else token
	var pieces := unsigned.to_lower().split("e")
	var coefficient: String = pieces[0]
	var decimal_power := 0
	if pieces.size() > 1:
		var exponent_text: String = pieces[1]
		var exponent_negative := exponent_text.begins_with("-")
		var exponent_digits := exponent_text.trim_prefix("-").trim_prefix("+")
		var exponent_leading := 0
		while exponent_leading < exponent_digits.length() and exponent_digits[exponent_leading] == "0":
			exponent_leading += 1
		exponent_digits = exponent_digits.substr(exponent_leading)
		if exponent_digits.length() > 6:
			if coefficient.replace(".", "").replace("0", "") == "":
				return 0.0
			if exponent_negative:
				return -0.0 if negative else 0.0
			return null
		decimal_power = exponent_text.to_int()
	var point := coefficient.find(".")
	if point >= 0:
		decimal_power -= coefficient.length() - point - 1
	var digits := coefficient.replace(".", "")
	var leading := 0
	while leading < digits.length() and digits[leading] == "0":
		leading += 1
	digits = digits.substr(leading)
	if digits.is_empty():
		return -0.0 if negative else 0.0
	if digits.length() + decimal_power > 310:
		return null
	if digits.length() + decimal_power < -325:
		return -0.0 if negative else 0.0
	var approximate: float = abs(token.to_float())
	var bytes := PackedByteArray()
	bytes.resize(8)
	bytes.encode_double(0, approximate)
	var bits: int = mini(bytes.decode_u64(0), MAX_FINITE_BITS)
	for _attempt in range(8):
		var exponent: int = (bits >> 52) & 0x7FF
		var mantissa: int = bits & 0x000FFFFFFFFFFFFF
		var binary_power := -1074
		if exponent != 0:
			mantissa |= 1 << 52
			binary_power = exponent - 1075
		var inclusive := (mantissa & 1) == 0
		var boundary_power := binary_power - 2
		var upper := _exact_digits(mantissa * 4 + 2, boundary_power)
		var upper_comparison := _compare_decimal(digits, decimal_power, upper, mini(boundary_power, 0))
		if upper_comparison > 0 or (upper_comparison == 0 and not inclusive):
			bits += 1
			if bits > MAX_FINITE_BITS:
				return null
			continue
		if bits != 0:
			var lower_mantissa := mantissa * 4 - (1 if mantissa == (1 << 52) and exponent > 1 else 2)
			var lower := _exact_digits(lower_mantissa, boundary_power)
			var lower_comparison := _compare_decimal(digits, decimal_power, lower, mini(boundary_power, 0))
			if lower_comparison < 0 or (lower_comparison == 0 and not inclusive):
				bits -= 1
				continue
		bytes.encode_u64(0, bits)
		var result := bytes.decode_double(0)
		return -result if negative else result
	return _parse_decimal_exact(digits, decimal_power, negative)

static func _parse_decimal_exact(digits: String, power: int, negative: bool) -> Variant:
	var low := 0
	var high := MAX_FINITE_BITS
	while low < high:
		@warning_ignore("integer_division")
		var middle: int = low + (high - low + 1) / 2
		var exponent: int = (middle >> 52) & 0x7FF
		var mantissa: int = middle & 0x000FFFFFFFFFFFFF
		var binary_power := -1074
		if exponent != 0:
			mantissa |= 1 << 52
			binary_power = exponent - 1075
		var exact := _exact_digits(mantissa, binary_power)
		if _compare_decimal(digits, power, exact, mini(binary_power, 0)) >= 0:
			low = middle
		else:
			high = middle - 1
	var exponent: int = (low >> 52) & 0x7FF
	var mantissa: int = low & 0x000FFFFFFFFFFFFF
	var binary_power := -1074
	if exponent != 0:
		mantissa |= 1 << 52
		binary_power = exponent - 1075
	var upper := _exact_digits(mantissa * 4 + 2, binary_power - 2)
	var comparison := _compare_decimal(digits, power, upper, mini(binary_power - 2, 0))
	if comparison > 0 or (comparison == 0 and (mantissa & 1) == 1):
		low += 1
	if low > MAX_FINITE_BITS:
		return null
	var bytes := PackedByteArray()
	bytes.resize(8)
	bytes.encode_u64(0, low)
	var result := bytes.decode_double(0)
	return -result if negative else result

static func format_float(value: float) -> String:
	if is_nan(value) or is_inf(value):
		return ""
	if value == 0.0:
		return "0"
	var positive: float = abs(value)
	var bytes := PackedByteArray()
	bytes.resize(8)
	bytes.encode_double(0, positive)
	var bits: int = bytes.decode_u64(0)
	var exponent: int = (bits >> 52) & 0x7FF
	var mantissa: int = bits & 0x000FFFFFFFFFFFFF
	var binary_power := -1074
	if exponent != 0:
		mantissa |= 1 << 52
		binary_power = exponent - 1075
	var inclusive := (mantissa & 1) == 0
	var boundary_power := binary_power - 2
	var lower_mantissa := mantissa * 4 - (1 if mantissa == (1 << 52) and exponent > 1 else 2)
	var lower_digits := _exact_digits(lower_mantissa, boundary_power)
	var upper_digits := _exact_digits(mantissa * 4 + 2, boundary_power)
	var boundary_decimal_power := mini(boundary_power, 0)
	while binary_power < 0 and (mantissa & 1) == 0:
		mantissa >>= 1
		binary_power += 1
	var exact := _exact_digits(mantissa, binary_power)
	var decimal_position := exact.length() + mini(binary_power, 0)
	for precision in range(1, mini(17, exact.length()) + 1):
		var lower := exact.substr(0, precision).to_int()
		var round_up := false
		if precision < exact.length():
			var tail := exact.substr(precision)
			var next_digit := tail.unicode_at(0) - 48
			round_up = next_digit > 5 or (next_digit == 5 and (tail.substr(1).replace("0", "") != "" or (lower & 1) == 1))
		var candidates := [lower + 1, lower] if round_up else [lower, lower + 1]
		var decimal_power := decimal_position - precision
		for candidate in candidates:
			var lower_comparison := _compare_decimal(str(candidate), decimal_power, lower_digits, boundary_decimal_power)
			var upper_comparison := _compare_decimal(str(candidate), decimal_power, upper_digits, boundary_decimal_power)
			if (lower_comparison > 0 or (inclusive and lower_comparison == 0)) and (upper_comparison < 0 or (inclusive and upper_comparison == 0)):
				var formatted := _render(candidate, decimal_power)
				return "-" + formatted if value < 0 else formatted
	# Every finite binary64 has a round-trip decimal with at most 17 significant digits.
	return ""

static func _compare_decimal(a: String, a_power: int, b: String, b_power: int) -> int:
	var a_position := a.length() + a_power
	var b_position := b.length() + b_power
	if a_position != b_position:
		return -1 if a_position < b_position else 1
	var length := maxi(a.length(), b.length())
	var padded_a := a + "0".repeat(length - a.length())
	var padded_b := b + "0".repeat(length - b.length())
	if padded_a == padded_b:
		return 0
	return -1 if padded_a < padded_b else 1

static func _exact_digits(mantissa: int, binary_power: int) -> String:
	var limbs: Array[int] = []
	while mantissa > 0:
		limbs.append(mantissa % BASE)
		@warning_ignore("integer_division")
		mantissa = mantissa / BASE
	var remaining := absi(binary_power)
	var step := 29 if binary_power >= 0 else 12
	var factor := 536870912 if binary_power >= 0 else 244140625
	while remaining >= step:
		_multiply(limbs, factor)
		remaining -= step
	var last_factor := 1
	for _index in range(remaining):
		last_factor *= 2 if binary_power >= 0 else 5
	_multiply(limbs, last_factor)
	var digits := str(limbs[-1])
	for index in range(limbs.size() - 2, -1, -1):
		digits += "%09d" % limbs[index]
	return digits

static func _multiply(limbs: Array[int], factor: int) -> void:
	var carry := 0
	for index in range(limbs.size()):
		var product: int = limbs[index] * factor + carry
		limbs[index] = product % BASE
		@warning_ignore("integer_division")
		carry = product / BASE
	while carry > 0:
		limbs.append(carry % BASE)
		@warning_ignore("integer_division")
		carry = carry / BASE

static func _render(integer: int, power: int) -> String:
	var digits := str(integer)
	while digits.ends_with("0"):
		digits = digits.substr(0, digits.length() - 1)
		power += 1
	var exponent := digits.length() - 1 + power
	if exponent >= -6 and exponent < 21:
		if power >= 0:
			return digits + "0".repeat(power)
		var point := digits.length() + power
		if point > 0:
			return digits.substr(0, point) + "." + digits.substr(point)
		return "0." + "0".repeat(-point) + digits
	var fraction := "." + digits.substr(1) if digits.length() > 1 else ""
	return digits[0] + fraction + "e" + ("+" if exponent >= 0 else "") + str(exponent)
