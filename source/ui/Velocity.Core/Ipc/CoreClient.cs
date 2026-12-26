using System.Collections.Concurrent;
using System.Diagnostics;
using System.IO.Pipes;
using System.Security.Principal;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Velocity.Core.Ipc;

public sealed class CoreClientOptions
{
    /// <summary>Pipe name without the <c>\\.\pipe\</c> prefix.</summary>
    public string PipeName { get; init; } = DefaultPipeName();
    /// <summary>Folder holding <c>ipc.token</c>.</summary>
    public string DataDir { get; init; } = DefaultDataDir();
    /// <summary>vdmcore.exe to start when the service is not running (null = do not start).</summary>
    public string? CoreExePath { get; init; } = DefaultCoreExe();
    public TimeSpan StartTimeout { get; init; } = TimeSpan.FromSeconds(15);
    public string ClientName { get; init; } = "ui";

    public static string DefaultPipeName()
    {
        var env = Environment.GetEnvironmentVariable("VDM_PIPE_NAME");
        if (!string.IsNullOrEmpty(env)) return env.Replace(@"\\.\pipe\", "", StringComparison.OrdinalIgnoreCase);
        var sid = WindowsIdentity.GetCurrent().User?.Value ?? throw new InvalidOperationException("no user SID");
        return $"vdm-{sid}";
    }

    public static string DefaultDataDir() =>
        Environment.GetEnvironmentVariable("VDM_DATA_DIR") is { Length: > 0 } d
            ? d
            : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Velocity");

    public static string? DefaultCoreExe()
    {
        if (Environment.GetEnvironmentVariable("VDM_CORE_PATH") is { Length: > 0 } p) return p;
        var local = Path.Combine(AppContext.BaseDirectory, "vdmcore.exe");
        return File.Exists(local) ? local : null;
    }
}

public sealed class CoreException(string message) : Exception(message);

/// <summary>
/// Connection to vdmcore over its named pipe. Thread-safe. Events are raised on
/// a background thread.
/// </summary>
public sealed class CoreClient : IAsyncDisposable
{
    private readonly CoreClientOptions _opt;
    private NamedPipeClientStream? _pipe;
    private readonly SemaphoreSlim _writeLock = new(1, 1);
    private readonly ConcurrentDictionary<ulong, TaskCompletionSource<JsonElement>> _pending = new();
    private long _nextId;
    private Task? _reader;
    private readonly CancellationTokenSource _cts = new();

    public event Action<CoreEvent>? EventReceived;
    public event Action<Exception?>? Disconnected;
    public string? ServerVersion { get; private set; }
    /// <summary>The vdmcore process this client started, if it had to start one.</summary>
    public Process? StartedProcess { get; private set; }

    public CoreClient(CoreClientOptions? options = null) => _opt = options ?? new CoreClientOptions();

    /// <summary>Connect (starting vdmcore if needed), authenticate, and start reading.</summary>
    public async Task ConnectAsync(CancellationToken ct = default)
    {
        var deadline = DateTime.UtcNow + _opt.StartTimeout;
        bool started = false;
        while (true)
        {
            var pipe = new NamedPipeClientStream(".", _opt.PipeName, PipeDirection.InOut, PipeOptions.Asynchronous);
            try
            {
                await pipe.ConnectAsync(200, ct).ConfigureAwait(false);
                _pipe = pipe;
                break;
            }
            catch (TimeoutException)
            {
                await pipe.DisposeAsync().ConfigureAwait(false);
                if (!started && _opt.CoreExePath is { } exe)
                {
                    StartedProcess = Process.Start(new ProcessStartInfo(exe) { UseShellExecute = false, WorkingDirectory = Path.GetDirectoryName(exe)! });
                    started = true;
                }
                if (DateTime.UtcNow > deadline)
                    throw new CoreException(started || _opt.CoreExePath is not null
                        ? "The Velocity service did not start."
                        : "The Velocity service is not running and vdmcore.exe was not found.");
                await Task.Delay(150, ct).ConfigureAwait(false);
            }
        }

        _reader = Task.Run(ReadLoopAsync);

        // The token file can be stale for a moment after a crash; re-read it until accepted.
        string tokenPath = Path.Combine(_opt.DataDir, "ipc.token");
        while (true)
        {
            string token = File.Exists(tokenPath) ? (await File.ReadAllTextAsync(tokenPath, ct).ConfigureAwait(false)).Trim() : "";
            try
            {
                var hello = await CallAsync("hello", new { token, client = _opt.ClientName, protocol = 1 }, ct).ConfigureAwait(false);
                ServerVersion = hello.TryGetProperty("version", out var v) ? v.GetString() : null;
                return;
            }
            catch (CoreException ex) when (ex.Message == "invalid token" && DateTime.UtcNow < deadline)
            {
                // Server closes the connection after a failed hello: reconnect.
                await ReconnectAsync(ct).ConfigureAwait(false);
                await Task.Delay(200, ct).ConfigureAwait(false);
            }
        }
    }

    private async Task ReconnectAsync(CancellationToken ct)
    {
        var old = _pipe;
        _pipe = null; // the old reader must not report a disconnect
        if (old is not null) await old.DisposeAsync().ConfigureAwait(false);
        if (_reader is not null) { try { await _reader.ConfigureAwait(false); } catch { } }
        var pipe = new NamedPipeClientStream(".", _opt.PipeName, PipeDirection.InOut, PipeOptions.Asynchronous);
        await pipe.ConnectAsync((int)_opt.StartTimeout.TotalMilliseconds, ct).ConfigureAwait(false);
        _pipe = pipe;
        _reader = Task.Run(ReadLoopAsync);
    }

    private async Task ReadLoopAsync()
    {
        var pipe = _pipe!;
        Exception? error = null;
        try
        {
            while (!_cts.IsCancellationRequested)
            {
                var frame = await FrameCodec.ReadFrameAsync(pipe, _cts.Token).ConfigureAwait(false);
                if (frame is null) break;
                using var doc = JsonDocument.Parse(frame);
                var root = doc.RootElement.Clone();
                switch (root.GetProperty("type").GetString())
                {
                    case "response":
                        ulong id = root.GetProperty("id").GetUInt64();
                        if (_pending.TryRemove(id, out var tcs)) tcs.TrySetResult(root);
                        break;
                    case "event":
                        if (ServerMessages.ParseEvent(root) is { } ev) EventReceived?.Invoke(ev);
                        break;
                }
            }
        }
        catch (Exception ex) when (ex is IOException or ObjectDisposedException or OperationCanceledException or InvalidDataException or JsonException)
        {
            error = ex is OperationCanceledException or ObjectDisposedException ? null : ex;
        }
        foreach (var kv in _pending)
            if (_pending.TryRemove(kv.Key, out var t)) t.TrySetException(new CoreException("Connection to the Velocity service was lost."));
        if (ReferenceEquals(pipe, _pipe)) Disconnected?.Invoke(error);
    }

    /// <summary>Send a request and return its <c>result</c>. Throws <see cref="CoreException"/> on error.</summary>
    public async Task<JsonElement> CallAsync(string type, object? body = null, CancellationToken ct = default)
    {
        var pipe = _pipe ?? throw new CoreException("Not connected.");
        ulong id = (ulong)Interlocked.Increment(ref _nextId);
        var obj = body is null ? new JsonObject() : JsonSerializer.SerializeToNode(body, Json.Options)!.AsObject();
        obj["id"] = id;
        obj["type"] = type;
        var tcs = new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
        _pending[id] = tcs;
        await _writeLock.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            await FrameCodec.WriteFrameAsync(pipe, Encoding.UTF8.GetBytes(obj.ToJsonString()), ct).ConfigureAwait(false);
        }
        catch (IOException)
        {
            _pending.TryRemove(id, out _);
            throw new CoreException("Connection to the Velocity service was lost.");
        }
        finally
        {
            _writeLock.Release();
        }
        using var reg = ct.Register(() => tcs.TrySetCanceled());
        var resp = await tcs.Task.ConfigureAwait(false);
        if (!resp.GetProperty("ok").GetBoolean())
            throw new CoreException(resp.TryGetProperty("error", out var e) ? e.GetString() ?? "error" : "error");
        return resp.TryGetProperty("result", out var r) ? r : default;
    }

    private async Task<T> CallAsync<T>(string type, object? body = null, CancellationToken ct = default) =>
        (await CallAsync(type, body, ct).ConfigureAwait(false)).Deserialize<T>(Json.Options)!;

    public Task SubscribeAsync() => CallAsync("subscribe");
    public Task<List<DownloadInfo>> ListAsync() => CallAsync<List<DownloadInfo>>("list");
    public Task<DownloadDetail> DetailAsync(long id) => CallAsync<DownloadDetail>("detail", new { download_id = id });
    public Task<DownloadInfo> AddAsync(AddRequest req) => CallAsync<DownloadInfo>("add", req);
    public Task<MediaInfo> MediaProbeAsync(AddRequest req) => CallAsync<MediaInfo>("media_probe", new { add = req });
    public Task<UrlInfo> ProbeUrlAsync(AddRequest req) => CallAsync<UrlInfo>("probe_url", new { add = req });
    public Task SetDescriptionAsync(long id, string description) => CallAsync("set_description", new { download_id = id, description });
    public Task SetAfterAsync(long id, AfterDownload after) => CallAsync("set_after", new { download_id = id, after });
    public Task<List<string>> DialupEntriesAsync() => CallAsync<List<string>>("dialup_entries");
    public Task PauseAsync(IEnumerable<long> ids) => CallAsync("pause", new { ids = ids.ToArray() });
    public Task ResumeAsync(IEnumerable<long> ids) => CallAsync("resume", new { ids = ids.ToArray() });
    public Task PauseAllAsync() => CallAsync("pause_all");
    public Task ResumeAllAsync() => CallAsync("resume_all");
    public Task RemoveAsync(IEnumerable<long> ids, bool deleteFiles, bool permanent = false) =>
        CallAsync("remove", new { ids = ids.ToArray(), delete_files = deleteFiles, permanent });
    public Task RestartAsync(long id) => CallAsync("restart", new { download_id = id });
    public Task RefreshUrlAsync(long id, string url) => CallAsync("refresh_url", new { download_id = id, url });
    /// <summary>Wait for the browser to download this file again and take its address; null = stop waiting.</summary>
    public Task CaptureRefreshAsync(long? id) => CallAsync("capture_refresh", new { download_id = id });
    /// <summary>Let the user confirm this download in the main window.</summary>
    public Task AskToAddAsync(AddRequest req) => CallAsync("browser_add", new { add = req, ask = true });
    public Task GrabberSignInAsync(long id, IEnumerable<SiteCookie> cookies) => CallAsync("grabber_sign_in", new { project_id = id, cookies = cookies.ToArray() });
    public Task<DownloadInfo> MoveDownloadAsync(long id, string? destDir, string? fileName) =>
        CallAsync<DownloadInfo>("move_download", new { download_id = id, dest_dir = destDir, file_name = fileName });
    public Task<Settings> GetSettingsAsync() => CallAsync<Settings>("get_settings");
    public Task<Settings> SetSettingsAsync(Settings s) => CallAsync<Settings>("set_settings", new { settings = s });
    public Task ShowUiAsync() => CallAsync("show_ui");
    public Task SetSpeedLimitAsync(long id, ulong? bytesPerSec) => CallAsync("set_speed_limit", new { download_id = id, bytes_per_sec = bytesPerSec });
    /// <summary>Store a proxy ("proxy") or site ("site", key = host) password in Credential Manager; empty password deletes.</summary>
    public Task SetSecretAsync(string kind, string key, string username, string password) =>
        CallAsync("set_secret", new { kind, key, username, password });
    public Task<List<string>> ListSecretsAsync() => CallAsync<List<string>>("list_secrets");
    public Task StartQueueAsync(string queueId) => CallAsync("start_queue", new { queue_id = queueId });
    public Task StopQueueAsync(string queueId) => CallAsync("stop_queue", new { queue_id = queueId });
    public Task MoveToQueueAsync(IEnumerable<long> ids, string queueId) => CallAsync("move_to_queue", new { ids = ids.ToArray(), queue_id = queueId });
    /// <summary>Put <paramref name="ids"/> before <paramref name="before"/> (null = end of the queue).</summary>
    public Task ReorderAsync(IEnumerable<long> ids, long? before) => CallAsync("reorder", new { ids = ids.ToArray(), before });
    public Task<List<QueueStatus>> QueueStatusAsync() => CallAsync<List<QueueStatus>>("queue_status");
    public Task<List<PendingAdd>> TakePendingAddsAsync() => CallAsync<List<PendingAdd>>("take_pending_adds");
    public Task<List<GrabberProjectInfo>> GrabberListAsync() => CallAsync<List<GrabberProjectInfo>>("grabber_list");
    public Task<GrabberProject> GrabberSaveAsync(GrabberProject p) => CallAsync<GrabberProject>("grabber_save", new { project = p });
    public Task GrabberDeleteAsync(long id) => CallAsync("grabber_delete", new { project_id = id });
    public Task GrabberStartAsync(long id, bool downloadAll) => CallAsync("grabber_start", new { project_id = id, download_all = downloadAll });
    public Task GrabberStopAsync(long id) => CallAsync("grabber_stop", new { project_id = id });
    public Task<GrabberResults> GrabberResultsAsync(long id) => CallAsync<GrabberResults>("grabber_results", new { project_id = id });
    public Task<uint> GrabberDownloadAsync(long id, IEnumerable<string> urls) => CallAsync<uint>("grabber_download", new { project_id = id, urls = urls.ToArray() });
    public Task<UpdateStatus> UpdateStatusAsync() => CallAsync<UpdateStatus>("update_status");
    public Task<YtdlpStatus> YtdlpStatusAsync() => CallAsync<YtdlpStatus>("ytdlp_status");
    public Task<YtdlpStatus> YtdlpUpdateAsync() => CallAsync<YtdlpStatus>("ytdlp_update");
    public Task<UpdateStatus> UpdateCheckAsync() => CallAsync<UpdateStatus>("update_check");
    public Task<UpdateStatus> UpdateDownloadAsync() => CallAsync<UpdateStatus>("update_download");
    /// <summary>Starts the verified installer; vdmcore exits afterwards.</summary>
    public Task UpdateInstallAsync() => CallAsync("update_install");
    public Task ShutdownAsync() => CallAsync("shutdown");

    public async ValueTask DisposeAsync()
    {
        _cts.Cancel();
        if (_pipe is not null) await _pipe.DisposeAsync().ConfigureAwait(false);
        if (_reader is not null) { try { await _reader.ConfigureAwait(false); } catch { } }
        _cts.Dispose();
    }
}
