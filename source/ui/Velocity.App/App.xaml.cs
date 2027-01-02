using System.IO;
using System.Security.Principal;
using System.Windows;
using Velocity.Core.Ipc;

namespace Velocity.App;

public partial class App : Application
{
    private Mutex? _singleInstance;

    public static CoreClient Client { get; private set; } = null!;
    public static Settings Settings { get; set; } = new();

    protected override async void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        Loc.Init(null);
        AccessibleNames.Register();
        string sid = WindowsIdentity.GetCurrent().User?.Value ?? "user";
        // One window per service: a test copy with its own pipe runs beside the installed one.
        string pipe = Environment.GetEnvironmentVariable("VDM_PIPE_NAME") is { Length: > 0 } own ? "-" + own.Replace('\\', '_') : "";
        _singleInstance = new Mutex(true, $@"Local\VelocityUI-{sid}{pipe}", out bool first);
        Client = new CoreClient();
        try
        {
            await Client.ConnectAsync();
        }
        catch (Exception ex) when (ex is CoreException or IOException or UnauthorizedAccessException)
        {
            MessageBox.Show(Loc.F("App_CannotConnect", ex.Message), Loc.T("App_Name"),
                MessageBoxButton.OK, MessageBoxImage.Error);
            Shutdown(1);
            return;
        }
        var cmd = Velocity.Core.CommandLine.Parse(e.Args, Environment.CurrentDirectory);
        if (cmd.Error is { } wrong)
        {
            if (!cmd.Silent) MessageBox.Show(Loc.F("Cli_Usage", wrong), Loc.T("App_Name"), MessageBoxButton.OK, MessageBoxImage.Warning);
            Shutdown(2);
            return;
        }
        if (!cmd.NeedsWindow && !cmd.IsEmpty)
        {
            // Everything was said on the command line: no window.
            int code = 0;
            try { await RunCommandLine(cmd); }
            catch (CoreException ex)
            {
                code = 1;
                if (!cmd.Silent) MessageBox.Show(ex.Message, Loc.T("App_Name"), MessageBoxButton.OK, MessageBoxImage.Error);
            }
            Shutdown(code);
            return;
        }
        if (!first && cmd.NeedsWindow)
        {
            // The open window asks about the download.
            try { await RunCommandLine(cmd); } catch (CoreException) { }
            Shutdown(0);
            return;
        }
        if (!first && cmd.Background)
        {
            // A Velocity that is just ending may have missed what vdmcore started this one for.
            try { first = _singleInstance.WaitOne(3000); }
            catch (AbandonedMutexException) { first = true; }
            if (!first) { Shutdown(0); return; }
        }
        if (!first)
        {
            // Another window is open: bring it to the front and exit.
            try { await Client.ShowUiAsync(); } catch (CoreException) { }
            Shutdown(0);
            return;
        }
        try
        {
            Settings = await Client.GetSettingsAsync();
        }
        catch (CoreException) { }
        if (Settings.Language.Length > 0) Loc.Init(Settings.Language);
        Loc.ApplyFlowDirection();
        TextScale.Init();
        Theme.Init();
        Theme.Apply(Settings.Theme);
        var w = new MainWindow();
        MainWindow = w;
        // Started for a question or a queue: the main window exists, but stays out of sight.
        bool hidden = cmd.Background || cmd.NeedsWindow;
        if (hidden) new System.Windows.Interop.WindowInteropHelper(w).EnsureHandle();
        else w.Show();
        StartSnapshotsIfRequested();
        await w.InitializeAsync();
        if (!cmd.IsEmpty) try { await RunCommandLine(cmd); } catch (CoreException ex) { MessageBox.Show(w, ex.Message, w.Title, MessageBoxButton.OK, MessageBoxImage.Error); }
        if (hidden) w.StartedHidden();
    }

    /// <summary>Do what the command line says (<see cref="Velocity.Core.CommandLine"/>).</summary>
    private static async Task RunCommandLine(Velocity.Core.CommandLine cmd)
    {
        if (cmd.ToRequest() is { } add)
        {
            if (cmd.NeedsWindow) await Client.AskToAddAsync(add);
            else await Client.AddAsync(add);
        }
        if (!cmd.StartQueue) return;
        // Files added with /a wait as paused downloads.
        var waiting = (await Client.ListAsync()).Where(d => d.QueueId == QueueConfig.Main && d.Status == DownloadStatus.Paused).Select(d => d.Id).ToList();
        if (waiting.Count > 0) await Client.ResumeAsync(waiting);
        await Client.StartQueueAsync(QueueConfig.Main);
    }

    /// <summary>
    /// Developer aid for automated UI checks: when VDM_UI_SNAPSHOT_DIR is set, every
    /// open window is rendered to "&lt;title&gt;.png" in that folder every 2 seconds.
    /// </summary>
    private void StartSnapshotsIfRequested()
    {
        string? dir = Environment.GetEnvironmentVariable("VDM_UI_SNAPSHOT_DIR");
        if (string.IsNullOrEmpty(dir)) return;
        Directory.CreateDirectory(dir);
        var timer = new System.Windows.Threading.DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
        timer.Tick += (_, _) =>
        {
            foreach (Window win in Windows)
            {
                if (win.Content is not FrameworkElement root || root.ActualWidth < 1) continue;
                try
                {
                    var dpi = System.Windows.Media.VisualTreeHelper.GetDpi(win);
                    var dv = new System.Windows.Media.DrawingVisual();
                    using (var dc = dv.RenderOpen())
                    {
                        var bounds = new Rect(0, 0, root.ActualWidth, root.ActualHeight);
                        var bg = win.Background is System.Windows.Media.SolidColorBrush { Color.A: 255 } b ? b
                            : (System.Windows.Media.Brush)(TryFindResource(SystemColors.WindowBrushKey) ?? System.Windows.Media.Brushes.White);
                        dc.DrawRectangle(bg, null, bounds);
                        // Right-to-left windows are drawn mirrored by a VisualBrush; flip back.
                        if (win.FlowDirection == FlowDirection.RightToLeft)
                            dc.PushTransform(new System.Windows.Media.MatrixTransform(-1, 0, 0, 1, root.ActualWidth, 0));
                        dc.DrawRectangle(new System.Windows.Media.VisualBrush(root), null, bounds);
                    }
                    var rtb = new System.Windows.Media.Imaging.RenderTargetBitmap(
                        (int)(root.ActualWidth * dpi.DpiScaleX), (int)(root.ActualHeight * dpi.DpiScaleY),
                        dpi.PixelsPerInchX, dpi.PixelsPerInchY, System.Windows.Media.PixelFormats.Pbgra32);
                    rtb.Render(dv);
                    var enc = new System.Windows.Media.Imaging.PngBitmapEncoder();
                    enc.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(rtb));
                    string name = string.Concat(win.Title.Split(Path.GetInvalidFileNameChars())).Trim();
                    using var fs = File.Create(Path.Combine(dir, (name.Length > 0 ? name : "window") + ".png"));
                    enc.Save(fs);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidOperationException) { }
            }
        };
        timer.Start();
    }

    protected override void OnExit(ExitEventArgs e)
    {
        try { Client?.DisposeAsync().AsTask().Wait(1000); } catch { }
        _singleInstance?.Dispose();
        base.OnExit(e);
    }
}
