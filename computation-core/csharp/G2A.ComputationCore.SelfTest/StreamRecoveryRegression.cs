using System.Net;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using G2A.ComputationCore;

internal static class StreamRecoveryRegression
{
    public static async Task RunAsync()
    {
        foreach (string mode in new[] { "sse", "websocket" }) await CheckModeAsync(mode);
    }

    private static async Task CheckModeAsync(string mode)
    {
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(8));
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int streams = 0, resumes = 0;
        bool failedResume = false, crossedFailedResume = false;
        var cursors = new List<string>();
        var seen = new List<long>();
        var replayed = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        string digest = JcsDigest.ComputeSha256("g2a.cap.v1", Array.Empty<object>());
        string Event(long rev) => JsonSerializer.Serialize(new
        {
            event_id = $"event-{rev}", @event = "context.push", session_id = "recovery",
            payload = new ProjectedContext("slot", 1, rev, digest, StateBrief: new(), ActiveMethods: new())
        });
        await using var sdk = new CoreSdk(allowLoopback: true, streamMode: mode);
        sdk.OnContext = ctx =>
        {
            seen.Add(ctx.Rev);
            if (ctx.Rev == 2) replayed.TrySetResult(true);
        };
        sdk.CustomPostTransport = (operation, _, _, _) =>
        {
            if (operation == "session.authorize")
                return Task.FromResult(JsonSerializer.SerializeToElement(new
                {
                    session_id = "recovery", capability_table_digest = digest, capability_table = Array.Empty<object>(),
                    frozen_scope = new FrozenScope("player", "core", "game", "slot", "companion", "player_metered", new(), digest)
                }));
            if (operation == "session.resume")
            {
                resumes++;
                if (resumes == 1)
                {
                    failedResume = true;
                    throw new G2ACoreException("unavailable", 503, "resume must retry before replay");
                }
                failedResume = false;
                return Task.FromResult(JsonSerializer.SerializeToElement(new { actions_paused = false }));
            }
            return Task.FromResult(JsonSerializer.SerializeToElement(new { }));
        };
        async Task ServeAsync()
        {
            try
            {
                while (!stop.IsCancellationRequested)
                {
                    using var client = await listener.AcceptTcpClientAsync(stop.Token);
                    await using var stream = client.GetStream();
                    using var reader = new StreamReader(stream, Encoding.ASCII, false, 1024, leaveOpen: true);
                    string start = await reader.ReadLineAsync(stop.Token) ?? "";
                    var headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                    while (await reader.ReadLineAsync(stop.Token) is { Length: > 0 } line)
                    {
                        int split = line.IndexOf(':');
                        if (split > 0) headers[line[..split]] = line[(split + 1)..].Trim();
                    }
                    streams++;
                    if (failedResume) crossedFailedResume = true;
                    if (streams > 1) cursors.Add(start + "|" + headers.GetValueOrDefault("Last-Event-ID", ""));
                    if (mode == "sse")
                    {
                        await stream.WriteAsync(Encoding.UTF8.GetBytes("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"), stop.Token);
                        await stream.WriteAsync(Encoding.UTF8.GetBytes("data: " + Event(1) + "\n\n"), stop.Token);
                        if (streams > 1)
                            await stream.WriteAsync(Encoding.UTF8.GetBytes("data: " + Event(2) + "\n\n"), stop.Token);
                    }
                    else
                    {
                        string accept = Convert.ToBase64String(SHA1.HashData(Encoding.ASCII.GetBytes(
                            headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")));
                        await stream.WriteAsync(Encoding.ASCII.GetBytes(
                            $"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"), stop.Token);
                        await WriteFrameAsync(stream, Event(1), stop.Token);
                        if (streams > 1) await WriteFrameAsync(stream, Event(2), stop.Token);
                    }
                    await stream.FlushAsync(stop.Token);
                    if (streams > 1) await Task.Delay(Timeout.Infinite, stop.Token);
                }
            }
            catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
            catch (SocketException) when (stop.IsCancellationRequested) { }
        }
        Task server = ServeAsync();
        try
        {
            string endpoint = $"http://127.0.0.1:{((IPEndPoint)listener.LocalEndpoint).Port}";
            await sdk.ConnectAsync(endpoint, "token", "slot", ct: stop.Token);
            await replayed.Task.WaitAsync(stop.Token);
            if (!seen.SequenceEqual(new long[] { 1, 2 }) || streams != 2 || resumes < 2 || crossedFailedResume)
                throw new Exception($"{mode}: reconnect crossed failed resume or replay deduplication failed");
            if (cursors.Count != 1 || !cursors[0].Contains("replay=1") ||
                !cursors[0].Contains("last_event_id=event-1") || !cursors[0].EndsWith("|event-1"))
                throw new Exception($"{mode}: replay cursor missing");
        }
        finally
        {
            await sdk.ShutdownAsync(false);
            stop.Cancel();
            listener.Stop();
            await server;
        }
    }

    private static async Task WriteFrameAsync(Stream stream, string payload, CancellationToken ct)
    {
        byte[] data = Encoding.UTF8.GetBytes(payload);
        byte[] header = data.Length < 126 ? new[] { (byte)0x81, (byte)data.Length }
            : new[] { (byte)0x81, (byte)126, (byte)(data.Length >> 8), (byte)data.Length };
        await stream.WriteAsync(header, ct);
        await stream.WriteAsync(data, ct);
    }
}
