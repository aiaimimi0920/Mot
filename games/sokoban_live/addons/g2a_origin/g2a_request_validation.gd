class_name G2ARequestValidation
extends RefCounted
## Ingress validation is separate from execution: rejected input must not run effects.

static func envelope_error(env: Variant) -> String:
	if typeof(env) != TYPE_DICTIONARY:
		return "Expected request object"
	if env.get("g2a_version") != "0.0.1":
		return "Unsupported g2a_version"
	if not _nonempty_string(env.get("request_id")):
		return "Missing request_id"
	if not _integer(env.get("timestamp_ms")) or env["timestamp_ms"] < 0:
		return "Invalid timestamp_ms"
	if env.get("operation") != "origin.execute" or typeof(env.get("payload")) != TYPE_DICTIONARY:
		return "Expected origin.execute payload"
	if env.has("extensions") and typeof(env["extensions"]) != TYPE_DICTIONARY:
		return "Invalid extensions"
	return ""

static func execute_error(req: Variant, slot_id: String, capabilities: Dictionary) -> String:
	if typeof(req) != TYPE_DICTIONARY or not G2AStrictJson.is_json_value(req):
		return "Expected strict JSON execute payload"
	if req.get("slot_id") != slot_id:
		return "Invalid slot_id"
	if not _nonempty_string(req.get("execution_id")):
		return "Missing execution_id"
	if not _integer(req.get("epoch")) or req["epoch"] < 1:
		return "Invalid epoch"
	if req.get("kind") not in ["invoke", "cancel", "deliver_chat"]:
		return "Invalid kind"
	if typeof(req.get("args")) != TYPE_DICTIONARY:
		return "Expected args object"
	if req["kind"] == "deliver_chat":
		var args: Dictionary = req["args"]
		if not _nonempty_string(args.get("audience")) or typeof(args.get("text")) != TYPE_STRING or typeof(args.get("ai_provenance")) != TYPE_BOOL or not args["ai_provenance"]:
			return "Invalid chat provenance or payload"
	elif req["kind"] == "invoke":
		if not _nonempty_string(req.get("method_id")) or not _nonempty_string(req.get("actor")):
			return "Missing method_id or actor"
		if capabilities.has(req["method_id"]):
			var schema: Variant = capabilities[req["method_id"]]["def"].get("params_schema", {})
			return schema_error(req["args"], schema)
	return ""

static func _nonempty_string(value: Variant) -> bool:
	return typeof(value) == TYPE_STRING and not value.strip_edges().is_empty()

static func _integer(value: Variant) -> bool:
	return (typeof(value) == TYPE_INT and value >= -9007199254740991 and value <= 9007199254740991) or (typeof(value) == TYPE_FLOAT and not is_nan(value) and not is_inf(value) and value == floor(value) and abs(value) <= 9007199254740991.0)

static func schema_error(value: Variant, schema: Variant, depth: int = 0) -> String:
	if depth > 32:
		return "Schema nesting exceeds limit"
	if typeof(schema) == TYPE_BOOL:
		return "" if schema else "Argument rejected by schema"
	if typeof(schema) != TYPE_DICTIONARY:
		return "Invalid schema object"
	for keyword in schema:
		if keyword not in ["type", "enum", "const", "minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum", "minLength", "maxLength", "pattern", "properties", "required", "additionalProperties", "items", "minItems", "maxItems", "uniqueItems", "title", "description", "default", "examples", "$schema"]:
			return "Unsupported schema keyword: " + str(keyword)
		if keyword in ["type", "pattern"] and typeof(schema[keyword]) != TYPE_STRING:
			return "Unsupported schema keyword value: " + keyword
		if keyword in ["required", "enum"] and typeof(schema[keyword]) != TYPE_ARRAY:
			return "Invalid schema keyword value: " + keyword
		if keyword == "properties" and typeof(schema[keyword]) != TYPE_DICTIONARY:
			return "Invalid schema properties"
		if keyword in ["items", "additionalProperties"] and typeof(schema[keyword]) not in [TYPE_BOOL, TYPE_DICTIONARY]:
			return "Unsupported schema keyword value: " + keyword
		if keyword in ["minimum", "maximum", "exclusiveMinimum", "exclusiveMaximum", "minLength", "maxLength", "minItems", "maxItems"] and typeof(schema[keyword]) not in [TYPE_FLOAT, TYPE_INT]:
			return "Invalid schema numeric bound"
	var expected: String = schema.get("type", "")
	var valid := true
	match expected:
		"object": valid = typeof(value) == TYPE_DICTIONARY
		"array": valid = typeof(value) == TYPE_ARRAY
		"string": valid = typeof(value) == TYPE_STRING
		"boolean": valid = typeof(value) == TYPE_BOOL
		"null": valid = value == null
		"integer": valid = _integer(value)
		"number": valid = typeof(value) in [TYPE_INT, TYPE_FLOAT]
		"": pass
		_: return "Unsupported schema type"
	if not valid:
		return "Argument type mismatch: " + expected
	if schema.has("enum") and not schema["enum"].has(value):
		return "Argument not in enum"
	if schema.has("const") and value != schema["const"]:
		return "Argument does not match const"
	if typeof(value) in [TYPE_FLOAT, TYPE_INT]:
		if (schema.has("minimum") and value < schema["minimum"]) or (schema.has("maximum") and value > schema["maximum"]):
			return "Argument outside numeric bounds"
		if (schema.has("exclusiveMinimum") and value <= schema["exclusiveMinimum"]) or (schema.has("exclusiveMaximum") and value >= schema["exclusiveMaximum"]):
			return "Argument outside exclusive numeric bounds"
	if typeof(value) == TYPE_STRING:
		if value.length() < schema.get("minLength", 0) or (schema.has("maxLength") and value.length() > schema["maxLength"]):
			return "Argument outside string bounds"
		if schema.has("pattern"):
			var pattern := RegEx.new()
			if pattern.compile(schema["pattern"]) != OK or pattern.search(value) == null:
				return "Argument does not match pattern"
	if typeof(value) == TYPE_DICTIONARY:
		for key in schema.get("required", []):
			if not value.has(key):
				return "Missing required argument: " + str(key)
		var properties: Dictionary = schema.get("properties", {})
		for key in value:
			if properties.has(key):
				var error := schema_error(value[key], properties[key], depth + 1)
				if error != "":
					return error
			elif schema.get("additionalProperties", true) == false:
				return "Unexpected argument: " + str(key)
			elif typeof(schema.get("additionalProperties")) == TYPE_DICTIONARY:
				var error := schema_error(value[key], schema["additionalProperties"], depth + 1)
				if error != "":
					return error
	if typeof(value) == TYPE_ARRAY:
		if value.size() < schema.get("minItems", 0) or (schema.has("maxItems") and value.size() > schema["maxItems"]):
			return "Argument outside array bounds"
		for i in range(value.size()):
			if schema.get("uniqueItems", false) and value.slice(0, i).has(value[i]):
				return "Duplicate array item"
			if schema.has("items"):
				var error := schema_error(value[i], schema["items"], depth + 1)
				if error != "":
					return error
	return ""
