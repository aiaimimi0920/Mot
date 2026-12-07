using G2A.InteractionOrigin.Unity;

// Scheduler-only proof. This deliberately does not claim Unity/editor compatibility.
var dispatcher = new G2AUnityMainThreadDispatcher(TimeSpan.FromMilliseconds(30));
int effects = 0;
var expired = Task.Run(() =>
{
    try
    {
        dispatcher.RunOnGameThread(() => ++effects);
        throw new Exception("An expired pending callback fabricated success.");
    }
    catch (TimeoutException) { }
});
expired.GetAwaiter().GetResult();
dispatcher.PumpMainThreadQueue();
Require(effects == 0, "An expired pending callback ran later.");

var runningDispatcher = new G2AUnityMainThreadDispatcher(TimeSpan.FromMilliseconds(100));
using var entered = new ManualResetEventSlim();
using var release = new ManualResetEventSlim();
var running = Task.Run(() => runningDispatcher.RunOnGameThread(() =>
{
    entered.Set();
    release.Wait();
    return 42;
}));
var releaser = Task.Run(() =>
{
    try
    {
        Require(entered.Wait(TimeSpan.FromSeconds(2)), "Callback did not start.");
        Thread.Sleep(150);
        Require(!running.IsCompleted, "A running callback fabricated timeout/default result.");
    }
    finally { release.Set(); }
});
var deadline = DateTime.UtcNow.AddSeconds(2);
while (!entered.IsSet && DateTime.UtcNow < deadline)
{
    runningDispatcher.PumpMainThreadQueue();
    Thread.Yield();
}
Require(running.GetAwaiter().GetResult() == 42, "The running result was lost.");
releaser.GetAwaiter().GetResult();

var wrongThread = Task.Run(() =>
{
    try
    {
        runningDispatcher.PumpMainThreadQueue();
        throw new Exception("Dispatcher accepted the wrong game thread.");
    }
    catch (InvalidOperationException) { }
});
wrongThread.GetAwaiter().GetResult();
Console.WriteLine("PASS: pending cancellation, running completion, game-thread affinity.");

static void Require(bool condition, string message)
{
    if (!condition) throw new Exception(message);
}

namespace G2A.InteractionOrigin
{
    public interface IEngineDispatcherPort
    {
        T RunOnGameThread<T>(Func<T> fn);
    }
}
