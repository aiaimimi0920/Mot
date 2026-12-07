#nullable enable
using System;
using System.Collections.Concurrent;
using System.Threading;
using System.Runtime.ExceptionServices;

namespace G2A.InteractionOrigin.Unity
{
    /// <summary>
    /// Marshals Hub -> Origin execution callbacks safely onto Unity's main game thread.
    /// </summary>
    public sealed class G2AUnityMainThreadDispatcher : IEngineDispatcherPort
    {
        private readonly int _mainThreadId;
        private readonly ConcurrentQueue<Action> _queue = new ConcurrentQueue<Action>();
        private readonly TimeSpan _queueTimeout;

        public G2AUnityMainThreadDispatcher(TimeSpan? queueTimeout = null)
        {
            _mainThreadId = Thread.CurrentThread.ManagedThreadId;
            _queueTimeout = queueTimeout ?? TimeSpan.FromSeconds(5);
            if (_queueTimeout < TimeSpan.Zero)
                throw new ArgumentOutOfRangeException(nameof(queueTimeout));
        }

        public void PumpMainThreadQueue()
        {
            if (Thread.CurrentThread.ManagedThreadId != _mainThreadId)
                throw new InvalidOperationException("The dispatcher must be pumped on its owning game thread.");
            while (_queue.TryDequeue(out var work))
            {
                work();
            }
        }

        public T RunOnGameThread<T>(Func<T> fn)
        {
            if (Thread.CurrentThread.ManagedThreadId == _mainThreadId)
            {
                return fn();
            }

            var work = new PendingWork<T>(fn);
            _queue.Enqueue(work.Execute);
            return work.Wait(_queueTimeout);
        }

        private sealed class PendingWork<T>
        {
            private enum WorkState { Pending, Running, Cancelled, Completed }
            private readonly object _gate = new object();
            private readonly Func<T> _fn;
            private WorkState _state;
            private T? _result;
            private ExceptionDispatchInfo? _error;

            public PendingWork(Func<T> fn) => _fn = fn;

            public void Execute()
            {
                lock (_gate)
                {
                    if (_state != WorkState.Pending) return;
                    _state = WorkState.Running;
                }
                try
                {
                    _result = _fn();
                }
                catch (Exception ex)
                {
                    _error = ExceptionDispatchInfo.Capture(ex);
                }
                finally
                {
                    lock (_gate)
                    {
                        _state = WorkState.Completed;
                        Monitor.PulseAll(_gate);
                    }
                }
            }

            public T Wait(TimeSpan timeout)
            {
                var started = System.Diagnostics.Stopwatch.StartNew();
                lock (_gate)
                {
                    while (_state != WorkState.Completed)
                    {
                        var remaining = timeout - started.Elapsed;
                        if (_state == WorkState.Pending && remaining <= TimeSpan.Zero)
                        {
                            _state = WorkState.Cancelled;
                            throw new TimeoutException("Game-thread dispatch expired before execution.");
                        }
                        // Running side effects cannot be cancelled by abandoning their waiter.
                        // Wait for the actual result rather than fabricate a timeout/default result.
                        if (_state == WorkState.Running)
                            Monitor.Wait(_gate);
                        else
                            Monitor.Wait(_gate, remaining);
                    }
                    _error?.Throw();
                    return _result!;
                }
            }
        }
    }
}
