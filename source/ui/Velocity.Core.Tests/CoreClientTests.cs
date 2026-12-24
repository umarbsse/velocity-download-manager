using System.Diagnostics;
using System.Threading.Channels;
using Velocity.Core.Ipc;

namespace Velocity.Core.Tests;

/// <summary>
/// End-to-end: the C# client drives a real, isolated vdmcore.exe, which
/// downloads from a real vdm-testserver.exe.
/// </summary>
public sealed class CoreClientTests : IAsyncLifetime
{
    private readonly string _data = Path.Combine(Path.GetTempPath(), "vdm-cs-" + Guid.NewGuid().ToString("N"));
    private readonly string _pipe = "vdm-cs-test-" + Guid.NewGuid().ToString("N");
    private Process? _server;
    private int _port;
    private CoreClient? _client;
    private readonly Channel<CoreEvent> _events = Channel.CreateUnbounded<CoreEvent>();

    public async Task InitializeAsync()
    {
        Directory.CreateDirectory(_data);
        _port = Random.Shared.Next(20000, 60000);
        _server = Process.Start(new ProcessStartInfo(RepoPaths.RustBin("vdm-testserver"), $"--addr 127.0.0.1:{_port}")
        { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true })!;
        await Task.Delay(300);

        Environment.SetEnvironmentVariable("VDM_DATA_DIR", _data);
        Environment.SetEnvironmentVariable("VDM_PIPE_NAME", _pipe);
        Environment.SetEnvironmentVariable("VDM_NO_TRAY", "1");
        _client = new CoreClient(new CoreClientOptions
        {
            PipeName = _pipe,
            DataDir = _data,
            CoreExePath = RepoPaths.RustBin("vdmcore"), // started by the client, inheriting the env above
            ClientName = "test",
        });
        _client.EventReceived += e => _events.Writer.TryWrite(e);
        await _client.ConnectAsync();
        await _client.SubscribeAsync();
    }

    public async Task DisposeAsync()
    {
        try
        {
            if (_client is not null)
            {
                try { await _client.ShutdownAsync().WaitAsync(TimeSpan.FromSeconds(10)); } catch (Exception) { }
                var core = _client.StartedProcess;
                await _client.DisposeAsync();
                if (core is not null && !core.WaitForExit(10_000))
                {
                    core.Kill();
                    Assert.Fail("vdmcore did not exit after shutdown");
                }
            }
        }
        finally
        {
            try { _server?.Kill(); } catch { }
            await Task.Delay(300);
            try { Directory.Delete(_data, true); } catch { }
        }
    }

    private async Task<T> WaitFor<T>(Func<T, bool> pred, int seconds = 20) where T : CoreEvent
    {
        using var cts = new CancellationTokenSource(TimeSpan.FromSeconds(seconds));
        while (true)
        {
            var e = await _events.Reader.ReadAsync(cts.Token);
            if (e is T t && pred(t)) return t;
        }
    }

    [Fact]
    public async Task Downloads_a_file_with_live_progress_events()
    {
        Assert.NotNull(_client!.ServerVersion);
        var dest = Path.Combine(_data, "out");
        var info = await _client.AddAsync(new AddRequest
        {
            Url = $"http://127.0.0.1:{_port}/file/2000000?seed=5&rate=1000000&name=clip.mp4",
            DestDir = dest,
            Connections = 4,
        });
        Assert.True(info.Id > 0);

        await WaitFor<ProgressEvent>(p => p.Items.Any(i => i.Id == info.Id));
        var done = await WaitFor<ChangedEvent>(c => c.Download.Id == info.Id && c.Download.Status == DownloadStatus.Completed);
        Assert.Equal("Video", done.Download.Category);
        Assert.Equal(2_000_000L, new FileInfo(done.Download.FinalPath!).Length);

        var list = await _client.ListAsync();
        Assert.Contains(list, d => d.Id == info.Id && d.Status == DownloadStatus.Completed);
        var detail = await _client.DetailAsync(info.Id);
        Assert.Equal(2_000_000UL, detail.Info.Downloaded);
    }

    [Fact]
    public async Task Pause_resume_remove_and_settings()
    {
        var dest = Path.Combine(_data, "out2");
        var info = await _client!.AddAsync(new AddRequest
        {
            Url = $"http://127.0.0.1:{_port}/file/3000000?seed=6&rate=300000",
            DestDir = dest,
            Connections = 2,
        });
        await WaitFor<ChangedEvent>(c => c.Download.Id == info.Id && c.Download.Status == DownloadStatus.Downloading);
        await Task.Delay(700);
        await _client.PauseAsync([info.Id]);
        var paused = await WaitFor<ChangedEvent>(c => c.Download.Id == info.Id && c.Download.Status == DownloadStatus.Paused);
        Assert.True(paused.Download.Downloaded > 0);

        await _client.RemoveAsync([info.Id], deleteFiles: true);
        await WaitFor<RemovedEvent>(r => r.Ids.Contains(info.Id));
        Assert.DoesNotContain(await _client.ListAsync(), d => d.Id == info.Id);

        var s = await _client.GetSettingsAsync();
        s.MaxParallel = 3;
        s.Theme = "dark";
        var saved = await _client.SetSettingsAsync(s);
        Assert.Equal(3u, saved.MaxParallel);
        await WaitFor<SettingsChangedEvent>(e => e.Settings.Theme == "dark");
    }

    [Fact]
    public async Task Command_line_downloads_ask_or_start_at_once()
    {
        string url = $"http://127.0.0.1:{_port}/file/1000?seed=9&name=cli.zip";
        // From a link: parked for the user, even with the confirmation turned off.
        var s = await _client!.GetSettingsAsync();
        s.Browser.ConfirmDialog = false;
        await _client.SetSettingsAsync(s);
        var link = CommandLine.Parse(["vdm:" + url], _data);
        Assert.True(link.NeedsWindow);
        await _client.AskToAddAsync(link.ToRequest()!);
        Assert.Equal(url, Assert.Single(await _client.TakePendingAddsAsync()).Add.Url);
        Assert.Empty(await _client.ListAsync());

        // /a: added to the queue, not started, with what to do when done.
        var added = await _client.AddAsync(CommandLine.Parse(["/d", url, "/p", _data, "/f", "mine.zip", "/a", "/n", "/h"], _data).ToRequest()!);
        Assert.Equal(DownloadStatus.Paused, added.Status);
        Assert.Equal("hangup", Assert.Single(added.After.Actions).Kind);
        Assert.True(added.After.HideDialog);

        // /n: at once, to the given folder and name.
        var run = await _client.AddAsync(CommandLine.Parse(["/d", url, "/p", _data, "/f", "now.zip", "/n"], _data).ToRequest()!);
        var done = await WaitFor<ChangedEvent>(c => c.Download.Id == run.Id && c.Download.Status == DownloadStatus.Completed);
        Assert.Equal(Path.Combine(_data, "now.zip"), done.Download.FinalPath);
    }

    [Fact]
    public async Task Grabber_sign_in_and_refresh_wait()
    {
        long id = (await _client!.GrabberSaveAsync(new GrabberProject { Name = "x", StartUrl = $"http://127.0.0.1:{_port}/static/" })).Id;
        await _client.GrabberSignInAsync(id, [new SiteCookie { Name = "sid", Value = "1", Domain = "127.0.0.1" }]);
        Assert.True(Assert.Single(await _client.GrabberListAsync()).SignedIn);
        await _client.GrabberSignInAsync(id, []);
        Assert.False(Assert.Single(await _client.GrabberListAsync()).SignedIn);
        await _client.CaptureRefreshAsync(null);
        await Assert.ThrowsAsync<CoreException>(() => _client.CaptureRefreshAsync(999_999));
    }

    [Fact]
    public async Task Errors_come_back_as_exceptions()
    {
        var ex = await Assert.ThrowsAsync<CoreException>(() => _client!.AddAsync(new AddRequest { Url = "file:///C:/x" }));
        Assert.Contains("http", ex.Message);
        await Assert.ThrowsAsync<CoreException>(() => _client!.DetailAsync(999_999));
    }
}
