use super::*;

#[derive(Clone, Debug, Default)]
pub struct SchemaBuilder {
    properties: JsonObject,
    required: Vec<String>,
    allow_additional: bool,
}

impl SchemaBuilder {
    pub fn object() -> Self {
        Self::default()
    }

    fn add_prop(mut self, name: &str, spec: JsonObject, required: bool) -> Self {
        self.properties
            .insert(name.to_owned(), JsonValue::Object(spec));
        if required && !self.required.iter().any(|k| k == name) {
            self.required.push(name.to_owned());
        }
        self
    }

    pub fn string(
        self,
        name: &str,
        required: bool,
        min_len: Option<i64>,
        max_len: Option<i64>,
    ) -> Self {
        let mut s = JsonObject::new();
        s.insert("type".to_owned(), JsonValue::from("string"));
        if let Some(mn) = min_len {
            s.insert("minLength".to_owned(), JsonValue::from(mn));
        }
        if let Some(mx) = max_len {
            s.insert("maxLength".to_owned(), JsonValue::from(mx));
        }
        self.add_prop(name, s, required)
    }

    pub fn string_enum(self, name: &str, values: &[&str], required: bool) -> Self {
        let mut s = JsonObject::new();
        s.insert("type".to_owned(), JsonValue::from("string"));
        s.insert(
            "enum".to_owned(),
            JsonValue::Array(values.iter().map(|v| JsonValue::from(*v)).collect()),
        );
        self.add_prop(name, s, required)
    }

    pub fn integer(
        self,
        name: &str,
        required: bool,
        minimum: Option<i64>,
        maximum: Option<i64>,
    ) -> Self {
        let mut s = JsonObject::new();
        s.insert("type".to_owned(), JsonValue::from("integer"));
        if let Some(mn) = minimum {
            s.insert("minimum".to_owned(), JsonValue::from(mn));
        }
        if let Some(mx) = maximum {
            s.insert("maximum".to_owned(), JsonValue::from(mx));
        }
        self.add_prop(name, s, required)
    }

    pub fn number(
        self,
        name: &str,
        required: bool,
        minimum: Option<f64>,
        maximum: Option<f64>,
    ) -> Self {
        let mut s = JsonObject::new();
        s.insert("type".to_owned(), JsonValue::from("number"));
        if let Some(mn) = minimum {
            s.insert("minimum".to_owned(), JsonValue::from(mn));
        }
        if let Some(mx) = maximum {
            s.insert("maximum".to_owned(), JsonValue::from(mx));
        }
        self.add_prop(name, s, required)
    }

    pub fn boolean(self, name: &str, required: bool) -> Self {
        let mut s = JsonObject::new();
        s.insert("type".to_owned(), JsonValue::from("boolean"));
        self.add_prop(name, s, required)
    }

    pub fn string_array(
        self,
        name: &str,
        required: bool,
        min_items: Option<i64>,
        max_items: Option<i64>,
    ) -> Self {
        let mut item = JsonObject::new();
        item.insert("type".to_owned(), JsonValue::from("string"));
        let mut s = JsonObject::new();
        s.insert("type".to_owned(), JsonValue::from("array"));
        s.insert("items".to_owned(), JsonValue::Object(item));
        if let Some(mn) = min_items {
            s.insert("minItems".to_owned(), JsonValue::from(mn));
        }
        if let Some(mx) = max_items {
            s.insert("maxItems".to_owned(), JsonValue::from(mx));
        }
        self.add_prop(name, s, required)
    }

    pub fn object_field(self, name: &str, child_schema: JsonObject, required: bool) -> Self {
        self.add_prop(name, child_schema, required)
    }

    pub fn allow_additional(mut self, allow: bool) -> Self {
        self.allow_additional = allow;
        self
    }

    pub fn build(self) -> JsonObject {
        let mut out = JsonObject::new();
        out.insert("type".to_owned(), JsonValue::from("object"));
        out.insert(
            "required".to_owned(),
            JsonValue::Array(self.required.into_iter().map(JsonValue::from).collect()),
        );
        out.insert(
            "additionalProperties".to_owned(),
            JsonValue::from(self.allow_additional),
        );
        out.insert("properties".to_owned(), JsonValue::Object(self.properties));
        out
    }
}

pub fn validate_args_against_schema(args: &JsonObject, schema: &JsonObject) -> Result<(), String> {
    validate_object_schema(args, schema, "", 0)
}

fn validate_object_schema(
    args: &JsonObject,
    schema: &JsonObject,
    prefix: &str,
    depth: usize,
) -> Result<(), String> {
    if depth > 16 {
        return Err("schema_depth_exceeded".to_owned());
    }
    if schema.is_empty() {
        return Ok(());
    }
    if let Some(req_arr) = schema.get("required").and_then(JsonValue::as_array) {
        for item in req_arr {
            if let Some(req_key) = item.as_str() {
                if !args.contains_key(req_key) {
                    let qual = if prefix.is_empty() {
                        req_key.to_owned()
                    } else {
                        format!("{prefix}.{req_key}")
                    };
                    return Err(format!("missing_required_arg:{qual}"));
                }
            }
        }
    }
    if let Some(props) = schema.get("properties").and_then(JsonValue::as_object) {
        let disallow_extra = schema
            .get("additionalProperties")
            .and_then(JsonValue::as_bool)
            == Some(false);
        if disallow_extra {
            for k in args.keys() {
                if !props.contains_key(k) {
                    let qual = if prefix.is_empty() {
                        k.clone()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    return Err(format!("unexpected_arg:{qual}"));
                }
            }
        }
        for (k, v) in args {
            if let Some(spec) = props.get(k).and_then(JsonValue::as_object) {
                let qual = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                validate_field_schema(&qual, v, spec, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn validate_field_schema(
    name: &str,
    val: &JsonValue,
    spec: &JsonObject,
    depth: usize,
) -> Result<(), String> {
    if depth > 16 {
        return Err("schema_depth_exceeded".to_owned());
    }
    let Some(ptype) = spec.get("type").and_then(JsonValue::as_str) else {
        return Ok(());
    };
    match ptype {
        "string" => {
            let Some(s) = val.as_str() else {
                return Err(format!("invalid_type:{name}:expected_string"));
            };
            let char_len = s.chars().count() as i64;
            if let Some(min_l) = spec.get("minLength").and_then(JsonValue::as_i64) {
                if char_len < min_l {
                    return Err(format!("min_length:{name}"));
                }
            }
            if let Some(max_l) = spec.get("maxLength").and_then(JsonValue::as_i64) {
                if char_len > max_l {
                    return Err(format!("max_length:{name}"));
                }
            }
            if let Some(enums) = spec.get("enum").and_then(JsonValue::as_array) {
                if !enums.iter().any(|e| e == val) {
                    return Err(format!("invalid_enum:{name}"));
                }
            }
        }
        "boolean" => {
            if val.as_bool().is_none() {
                return Err(format!("invalid_type:{name}:expected_boolean"));
            }
        }
        "integer" => {
            let Some(iv) = val.as_i64() else {
                return Err(format!("invalid_type:{name}:expected_integer"));
            };
            check_numeric_bounds(name, iv as f64, spec)?;
        }
        "number" => {
            let Some(fv) = val.as_f64() else {
                return Err(format!("invalid_type:{name}:expected_number"));
            };
            if !fv.is_finite() {
                return Err(format!("invalid_number:{name}"));
            }
            check_numeric_bounds(name, fv, spec)?;
        }
        "array" => {
            let Some(arr) = val.as_array() else {
                return Err(format!("invalid_type:{name}:expected_array"));
            };
            let len = arr.len() as i64;
            if let Some(min_i) = spec.get("minItems").and_then(JsonValue::as_i64) {
                if len < min_i {
                    return Err(format!("min_items:{name}"));
                }
            }
            if let Some(max_i) = spec.get("maxItems").and_then(JsonValue::as_i64) {
                if len > max_i {
                    return Err(format!("max_items:{name}"));
                }
            }
            if let Some(item_spec) = spec.get("items").and_then(JsonValue::as_object) {
                for (idx, elem) in arr.iter().enumerate() {
                    validate_field_schema(&format!("{name}[{idx}]"), elem, item_spec, depth + 1)?;
                }
            }
        }
        "object" => {
            let Some(sub_obj) = val.as_object() else {
                return Err(format!("invalid_type:{name}:expected_object"));
            };
            validate_object_schema(sub_obj, spec, name, depth + 1)?;
        }
        _ => {}
    }
    Ok(())
}

fn check_numeric_bounds(name: &str, v: f64, spec: &JsonObject) -> Result<(), String> {
    if let Some(min_v) = spec.get("minimum").and_then(JsonValue::as_f64) {
        if v < min_v {
            return Err(format!("below_minimum:{name}"));
        }
    }
    if let Some(max_v) = spec.get("maximum").and_then(JsonValue::as_f64) {
        if v > max_v {
            return Err(format!("above_maximum:{name}"));
        }
    }
    if let Some(ex_min) = spec.get("exclusiveMinimum").and_then(JsonValue::as_f64) {
        if v <= ex_min {
            return Err(format!("below_exclusive_minimum:{name}"));
        }
    }
    if let Some(ex_max) = spec.get("exclusiveMaximum").and_then(JsonValue::as_f64) {
        if v >= ex_max {
            return Err(format!("above_exclusive_maximum:{name}"));
        }
    }
    Ok(())
}
