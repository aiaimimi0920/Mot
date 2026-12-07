namespace G2A.InteractionOrigin;

public sealed partial class OriginSdk
{
    private int _syncInProgress;

    private IDisposable EnterSync()
    {
        // Blocking here deadlocks a host thread if the current sender is awaiting
        // its game-thread dispatcher. Rejected producers keep all pending data.
        if (Interlocked.CompareExchange(ref _syncInProgress, 1, 0) != 0)
            throw new G2AOriginException("resource_limit", 429, "Origin sync already in progress; retry when idle");
        return new SyncLease(this);
    }

    private sealed class SyncLease(OriginSdk owner) : IDisposable
    {
        public void Dispose() => Volatile.Write(ref owner._syncInProgress, 0);
    }
}
