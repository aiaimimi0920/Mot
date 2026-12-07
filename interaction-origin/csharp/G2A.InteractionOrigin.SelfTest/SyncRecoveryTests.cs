using G2A.InteractionOrigin;

internal static class SyncRecoveryTests
{
    private sealed class FailingTransport : IHubTransportClientPort
    {
        public bool Fail { get; set; }
        public Action? BeforeSend { get; set; }
        public Dictionary<string, object?>? LastFrame { get; private set; }

        public void PostToHub(string operation, object payload)
        {
            if (operation != "origin.sync") return;
            LastFrame = (Dictionary<string, object?>)payload;
            BeforeSend?.Invoke();
            if (Fail)
            {
                bool delta = (string?)LastFrame["mode"] == "delta";
                throw new G2AOriginException(delta ? "stale_context" : "unavailable", delta ? 409 : 503, "Injected sync failure");
            }
        }
    }

    public static void Run()
    {
        var tx = new FailingTransport();
        var sdk = new OriginSdk("slot-recovery", tx);
        sdk.BindActorSubject("companion", new object());
        sdk.RegisterCapability(
            new CapabilityEntry("#01", "hold", "Hold", new() { "companion" }, new(), Sustained: true),
            (_, _, _, _) => new EffectInvocationResult.StartedExecuting());
        sdk.PublishCapabilitiesAndBaseline();
        var rev = sdk.CurrentRev;
        sdk.HandleOriginExecute(new OriginExecuteRequest("slot-recovery", 1, "invoke", "exec-recovery", "#01", "companion", new()));
        tx.Fail = true;
        ExpectFailure(() => sdk.CompleteStep("exec-recovery", true));
        if (sdk.CurrentRev != rev) throw new Exception("Failed full sync advanced revision");
        ExpectFailure(sdk.FlushFullSync);
        tx.Fail = false;
        sdk.FlushFullSync();
        var settled = (List<OriginExecuteReply>)tx.LastFrame!["settled_executions"]!;
        if (settled.Count != 1 || settled[0].ExecutionId != "exec-recovery")
            throw new Exception("Failed full sync lost settlement");
        if (sdk.CurrentRev != rev + 1 || sdk.FlushDirtySync())
            throw new Exception("Recovered full baseline did not commit exactly once");

        using var started = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        int calls = 0;
        tx.BeforeSend = () =>
        {
            if (Interlocked.Increment(ref calls) != 1) return;
            started.Set();
            if (!release.Wait(TimeSpan.FromSeconds(5))) throw new Exception("Test release timed out");
            throw new G2AOriginException("unavailable", 503, "Older failure");
        };
        var older = Task.Run(() => ExpectFailure(sdk.FlushFullSync));
        try
        {
            if (!started.Wait(TimeSpan.FromSeconds(5))) throw new Exception("Test send timed out");
            try { sdk.FlushFullSync(); throw new Exception("Concurrent sync was not rejected"); }
            catch (G2AOriginException ex) when (ex.Code == "resource_limit" && ex.HttpStatus == 429) { }
            if (sdk.CurrentRev != rev + 1) throw new Exception("In-progress sync changed committed revision");
            release.Set();
            older.GetAwaiter().GetResult();
            if (sdk.CurrentRev != rev + 1) throw new Exception("Failed sync did not restore its baseline");
            sdk.FlushFullSync();
            if (sdk.CurrentRev != rev + 2) throw new Exception("Sync gate was not released after failure");
        }
        finally
        {
            release.Set();
            older.GetAwaiter().GetResult();
        }
    }

    private static void ExpectFailure(Action action)
    {
        try { action(); }
        catch (G2AOriginException ex) when (ex.Code == "unavailable") { return; }
        throw new Exception("Expected injected unavailable error");
    }
}
