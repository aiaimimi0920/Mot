using System.Net;
using System.Text;
using System.Text.Json;
using G2A.InteractionOrigin;

internal static class AuditRegressionTests
{
    private sealed class Transport : IHubTransportClientPort
    {
        public bool Fail;
        public void PostToHub(string operation, object payload)
        {
            if (Fail && operation == "origin.sync") throw new G2AOriginException("unavailable", 503, "Injected failure");
        }
    }

    private static void Check(bool condition, string message)
    {
        if (!condition) throw new Exception(message);
    }

    private static void Expect(string code, Action action)
    {
        try { action(); }
        catch (G2AOriginException ex) when (ex.Code == code) { return; }
        throw new Exception($"Expected {code}");
    }

    public static void Run()
    {
        CheckBinary64Vectors();
        foreach (var (raw, expected) in new[]
        {
            ("1e-6", "0.000001"), ("1e-7", "1e-7"), ("1e21", "1e+21"), ("1e20", "100000000000000000000"),
            ("333333333.33333329", "333333333.3333333"), ("9007199254740993", "9007199254740992"),
            ("-0", "0"), ("5e-324", "5e-324"), ("1.7976931348623157e308", "1.7976931348623157e+308")
        })
        {
            using var doc = JcsDigest.ParseStrictDocument(raw);
            Check(Encoding.UTF8.GetString(JcsDigest.CanonicalizeUtf8(doc.RootElement)) == expected, $"JCS mismatch: {raw}");
        }
        bool badUtf8 = false;
        try { using var ignored = JcsDigest.ParseStrictDocument(new byte[] { 34, 0xc0, 0xaf, 34 }.AsMemory()); }
        catch (DecoderFallbackException) { badUtf8 = true; }
        Check(badUtf8, "Invalid UTF-8 accepted");

        var tx = new Transport();
        int effects = 0, state = 0, chats = 0, cancelled = 0, unknownCalls = 0, invalidCalls = 0;
        var sdk = new OriginSdk("audit", tx, chatUiHandler: (audience, text, ai) =>
        {
            Check(audience == "player_only" && text == "hello" && ai, "Untrusted chat");
            chats++;
        });
        sdk.BindActorSubject("companion", new object());
        sdk.BindStateModule("state", () => new() { ["value"] = state }, () => new());
        sdk.RegisterCapability(new("#1", "effect", "", new() { "companion" }, new()), (_, _, _, _) =>
        {
            effects++; state++;
            return new EffectInvocationResult.ImmediateSucceeded();
        });
        sdk.RegisterCapability(new("#2", "hold", "", new() { "companion" }, new(), Sustained: true),
            (_, _, _, _) => new EffectInvocationResult.StartedExecuting(() => cancelled++));
        sdk.RegisterCapability(new("#3", "throw", "", new() { "companion" }, new()), (_, _, _, _) =>
        {
            unknownCalls++;
            throw new InvalidOperationException("After mutation");
        });
        sdk.RegisterCapability(new("#4", "invalid", "", new() { "companion" }, new()), (_, _, _, _) =>
        {
            invalidCalls++;
            return new EffectInvocationResult.ImmediateSucceeded(new() { ["invalid"] = double.NaN });
        });
        sdk.PublishCapabilitiesAndBaseline();
        var request = new OriginExecuteRequest("audit", 1, "invoke", "effect", "#1", "companion", new());
        Expect("permission_denied", () => sdk.HandleOriginExecute(request with { SlotId = "other" }));
        Expect("stale_context", () => sdk.HandleOriginExecute(request with { Epoch = 2 }));
        Expect("invalid_request", () => sdk.HandleOriginExecute(request with { Kind = "bad" }));
        Check(effects == 0, "Rejected request ran effect");
        tx.Fail = true;
        Expect("outcome_unknown", () => sdk.HandleOriginExecute(request));
        Check(sdk.HandleOriginExecute(request).State == "succeeded" && effects == 1, "Sync failure repeated effect");
        Expect("conflict", () => sdk.HandleOriginExecute(request with { Args = new() { ["changed"] = true } }));
        tx.Fail = false;
        sdk.FlushDirtySync();

        foreach (string method in new[] { "#3", "#4" })
        {
            var unknown = request with { ExecutionId = method, MethodId = method };
            Expect("outcome_unknown", () => sdk.HandleOriginExecute(unknown));
            Expect("outcome_unknown", () => sdk.HandleOriginExecute(unknown));
            sdk.CompleteStep(method, true);
            Check(sdk.HandleOriginExecute(unknown).State == "succeeded", "Unknown outcome reconciliation failed");
        }
        Check(unknownCalls == 1 && invalidCalls == 1, "Unknown effect was repeated");

        var hold = request with { ExecutionId = "hold", MethodId = "#2" };
        sdk.HandleOriginExecute(hold);
        var cancel = hold with { Kind = "cancel", MethodId = null, Actor = null };
        tx.Fail = true;
        Expect("outcome_unknown", () => sdk.HandleOriginExecute(cancel));
        Check(sdk.HandleOriginExecute(cancel).State == "cancelled" && cancelled == 1, "Cancellation replayed after sync error");
        tx.Fail = false;
        sdk.FlushFullSync();
        Expect("not_found", () => sdk.HandleOriginExecute(cancel with { ExecutionId = "absent" }));

        int cancelThrows = 0;
        sdk.RegisterCapability(new("#5", "bad_cancel", "", new() { "companion" }, new(), Sustained: true),
            (_, _, _, _) => new EffectInvocationResult.StartedExecuting(() => { cancelThrows++; throw new Exception("after cancel"); }));
        sdk.HandleOriginExecute(request with { MethodId = "#5", ExecutionId = "cancel-unknown" });
        var unknownCancel = cancel with { ExecutionId = "cancel-unknown" };
        Expect("outcome_unknown", () => sdk.HandleOriginExecute(unknownCancel));
        Expect("outcome_unknown", () => sdk.HandleOriginExecute(unknownCancel));
        Check(cancelThrows == 1, "Unknown cancellation was repeated");
        sdk.CompleteStep("cancel-unknown", false, reason: "verified stopped");

        var chat = request with { Kind = "deliver_chat", ExecutionId = "chat", MethodId = null, Actor = null,
            Args = new() { ["audience"] = "player_only", ["text"] = "hello", ["ai_provenance"] = true } };
        Check(sdk.HandleOriginExecute(chat).State == "succeeded", "Chat did not deliver");
        sdk.HandleOriginExecute(chat);
        Check(chats == 1, "Chat duplicated");
        Expect("invalid_arguments", () => sdk.HandleOriginExecute(chat with { ExecutionId = "untrusted", Args = new() }));
        Expect("unavailable", () => new OriginSdk("audit", tx).HandleOriginExecute(chat));

        HttpAndSchema(sdk, tx, request, () => effects);
    }

    private static void CheckBinary64Vectors()
    {
        // RFC 8785 Appendix B, shared with the Godot and C++ engine regressions.
        var vectors = new (ulong Bits, string Expected)[]
        {
            (0x0000000000000000UL, "0"), (0x8000000000000000UL, "0"),
            (0x0000000000000001UL, "5e-324"), (0x8000000000000001UL, "-5e-324"),
            (0x7fefffffffffffffUL, "1.7976931348623157e+308"),
            (0xffefffffffffffffUL, "-1.7976931348623157e+308"),
            (0x4340000000000000UL, "9007199254740992"),
            (0xc340000000000000UL, "-9007199254740992"),
            (0x4430000000000000UL, "295147905179352830000"),
            (0x44b52d02c7e14af5UL, "9.999999999999997e+22"),
            (0x44b52d02c7e14af6UL, "1e+23"),
            (0x44b52d02c7e14af7UL, "1.0000000000000001e+23"),
            (0x444b1ae4d6e2ef4eUL, "999999999999999700000"),
            (0x444b1ae4d6e2ef4fUL, "999999999999999900000"),
            (0x444b1ae4d6e2ef50UL, "1e+21"),
            (0x3eb0c6f7a0b5ed8cUL, "9.999999999999997e-7"),
            (0x3eb0c6f7a0b5ed8dUL, "0.000001"),
            (0x41b3de4355555553UL, "333333333.3333332"),
            (0x41b3de4355555554UL, "333333333.33333325"),
            (0x41b3de4355555555UL, "333333333.3333333"),
            (0x41b3de4355555556UL, "333333333.3333334"),
            (0x41b3de4355555557UL, "333333333.33333343"),
            (0xbecbf647612f3696UL, "-0.0000033333333333333333"),
            (0x43143ff3c1cb0959UL, "1424953923781206.2"),
        };
        Check(vectors.Length == 24, "Expected 24 RFC 8785 finite vectors");
        foreach (var (bits, expected) in vectors)
        {
            double number = BitConverter.Int64BitsToDouble(unchecked((long)bits));
            string actual = Encoding.UTF8.GetString(JcsDigest.CanonicalizeUtf8(number));
            Check(actual == expected, $"JCS binary64 {bits:x16}: {actual} != {expected}");
            using var parsed = JcsDigest.ParseStrictDocument(expected);
            double roundtrip = parsed.RootElement.GetDouble();
            Check(number == 0 ? roundtrip == 0 : unchecked((ulong)BitConverter.DoubleToInt64Bits(roundtrip)) == bits,
                $"Strict number parser did not round-trip {expected}");
            Check(Encoding.UTF8.GetString(JcsDigest.CanonicalizeUtf8(parsed.RootElement)) == expected,
                $"Parsed number was not canonical: {expected}");
        }
    }

    private static void HttpAndSchema(OriginSdk sdk, Transport tx, OriginExecuteRequest request, Func<int> effectCount)
    {
        var child = SchemaBuilder.Object().StringField("name", maxLength: 1).Build();
        var schema = SchemaBuilder.Object().ObjectField("child", child, required: true).Build();
        int nestedCalls = 0;
        sdk.RegisterCapability(new("#6", "nested", "", new() { "companion" }, schema), (_, _, args, _) =>
        {
            Check(args["child"] is Dictionary<string, object?>, "Nested HTTP object was flattened");
            nestedCalls++;
            return new EffectInvocationResult.ImmediateSucceeded();
        });
        using var listener = new LoopbackExecuteListener(sdk);
        using var http = new HttpClient(new SocketsHttpHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(5) };
        (HttpStatusCode Status, string Acceptance, string? Code) Send(OriginExecuteRequest payload)
        {
            string json = JsonSerializer.Serialize(new Dictionary<string, object?>
            {
                ["g2a_version"] = "0.0.1", ["request_id"] = Guid.NewGuid().ToString("N"), ["timestamp_ms"] = 1,
                ["operation"] = "origin.execute", ["payload"] = payload
            });
            using var response = http.PostAsync(listener.ExecuteUrl, new StringContent(json, Encoding.UTF8, "application/json")).GetAwaiter().GetResult();
            using var doc = JcsDigest.ParseStrictDocument(response.Content.ReadAsStringAsync().GetAwaiter().GetResult());
            var root = doc.RootElement;
            return (response.StatusCode, root.GetProperty("acceptance").GetString()!,
                root.GetProperty("error").ValueKind == JsonValueKind.Null ? null : root.GetProperty("error").GetProperty("code").GetString());
        }
        var nested = request with { ExecutionId = "nested", MethodId = "#6",
            Args = new() { ["child"] = new Dictionary<string, object?> { ["name"] = "😀" } } };
        Check(Send(nested).Status == HttpStatusCode.OK && nestedCalls == 1, "Nested Unicode boundary failed");
        nested = nested with { ExecutionId = "bad-nested", Args = new() { ["child"] = new Dictionary<string, object?> { ["name"] = "ab" } } };
        var rejected = Send(nested);
        Check(rejected.Code == "invalid_arguments" && rejected.Acceptance == "not_accepted" && nestedCalls == 1, "Schema rejected after effect");
        var strictEmpty = new Dictionary<string, object?> { ["additionalProperties"] = false };
        Expect("invalid_arguments", () => OriginSdk.ValidateArgsAgainstSchema(new() { ["extra"] = 1 }, strictEmpty));
        Expect("invalid_arguments", () => OriginSdk.ValidateArgsAgainstSchema(
            new() { ["values"] = new Dictionary<string, object?>() },
            new() { ["properties"] = new Dictionary<string, object?> { ["values"] = new Dictionary<string, object?> { ["type"] = "array" } } }));

        int before = effectCount();
        tx.Fail = true;
        var failedSync = request with { ExecutionId = "http-sync" };
        var unknown = Send(failedSync);
        Check(unknown.Status == HttpStatusCode.GatewayTimeout && unknown.Acceptance == "unknown" && unknown.Code == "outcome_unknown", "HTTP sync error was marked not_accepted");
        Check(Send(failedSync).Status == HttpStatusCode.OK && effectCount() == before + 1, "HTTP retry repeated effect");
        tx.Fail = false;
        sdk.FlushDirtySync();
        var denied = Send(request with { SlotId = "other", ExecutionId = "http-denied" });
        Check(denied.Acceptance == "not_accepted" && denied.Status == HttpStatusCode.Forbidden, "Pre-effect rejection marked accepted");
    }
}
