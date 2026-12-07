class_name G2AOriginSchemaBuilder
extends RefCounted

var _props: Dictionary = {}
var _required: Array[String] = []
var _allow_additional: bool = false

func _init(allow_additional: bool = false) -> void:
	_allow_additional = allow_additional

func _add_prop(field_name: String, spec: Dictionary, required: bool) -> G2AOriginSchemaBuilder:
	_props[field_name] = spec
	if required and not _required.has(field_name):
		_required.append(field_name)
	return self

func string_field(field_name: String, required: bool = true, min_length: int = -1, max_length: int = -1) -> G2AOriginSchemaBuilder:
	var spec := {"type": "string"}
	if min_length >= 0:
		spec["minLength"] = min_length
	if max_length >= 0:
		spec["maxLength"] = max_length
	return _add_prop(field_name, spec, required)

func string_enum(field_name: String, values: Array, required: bool = true) -> G2AOriginSchemaBuilder:
	return _add_prop(field_name, {"type": "string", "enum": values.duplicate()}, required)

func integer_field(field_name: String, required: bool = true, has_bounds: bool = false, min_val: int = 0, max_val: int = 0) -> G2AOriginSchemaBuilder:
	var spec := {"type": "integer"}
	if has_bounds:
		spec["minimum"] = min_val
		spec["maximum"] = max_val
	return _add_prop(field_name, spec, required)

func number_field(field_name: String, required: bool = true) -> G2AOriginSchemaBuilder:
	return _add_prop(field_name, {"type": "number"}, required)

func boolean_field(field_name: String, required: bool = false) -> G2AOriginSchemaBuilder:
	return _add_prop(field_name, {"type": "boolean"}, required)

func string_array(field_name: String, required: bool = false) -> G2AOriginSchemaBuilder:
	return _add_prop(field_name, {"type": "array", "items": {"type": "string"}}, required)

func object_field(field_name: String, child_schema: Dictionary, required: bool = false) -> G2AOriginSchemaBuilder:
	return _add_prop(field_name, child_schema.duplicate(true), required)

func allow_additional(allow: bool = true) -> G2AOriginSchemaBuilder:
	_allow_additional = allow
	return self

func build() -> Dictionary:
	return {
		"type": "object",
		"required": _required.duplicate(),
		"additionalProperties": _allow_additional,
		"properties": _props.duplicate(true),
	}
