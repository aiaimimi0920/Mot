using System.Text;

namespace G2A.InteractionOrigin;

public sealed partial class OriginSdk
{
    public static void ValidateArgsAgainstSchema(
        Dictionary<string, object?> args,
        Dictionary<string, object?> schema,
        string prefix = "",
        int depth = 0)
    {
        if (depth > 16)
            throw new G2AOriginException("invalid_arguments", 400, "Schema nesting depth exceeded");
        if (schema.Count == 0) return;

        if (schema.TryGetValue("required", out var reqObj) && reqObj is System.Collections.IEnumerable reqEnum and not string)
        {
            foreach (var item in reqEnum)
            {
                string? reqKey = item?.ToString();
                if (!string.IsNullOrEmpty(reqKey) && !args.ContainsKey(reqKey))
                {
                    string qual = string.IsNullOrEmpty(prefix) ? reqKey : $"{prefix}.{reqKey}";
                    throw new G2AOriginException("invalid_arguments", 400, $"Missing required argument '{qual}'");
                }
            }
        }

        var props = schema.TryGetValue("properties", out var propsObj) && propsObj is Dictionary<string, object?> dict
            ? dict : new Dictionary<string, object?>();
        {
            if (schema.TryGetValue("additionalProperties", out var apObj) && apObj is false)
            {
                foreach (string k in args.Keys)
                {
                    if (!props.ContainsKey(k))
                    {
                        string qual = string.IsNullOrEmpty(prefix) ? k : $"{prefix}.{k}";
                        throw new G2AOriginException("invalid_arguments", 400, $"Unexpected argument '{qual}'");
                    }
                }
            }
            foreach (var (k, v) in args)
            {
                if (props.TryGetValue(k, out var specObj) && specObj is Dictionary<string, object?> spec)
                {
                    string qual = string.IsNullOrEmpty(prefix) ? k : $"{prefix}.{k}";
                    ValidateFieldSchema(qual, v, spec, depth + 1);
                }
            }
        }
    }

    private static void ValidateFieldSchema(string name, object? val, Dictionary<string, object?> spec, int depth)
    {
        if (depth > 16)
            throw new G2AOriginException("invalid_arguments", 400, "Schema nesting depth exceeded");
        if (!spec.TryGetValue("type", out var tObj) || tObj is not string ptype) return;

        switch (ptype)
        {
            case "string":
                if (val is not string s)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' must be string");
                if (TryGetDouble(spec, "minLength", out double minL) && s.EnumerateRunes().Count() < minL)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' shorter than minLength");
                if (TryGetDouble(spec, "maxLength", out double maxL) && s.EnumerateRunes().Count() > maxL)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' exceeds maxLength");
                if (spec.TryGetValue("enum", out var enumObj) && enumObj is System.Collections.IEnumerable enumList and not string)
                {
                    bool matched = false;
                    foreach (var e in enumList)
                    {
                        if (string.Equals(e?.ToString(), s, StringComparison.Ordinal)) { matched = true; break; }
                    }
                    if (!matched)
                        throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' not in enum");
                }
                break;
            case "boolean":
                if (val is not bool)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' must be boolean");
                break;
            case "integer":
                if (!TryConvertDouble(val, out double iv) || !double.IsFinite(iv) || Math.Truncate(iv) != iv)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' must be integer");
                CheckNumericBounds(name, iv, spec);
                break;
            case "number":
                if (!TryConvertDouble(val, out double nv) || !double.IsFinite(nv))
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' must be finite number");
                CheckNumericBounds(name, nv, spec);
                break;
            case "array":
                if (val is not System.Collections.IEnumerable arrEnum || val is string || val is System.Collections.IDictionary)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' must be array");
                var items = arrEnum.Cast<object?>().ToList();
                if (TryGetDouble(spec, "minItems", out double minI) && items.Count < minI)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' below minItems");
                if (TryGetDouble(spec, "maxItems", out double maxI) && items.Count > maxI)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' exceeds maxItems");
                if (spec.TryGetValue("items", out var itemSpecObj) && itemSpecObj is Dictionary<string, object?> itemSpec)
                {
                    for (int i = 0; i < items.Count; i++)
                        ValidateFieldSchema($"{name}[{i}]", items[i], itemSpec, depth + 1);
                }
                break;
            case "object":
                if (val is not Dictionary<string, object?> subObj)
                    throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' must be object");
                ValidateArgsAgainstSchema(subObj, spec, name, depth + 1);
                break;
        }
    }

    private static bool TryConvertDouble(object? v, out double d)
    {
        switch (v)
        {
            case int i: d = i; return true;
            case long l: d = l; return true;
            case double db: d = db; return true;
            case float fl: d = fl; return true;
            default: d = 0; return false;
        }
    }

    private static bool TryGetDouble(Dictionary<string, object?> spec, string key, out double d)
    {
        if (spec.TryGetValue(key, out var raw)) return TryConvertDouble(raw, out d);
        d = 0;
        return false;
    }

    private static void CheckNumericBounds(string name, double val, Dictionary<string, object?> spec)
    {
        if (TryGetDouble(spec, "minimum", out double minV) && val < minV)
            throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' below minimum");
        if (TryGetDouble(spec, "maximum", out double maxV) && val > maxV)
            throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' exceeds maximum");
        if (TryGetDouble(spec, "exclusiveMinimum", out double exMin) && val <= exMin)
            throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' must exceed exclusiveMinimum");
        if (TryGetDouble(spec, "exclusiveMaximum", out double exMax) && val >= exMax)
            throw new G2AOriginException("invalid_arguments", 400, $"Argument '{name}' must be below exclusiveMaximum");
    }
}

public sealed class SchemaBuilder
{
    private readonly Dictionary<string, object?> _properties = new(StringComparer.Ordinal);
    private readonly List<string> _required = new();
    private bool _allowAdditional;

    public SchemaBuilder(bool allowAdditional = false) => _allowAdditional = allowAdditional;

    public static SchemaBuilder Object(bool allowAdditional = false) => new(allowAdditional);

    private SchemaBuilder AddProp(string name, Dictionary<string, object?> spec, bool required)
    {
        _properties[name] = spec;
        if (required && !_required.Contains(name)) _required.Add(name);
        return this;
    }

    public SchemaBuilder StringField(string name, bool required = true, int? minLength = null, int? maxLength = null)
    {
        var spec = new Dictionary<string, object?> { ["type"] = "string" };
        if (minLength.HasValue) spec["minLength"] = minLength.Value;
        if (maxLength.HasValue) spec["maxLength"] = maxLength.Value;
        return AddProp(name, spec, required);
    }

    public SchemaBuilder StringEnum(string name, IEnumerable<string> values, bool required = true) =>
        AddProp(name, new Dictionary<string, object?>
        {
            ["type"] = "string",
            ["enum"] = values.Select(v => (object?)v).ToList()
        }, required);

    public SchemaBuilder IntegerField(string name, bool required = true, long? minimum = null, long? maximum = null)
    {
        var spec = new Dictionary<string, object?> { ["type"] = "integer" };
        if (minimum.HasValue) spec["minimum"] = minimum.Value;
        if (maximum.HasValue) spec["maximum"] = maximum.Value;
        return AddProp(name, spec, required);
    }

    public SchemaBuilder NumberField(string name, bool required = true, double? minimum = null, double? maximum = null)
    {
        var spec = new Dictionary<string, object?> { ["type"] = "number" };
        if (minimum.HasValue) spec["minimum"] = minimum.Value;
        if (maximum.HasValue) spec["maximum"] = maximum.Value;
        return AddProp(name, spec, required);
    }

    public SchemaBuilder BooleanField(string name, bool required = false) =>
        AddProp(name, new Dictionary<string, object?> { ["type"] = "boolean" }, required);

    public SchemaBuilder StringArray(string name, bool required = false, int? minItems = null, int? maxItems = null)
    {
        var spec = new Dictionary<string, object?>
        {
            ["type"] = "array",
            ["items"] = new Dictionary<string, object?> { ["type"] = "string" }
        };
        if (minItems.HasValue) spec["minItems"] = minItems.Value;
        if (maxItems.HasValue) spec["maxItems"] = maxItems.Value;
        return AddProp(name, spec, required);
    }

    public SchemaBuilder ObjectField(string name, Dictionary<string, object?> childSchema, bool required = false) =>
        AddProp(name, new Dictionary<string, object?>(childSchema), required);

    public SchemaBuilder AllowAdditional(bool allow = true)
    {
        _allowAdditional = allow;
        return this;
    }

    public Dictionary<string, object?> Build() => new()
    {
        ["type"] = "object",
        ["required"] = _required.Select(r => (object?)r).ToList(),
        ["additionalProperties"] = _allowAdditional,
        ["properties"] = new Dictionary<string, object?>(_properties)
    };
}
