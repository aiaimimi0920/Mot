using System.Reflection;
using System.Text;
using System.Text.Json;
using G2A.ComputationCore;

internal static class CoreBoundaryRegression
{
    private static void Check(bool condition, string message)
    {
        if (!condition) throw new Exception(message);
    }

    private static async Task ExpectCode(Func<Task> action, string code, Exception? same = null)
    {
        try { await action(); }
        catch (G2ACoreException ex) when (ex.Code == code && (same == null || ReferenceEquals(same, ex))) { return; }
        throw new Exception($"Expected {code}");
    }

    private static readonly string Digest = JcsDigest.ComputeSha256("g2a.cap.v1", Array.Empty<object>());
    private static JsonElement Json(object value) => JsonSerializer.SerializeToElement(value);
    private static JsonElement Authorization() => Json(new
    {
        session_id = "session-1", capability_table_digest = Digest, capability_table = Array.Empty<object>(),
        frozen_scope = new FrozenScope("player", "core", "game", "slot", "companion", "player_metered", new(), Digest)
    });

    public static async Task RunAsync()
    {
        CheckBinary64Vectors();
        foreach (var (number, expected) in new (double, string)[]
        {
            (0.1, "0.1"), (-0d, "0"), (1e-6, "0.000001"), (1e-7, "1e-7"),
            (1e20, "100000000000000000000"), (1e21, "1e+21"),
            (333333333.33333329, "333333333.3333333"), (double.Epsilon, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (1000000000000000100d, "1000000000000000100"),
        })
        {
            string actual = Encoding.UTF8.GetString(JcsDigest.CanonicalizeUtf8(number));
            Check(actual == expected, $"JCS number {number:R}: {actual} != {expected}");
        }
        using (var largeInteger = JcsDigest.ParseStrictDocument("9007199254740993"))
            Check(Encoding.UTF8.GetString(JcsDigest.CanonicalizeUtf8(largeInteger.RootElement)) == "9007199254740992",
                "JCS integral tokens must use binary64");

        var store = new InMemoryCompanionStore();
        var record = new MemoryRecord("bound", 1, "game_observed", false, "same_game_companion", "secret", GameOriginId: "game-a");
        store.UpsertPlayerRecord("player", record);
        store.UpsertPlayerRecord("player", record with { MemoryId = "unknown", GameOriginId = null });
        Check(store.RecallSafe("player", new()).Count == 0, "Missing game origin must fail closed");
        Check(store.RecallSafe("player", new(GameOriginId: "game-b")).Count == 0, "Different game must not recall");
        Check(store.RecallSafe("player", new(GameOriginId: "game-a")).Single().MemoryId == "bound", "Same game recall");
        var memory = new MemoryService(store);
        Check(memory.ImportBundle("other", memory.ExportBundle("player"), Array.Empty<string>()).RecordStatuses.Count == 0,
            "Empty selected IDs must import no records");
        Check(store.ListRecords("other").Count == 0, "No hidden import");

        int plans = 0;
        await using var sdk = new CoreSdk((_, _, _) => { plans++; return new PlanDecision(); }, allowLoopback: true);
        sdk.CustomPostTransport = (_, _, _, _) => Task.FromResult(Authorization());
        await sdk.ConnectAsync("http://127.0.0.1", "token", "slot", startBackgroundLoops: false);
        var fresh = new ProjectedContext("slot", 1, 2, Digest, StateBrief: new(), ActiveMethods: new());
        var queue = new MethodCallQueue("Q1", 1, 1, "player_command", true, "original", new());
        sdk.CustomPostTransport = (_, _, _, _) => Task.FromResult(Json(new { actions_paused = true, latest_context = fresh }));
        await sdk.ResumeSessionAsync();
        Check(sdk.ActionsPaused && sdk.LatestContext?.Rev == 2, "Resume must adopt pause and context");
        int requests = 0;
        sdk.CustomPostTransport = (_, _, _, _) => { requests++; return Task.FromResult(Json(new QueueReceipt("Q1", "completed", new()))); };
        await ExpectCode(async () => await sdk.SubmitQueueWithRecoveryAsync(queue), "conflict");
        Check(requests == 0, "Paused submit must not send");
        sdk.CustomPostTransport = (_, _, _, _) => Task.FromResult(Json(new { actions_paused = false }));
        await sdk.ResumeSessionAsync();

        var stale = new G2ACoreException("stale_context", 409, "Q1 stale", freshContext: fresh);
        sdk.CustomPostTransport = (_, _, _, _) => throw stale;
        await ExpectCode(async () => await sdk.SubmitQueueWithRecoveryAsync(queue), "stale_context", stale);
        Check(plans == 0 && sdk.LatestContext?.Rev == 2, "Stale Q1 must not create hidden Q2");

        var wrong = new QueueReceipt("Q2", "completed", new());
        sdk.CustomPostTransport = (_, _, _, _) => Task.FromResult(Json(wrong));
        await ExpectCode(async () => await sdk.SubmitQueueWithRecoveryAsync(queue), "invalid_response");
        await ExpectCode(async () => await sdk.QueryQueueAsync("Q1"), "invalid_response");
        await ExpectCode(async () => await sdk.CancelQueueAsync("Q1"), "invalid_response");
        await ExpectCode(async () => await sdk.WaitForQueueTerminalAsync("Q1", wrong), "invalid_response");

        sdk.CustomPostTransport = (_, _, _, _) => throw new G2ACoreException("confirmation_required", 409, "confirm");
        Check(await sdk.SubmitQueueWithRecoveryAsync(queue) == null, "Confirmation must hold Q1");
        sdk.CustomPostTransport = (_, _, _, _) => Task.FromResult(Json(wrong));
        await ExpectCode(async () => await sdk.OnEventQueueConfirmedAsync("Q1"), "invalid_response");
        var receipts = (Dictionary<string, QueueReceipt>)typeof(CoreSdk)
            .GetField("_confirmedReceipts", BindingFlags.Instance | BindingFlags.NonPublic)!.GetValue(sdk)!;
        Check(!receipts.ContainsKey("Q1"), "Wrong receipt must not enter confirmation cache");
        receipts["Q1"] = wrong;
        await ExpectCode(async () => await sdk.WaitForQueueTerminalAsync("Q1"), "invalid_response");
        receipts.Clear();

        var reconnect = typeof(CoreSdk).GetMethod("ResumeBeforeReconnectAsync", BindingFlags.Instance | BindingFlags.NonPublic)!;
        sdk.CustomPostTransport = (_, _, _, _) => throw new G2ACoreException("unavailable", 503, "resume rejected");
        bool allowed = await (Task<bool>)reconnect.Invoke(sdk, new object[] { CancellationToken.None })!;
        Check(!allowed && sdk.ActionsPaused && !sdk.Closed, "Failed resume cannot authorize replay");
        sdk.CustomPostTransport = (_, _, _, _) => Task.FromResult(Json(new { actions_paused = false, latest_context = fresh }));
        allowed = await (Task<bool>)reconnect.Invoke(sdk, new object[] { CancellationToken.None })!;
        Check(allowed && !sdk.ActionsPaused && sdk.LatestContext?.Rev == 2, "Successful resume may replay");

        await TestPlannerPauseAsync(fresh);
    }

    private static void CheckBinary64Vectors()
    {
        // RFC 8785 Appendix B, shared with the Origin C#/C++ and Godot regressions.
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

    private static async Task TestPlannerPauseAsync(ProjectedContext fresh)
    {
        CoreSdk? sdk = null;
        var planner = new DelegatePlanner(async (_, _, _, ct) =>
        {
            await sdk!.ResumeSessionAsync(ct);
            return new PlanDecision("paused meanwhile", new() { new(0, "m", "companion", new()) });
        });
        await using var owned = new CoreSdk(planner, allowLoopback: true);
        sdk = owned;
        sdk.CustomPostTransport = (_, _, _, _) => Task.FromResult(Authorization());
        await sdk.ConnectAsync("http://127.0.0.1", "token", "slot", startBackgroundLoops: false);
        int submits = 0;
        sdk.CustomPostTransport = (operation, _, _, _) =>
        {
            if (operation == "queue.submit") submits++;
            return Task.FromResult(Json(new { actions_paused = true }));
        };
        var onContext = typeof(CoreSdk).GetMethod("OnContextReceivedAsync", BindingFlags.Instance | BindingFlags.NonPublic)!;
        await ExpectCode(async () => await (Task<QueueReceipt?>)onContext.Invoke(sdk, new object[] { fresh, 0, CancellationToken.None })!, "conflict");
        Check(submits == 0, "In-flight planner must obey final paused gate");
    }
}
