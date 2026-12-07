using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;

namespace G2A.ComputationCore;

/// <summary>
/// RFC 8785 (JCS) Canonical JSON Serializer and SHA-256 Domain-Separated Digest Utility for G2A V0.0.1.
/// </summary>
public static class JcsDigest
{
    public static byte[] CanonicalizeUtf8(object? value)
    {
        byte[] rawUtf8 = JsonSerializer.SerializeToUtf8Bytes(value);
        ValidateStrictUtf8Json(rawUtf8);
        using var doc = JsonDocument.Parse(rawUtf8, new JsonDocumentOptions
        {
            AllowTrailingCommas = false,
            CommentHandling = JsonCommentHandling.Disallow
        });
        var sb = new StringBuilder(rawUtf8.Length);
        WriteCanonicalElement(sb, doc.RootElement);
        return Encoding.UTF8.GetBytes(sb.ToString());
    }

    public static string ComputeSha256(string domainTag, object? value)
    {
        byte[] canon = CanonicalizeUtf8(value);
        using var hasher = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        hasher.AppendData(Encoding.UTF8.GetBytes(domainTag));
        ReadOnlySpan<byte> sep = stackalloc byte[1] { 0 };
        hasher.AppendData(sep);
        hasher.AppendData(canon);
        Span<byte> digest = stackalloc byte[32];
        hasher.GetHashAndReset(digest);
        return "sha256:" + Convert.ToHexString(digest).ToLowerInvariant();
    }

    public static JsonDocument ParseStrictDocument(string rawJson)
    {
        byte[] utf8 = Encoding.UTF8.GetBytes(rawJson);
        return ParseStrictDocument(utf8.AsMemory());
    }

    public static JsonDocument ParseStrictDocument(ReadOnlyMemory<byte> utf8Bytes)
    {
        ValidateStrictUtf8Json(utf8Bytes.Span);
        return JsonDocument.Parse(utf8Bytes, new JsonDocumentOptions
        {
            AllowTrailingCommas = false,
            CommentHandling = JsonCommentHandling.Disallow
        });
    }

    public static object? ConvertElement(JsonElement el) => el.ValueKind switch
    {
        JsonValueKind.String => el.GetString(),
        JsonValueKind.Number => el.TryGetInt64(out long l) ? l : el.GetDouble(),
        JsonValueKind.True => true,
        JsonValueKind.False => false,
        JsonValueKind.Null or JsonValueKind.Undefined => null,
        JsonValueKind.Array => el.EnumerateArray().Select(ConvertElement).ToList(),
        JsonValueKind.Object => el.EnumerateObject().ToDictionary(p => p.Name, p => ConvertElement(p.Value), StringComparer.Ordinal),
        _ => el.GetRawText()
    };

    private static void ValidateStrictUtf8Json(ReadOnlySpan<byte> utf8Bytes)
    {
        var reader = new Utf8JsonReader(utf8Bytes, new JsonReaderOptions
        {
            AllowTrailingCommas = false,
            CommentHandling = JsonCommentHandling.Disallow
        });
        var objectKeyScopes = new Stack<HashSet<string>>();
        while (reader.Read())
        {
            switch (reader.TokenType)
            {
                case JsonTokenType.StartObject:
                    objectKeyScopes.Push(new HashSet<string>(StringComparer.Ordinal));
                    break;
                case JsonTokenType.EndObject:
                    objectKeyScopes.Pop();
                    break;
                case JsonTokenType.PropertyName:
                    string prop = reader.GetString()!;
                    CheckValidUtf16NoLoneSurrogates(prop);
                    if (!objectKeyScopes.Peek().Add(prop))
                        throw new InvalidOperationException($"Duplicate JSON object key '{prop}'");
                    break;
                case JsonTokenType.String:
                    CheckValidUtf16NoLoneSurrogates(reader.GetString()!);
                    break;
                case JsonTokenType.Number:
                    double d = reader.GetDouble();
                    if (double.IsNaN(d) || double.IsInfinity(d))
                        throw new InvalidOperationException("Non-finite float is forbidden in strict G2A JSON");
                    break;
            }
        }
    }

    private static void CheckValidUtf16NoLoneSurrogates(string s)
    {
        for (int i = 0; i < s.Length; i++)
        {
            char c = s[i];
            if (char.IsHighSurrogate(c))
            {
                if (i + 1 >= s.Length || !char.IsLowSurrogate(s[i + 1]))
                    throw new InvalidOperationException("Lone high UTF-16 surrogate in JSON string");
                i++;
            }
            else if (char.IsLowSurrogate(c))
            {
                throw new InvalidOperationException("Lone low UTF-16 surrogate in JSON string");
            }
        }
    }

    private static void WriteCanonicalElement(StringBuilder sb, JsonElement el)
    {
        switch (el.ValueKind)
        {
            case JsonValueKind.Null:
            case JsonValueKind.Undefined:
                sb.Append("null");
                break;
            case JsonValueKind.True:
                sb.Append("true");
                break;
            case JsonValueKind.False:
                sb.Append("false");
                break;
            case JsonValueKind.String:
                WriteCanonicalString(sb, el.GetString()!);
                break;
            case JsonValueKind.Number:
                // JCS numbers use IEEE-754 binary64 even when the source token is integral.
                sb.Append(FormatRfc8785Double(el.GetDouble()));
                break;
            case JsonValueKind.Array:
                sb.Append('[');
                bool firstElem = true;
                foreach (var item in el.EnumerateArray())
                {
                    if (!firstElem) sb.Append(',');
                    firstElem = false;
                    WriteCanonicalElement(sb, item);
                }
                sb.Append(']');
                break;
            case JsonValueKind.Object:
                var props = new List<JsonProperty>();
                foreach (var p in el.EnumerateObject()) props.Add(p);
                props.Sort((a, b) => string.CompareOrdinal(a.Name, b.Name));
                sb.Append('{');
                for (int i = 0; i < props.Count; i++)
                {
                    if (i > 0) sb.Append(',');
                    WriteCanonicalString(sb, props[i].Name);
                    sb.Append(':');
                    WriteCanonicalElement(sb, props[i].Value);
                }
                sb.Append('}');
                break;
        }
    }

    private static void WriteCanonicalString(StringBuilder sb, string s)
    {
        CheckValidUtf16NoLoneSurrogates(s);
        sb.Append('"');
        foreach (char c in s)
        {
            switch (c)
            {
                case '"': sb.Append("\\\""); break;
                case '\\': sb.Append("\\\\"); break;
                case '\b': sb.Append("\\b"); break;
                case '\f': sb.Append("\\f"); break;
                case '\n': sb.Append("\\n"); break;
                case '\r': sb.Append("\\r"); break;
                case '\t': sb.Append("\\t"); break;
                default:
                    if (c <= 0x1F)
                        sb.AppendFormat(CultureInfo.InvariantCulture, "\\u{0:x4}", (int)c);
                    else
                        sb.Append(c);
                    break;
            }
        }
        sb.Append('"');
    }

    private static string FormatRfc8785Double(double f)
    {
        if (double.IsNaN(f) || double.IsInfinity(f))
            throw new InvalidOperationException("Non-finite float is forbidden");
        if (f == 0.0) return "0";
        string sign = f < 0 ? "-" : "";
        string shortest = Math.Abs(f).ToString("R", CultureInfo.InvariantCulture);
        int eIdx = shortest.IndexOf('E');
        int exponent = eIdx >= 0 ? int.Parse(shortest[(eIdx + 1)..], CultureInfo.InvariantCulture) : 0;
        string mantissa = eIdx >= 0 ? shortest[..eIdx] : shortest;
        int dot = mantissa.IndexOf('.');
        int point = (dot >= 0 ? dot : mantissa.Length) + exponent;
        string digits = mantissa.Replace(".", "", StringComparison.Ordinal);
        int leading = 0;
        while (leading < digits.Length - 1 && digits[leading] == '0') leading++;
        digits = digits[leading..].TrimEnd('0');
        point -= leading;
        if (point > 0 && point <= 21)
            return sign + (point >= digits.Length ? digits + new string('0', point - digits.Length) : digits.Insert(point, "."));
        if (point <= 0 && point > -6)
            return sign + "0." + new string('0', -point) + digits;
        string scientific = digits.Length == 1 ? digits : digits.Insert(1, ".");
        int power = point - 1;
        return sign + scientific + "e" + (power >= 0 ? "+" : "") + power.ToString(CultureInfo.InvariantCulture);
    }
}
