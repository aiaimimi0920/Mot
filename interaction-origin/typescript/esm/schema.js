export function validateArgsAgainstSchema(args, schema, prefix = "", depth = 0) {
    if (depth > 16)
        return "schema_depth_exceeded";
    if (!schema || Object.keys(schema).length === 0)
        return null;
    if (Array.isArray(schema.required)) {
        for (const f of schema.required) {
            if (typeof f === "string" && !Object.hasOwn(args, f))
                return `missing_required_arg:${prefix ? `${prefix}.${f}` : f}`;
        }
    }
    const props = (schema.properties ?? {});
    if (props && typeof props === "object") {
        if (schema.additionalProperties === false) {
            for (const k of Object.keys(args))
                if (!Object.hasOwn(props, k))
                    return `unexpected_arg:${prefix ? `${prefix}.${k}` : k}`;
        }
        for (const [k, v] of Object.entries(args)) {
            if (Object.hasOwn(props, k)) {
                const err = validateFieldSchema(prefix ? `${prefix}.${k}` : k, v, props[k], depth + 1);
                if (err)
                    return err;
            }
        }
    }
    return null;
}
function validateFieldSchema(name, val, spec, depth) {
    if (depth > 16)
        return "schema_depth_exceeded";
    const ptype = spec.type;
    if (ptype === "string") {
        if (typeof val !== "string")
            return `invalid_type:${name}`;
        const len = [...val].length;
        if (typeof spec.minLength === "number" && len < spec.minLength)
            return `min_length:${name}`;
        if (typeof spec.maxLength === "number" && len > spec.maxLength)
            return `max_length:${name}`;
        if (Array.isArray(spec.enum) && !spec.enum.includes(val))
            return `invalid_enum:${name}`;
        return null;
    }
    if (ptype === "boolean")
        return typeof val === "boolean" ? null : `invalid_type:${name}`;
    if (ptype === "integer" || ptype === "number") {
        if (typeof val !== "number" || !Number.isFinite(val) || (ptype === "integer" && !Number.isInteger(val)))
            return `invalid_type:${name}`;
        return checkNumBounds(name, val, spec);
    }
    if (ptype === "array") {
        if (!Array.isArray(val))
            return `invalid_type:${name}`;
        if (typeof spec.minItems === "number" && val.length < spec.minItems)
            return `min_items:${name}`;
        if (typeof spec.maxItems === "number" && val.length > spec.maxItems)
            return `max_items:${name}`;
        if (spec.items && typeof spec.items === "object") {
            for (let i = 0; i < val.length; i++) {
                const err = validateFieldSchema(`${name}[${i}]`, val[i], spec.items, depth + 1);
                if (err)
                    return err;
            }
        }
        return null;
    }
    if (ptype === "object") {
        if (!val || typeof val !== "object" || Array.isArray(val))
            return `invalid_type:${name}`;
        return validateArgsAgainstSchema(val, spec, name, depth + 1);
    }
    return null;
}
function checkNumBounds(name, value, spec) {
    if (typeof spec.minimum === "number" && value < spec.minimum)
        return `below_minimum:${name}`;
    if (typeof spec.maximum === "number" && value > spec.maximum)
        return `above_maximum:${name}`;
    if (typeof spec.exclusiveMinimum === "number" && value <= spec.exclusiveMinimum)
        return `below_exclusive_minimum:${name}`;
    if (typeof spec.exclusiveMaximum === "number" && value >= spec.exclusiveMaximum)
        return `above_exclusive_maximum:${name}`;
    return null;
}
export class SchemaBuilder {
    additional;
    properties = {};
    required = [];
    constructor(additional = false) {
        this.additional = additional;
    }
    static object(allowAdditional = false) { return new SchemaBuilder(allowAdditional); }
    addProp(name, spec, isRequired) {
        this.properties[name] = spec;
        if (isRequired && !this.required.includes(name))
            this.required.push(name);
        return this;
    }
    string(name, required = true, options) {
        return this.addProp(name, { type: "string", ...options }, required);
    }
    stringEnum(name, values, required = true) {
        return this.addProp(name, { type: "string", enum: [...values] }, required);
    }
    integer(name, required = true, options) {
        return this.addProp(name, { type: "integer", ...options }, required);
    }
    number(name, required = true, options) {
        return this.addProp(name, { type: "number", ...options }, required);
    }
    boolean(name, required = false) { return this.addProp(name, { type: "boolean" }, required); }
    stringArray(name, required = false, options) {
        return this.addProp(name, { type: "array", items: { type: "string" }, ...options }, required);
    }
    objectField(name, childSchema, required = false) {
        return this.addProp(name, { ...childSchema }, required);
    }
    allowAdditional(allow = true) { this.additional = allow; return this; }
    build() {
        return { type: "object", required: [...this.required], additionalProperties: this.additional, properties: { ...this.properties } };
    }
}
