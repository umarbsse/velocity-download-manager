using System.Collections.ObjectModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Threading;
using Velocity.Core;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>The window of one download: status, speed limiter, options on completion, connections.</summary>
public partial class ProgressWindow : Window
{
    public sealed record PartRow(int N, string Done, string Info)
    {
        public override string ToString() => $"{N} {Done} {Info}";
    }

    private DownloadInfo _info;
    private readonly LiveValues _live = new();
    private readonly DispatcherTimer _timer = new() { Interval = TimeSpan.FromSeconds(1) };
    private readonly ObservableCollection<PartRow> _parts = [];
    private readonly UiState _ui = UiState.Current;
    // Controls report changes while the window is being built: ignored until FillAfter is done.
    private bool _loading, _filling = true;

    public ProgressWindow(DownloadInfo info)
    {
        InitializeComponent();
        _info = info;
        SetLive();
        Icon = CaptionIcon.Source = SmallIcons.App;
        Parts.ItemsSource = _parts;
        if (_ui.HideLimiterTab) Tabs.Items.Remove(LimiterTab);
        if (_ui.HideCompletionTab) Tabs.Items.Remove(CompletionTab);
        ShowDetails(!_ui.HideDetails);
        FillLimit();
        FillAfter();
        _timer.Tick += async (_, _) => await LoadDetail();
        Loaded += async (_, _) => { Render(); await LoadDetail(); _timer.Start(); };
        Closed += (_, _) => { _timer.Stop(); _tray?.Dispose(); };
    }

    // -- title bar and tray --------------------------------------------------------

    [DllImport("user32.dll")]
    private static extern IntPtr GetSystemMenu(IntPtr window, bool revert);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern bool AppendMenuW(IntPtr menu, uint flags, IntPtr id, string text);

    private const int SysCommand = 0x112, TrayCommand = 0x1000;
    private DownloadTray? _tray;

    protected override void OnSourceInitialized(EventArgs e)
    {
        base.OnSourceInitialized(e);
        // Also in the window menu (Alt+Space), for the keyboard.
        var handle = new WindowInteropHelper(this).Handle;
        AppendMenuW(GetSystemMenu(handle, false), 0, TrayCommand, Loc.T("Prog_MinToTray"));
        HwndSource.FromHwnd(handle)?.AddHook(OnMessage);
        InvalidateMeasure();
    }

    private IntPtr OnMessage(IntPtr window, int message, IntPtr w, IntPtr l, ref bool handled)
    {
        if (message == SysCommand && ((int)w & 0xFFF0) == TrayCommand) { handled = true; ToTray(); }
        return IntPtr.Zero;
    }

    private void OnMinimizeButton(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;
    private void OnCloseButton(object sender, RoutedEventArgs e) => Close();
    private void OnTrayButton(object sender, RoutedEventArgs e) => ToTray();

    /// <summary>Hide the window; the download goes on and an icon near the clock shows how far it is.</summary>
    private void ToTray()
    {
        if (_tray is not null) return;
        var tray = new DownloadTray(TrayTip(), LeaveTray, TrayMenu);
        if (!tray.Shown) { tray.Dispose(); WindowState = WindowState.Minimized; return; }
        _tray = tray;
        Hide();
    }

    /// <summary>Show the window again if it was minimized to the tray.</summary>
    public void LeaveTray()
    {
        if (_tray is null) return;
        _tray.Dispose();
        _tray = null;
        Show();
        WindowState = WindowState.Normal;
        Activate();
    }

    private string TrayTip() => $"{Title}\n{StatusText.Text}" + (_info.Status == DownloadStatus.Downloading ? $"  {SpeedText.Text}" : "");

    private ContextMenu TrayMenu()
    {
        var menu = new ContextMenu();
        void Add(object text, RoutedEventHandler click, bool bold = false)
        {
            var item = new MenuItem { Header = text, FontWeight = bold ? FontWeights.Bold : FontWeights.Normal };
            item.Click += click;
            menu.Items.Add(item);
        }
        Add(Loc.T("Prog_TrayOpen"), (_, _) => LeaveTray(), true);
        Add(PauseButton.Content, (s, e) => { if (_info.Status == DownloadStatus.Downloading && !_info.Resumable) LeaveTray(); OnPauseResume(s, e); });
        Add(CancelButton.Content, OnCancel);
        return menu;
    }

    private void SetLive() => _live.Set(_info.Status == DownloadStatus.Downloading, _info.Speed, _info.Downloaded);

    /// <summary>Moves the shown numbers on between two reports.</summary>
    public void Advance(TimeSpan passed)
    {
        if (_info.Status == DownloadStatus.Downloading && _live.Advance(passed)) Render();
    }

    public void OnProgress(ProgressEvent p)
    {
        var item = p.Items.FirstOrDefault(i => i.Id == _info.Id);
        if (item is null) return;
        _info.Status = DownloadStatus.Downloading;
        if (item.FileName is { Length: > 0 } name) _info.FileName = name;
        _info.Downloaded = item.Downloaded;
        _info.Total = item.Total ?? _info.Total;
        _info.Speed = item.Speed;
        _info.Connections = item.Connections;
        SetLive();
        Graph.Add(_live.Speed);
        Render();
    }

    public void OnChanged(DownloadInfo d)
    {
        _info = d;
        SetLive();
        if (d.Status != DownloadStatus.Downloading) Graph.Add(0);
        Render();
        if (_tray is not null)
        {
            // Finished: nothing left to watch. Failed: the user should see why.
            if (d.Status == DownloadStatus.Completed) { Close(); return; }
            if (d.Status == DownloadStatus.Failed) LeaveTray();
        }
        _ = LoadDetail();
    }

    private async Task LoadDetail()
    {
        if (_loading) return;
        _loading = true;
        try
        {
            var d = await App.Client.DetailAsync(_info.Id);
            _info = d.Info;
            SetLive();
            Render();
            Segments.Update(d.Segments, d.Info.Total);
            // One row per connection, numbered up to the maximum.
            int rows = Math.Max(Math.Max(d.Segments.Count, (int)d.Info.MaxConnections), 8);
            for (int i = 0; i < rows; i++)
            {
                var seg = i < d.Segments.Count ? d.Segments[i] : null;
                bool whole = seg?.End is { } end && seg.Pos >= end;
                string state = seg is null ? "" : Loc.T(whole ? "Prog_PartDone" : seg.Active && d.Info.Status == DownloadStatus.Downloading ? "Prog_PartReceiving" : "Prog_PartDisconnected");
                var row = new PartRow(i + 1, seg is null ? "" : Fmt.Bytes(seg.Pos - seg.Start, 3), state);
                if (i >= _parts.Count) _parts.Add(row);
                else if (_parts[i] != row) _parts[i] = row;
            }
            while (_parts.Count > rows) _parts.RemoveAt(_parts.Count - 1);
            _timer.Interval = TimeSpan.FromSeconds(d.Info.Status == DownloadStatus.Downloading ? 0.5 : 5);
        }
        catch (CoreException) { }
        finally { _loading = false; }
    }

    private void Render()
    {
        var item = new DownloadItem(_info, _live);
        Title = (item.IsUnfinished && _info.Total is > 0 ? $"{Math.Floor(item.Progress):0}% " : "") + item.Name;
        UrlText.Text = _info.Url;
        UrlText.ToolTip = _info.Url;
        Bar.Value = item.Progress;
        Bar.IsIndeterminate = item.IsRunning && _info.Total is null;
        StatusText.Text = item.IsRunning ? Loc.T("Prog_Receiving") : item.StatusText;
        StatusText.ToolTip = item.StatusText;
        SizeText.Text = _info.Total is { } t ? Fmt.Bytes(t, 3) : Loc.T("Common_Unknown");
        DoneText.Text = Fmt.Bytes(item.Downloaded, 3) + (_info.Total is > 0 ? $"  ( {item.Progress:0.00} % )" : "");
        SpeedText.Text = LimiterSpeed.Text = Loc.F("Fmt_PerSecond", Fmt.Bytes(item.Speed, 3));
        EtaText.Text = item.EtaText;
        ResumeText.Text = Loc.T(_info.Resumable ? "Progress_ResumeYes" : _info.Total is null && !item.IsComplete ? "Common_Unknown" : "Progress_ResumeNo");
        FolderText.Text = _info.FinalPath ?? Path.Combine(_info.DestDir, item.Name);
        FolderText.ToolTip = FolderText.Text;
        PauseButton.Content = Loc.T(item.IsComplete ? "Progress_Open" : item.CanPause ? "Progress_Pause" : "Prog_Start");
        CancelButton.Content = Loc.T(item.IsComplete ? "Common_Close" : "Common_Cancel");
        _tray?.SetTip(TrayTip());
    }

    // -- details ---------------------------------------------------------------

    private void ShowDetails(bool show)
    {
        Details.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        DetailsButton.Content = Loc.T(show ? "Prog_HideDetails" : "Prog_ShowDetails");
    }

    private void OnToggleDetails(object sender, RoutedEventArgs e)
    {
        _ui.HideDetails = Details.Visibility == Visibility.Visible;
        ShowDetails(!_ui.HideDetails);
    }

    private void OnHideTab(object sender, RoutedEventArgs e)
    {
        bool limiter = sender == HideLimiter;
        if (limiter) _ui.HideLimiterTab = true; else _ui.HideCompletionTab = true;
        Tabs.SelectedIndex = 0;
        Tabs.Items.Remove(limiter ? LimiterTab : CompletionTab);
        _ui.Save();
    }

    // -- speed limiter ----------------------------------------------------------

    private void FillLimit()
    {
        LimitBox.IsChecked = _info.SpeedLimit is > 0;
        if (_info.SpeedLimit is { } b && b > 0) LimitValue.Text = Math.Max(1, b / 1024).ToString();
    }

    private void OnLimitKey(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter) { e.Handled = true; OnLimitChanged(sender, e); }
    }

    private async void OnLimitChanged(object sender, RoutedEventArgs e)
    {
        ulong? limit = null;
        if (LimitBox.IsChecked == true)
        {
            if (!ulong.TryParse(LimitValue.Text.Trim(), out ulong kb) || kb is 0 or > uint.MaxValue)
            {
                LimitBox.IsChecked = false;
                MessageBox.Show(this, Loc.T("Progress_LimitInvalid"), Title, MessageBoxButton.OK, MessageBoxImage.Warning);
                return;
            }
            limit = kb * 1024;
        }
        if (limit == (_info.SpeedLimit is > 0 ? _info.SpeedLimit : null)) return;
        _info.SpeedLimit = limit;
        await Call(() => App.Client.SetSpeedLimitAsync(_info.Id, limit));
    }

    // -- options on completion ----------------------------------------------------

    private void FillAfter()
    {
        _filling = true;
        var a = _info.After;
        ShowDialogBox.IsChecked = !a.HideDialog;
        HangupBox.IsChecked = a.Actions.Any(x => x.Kind == "hangup");
        ExitBox.IsChecked = a.Actions.Any(x => x.Kind == "exit");
        var power = a.Actions.FirstOrDefault(x => x.Kind is "shutdown" or "sleep" or "hibernate");
        PowerBox.IsChecked = power is not null;
        PowerKind.SelectedItem = PowerKind.Items.Cast<ComboBoxItem>().FirstOrDefault(i => (string)i.Tag == power?.Kind) ?? PowerKind.Items[0];
        ForceBox.IsChecked = power?.Args.Contains("force") == true;
        _filling = false;
        EnableAfter();
    }

    private void EnableAfter()
    {
        bool on = ShowDialogBox.IsChecked != true;
        AfterPanel.IsEnabled = on;
        AfterHint.Visibility = on ? Visibility.Collapsed : Visibility.Visible;
        ForceBox.IsEnabled = on && PowerBox.IsChecked == true && (PowerKind.SelectedItem as ComboBoxItem)?.Tag is "shutdown";
    }

    private async void OnAfterChanged(object sender, RoutedEventArgs e)
    {
        if (_filling || ForceBox is null || HangupBox is null) return;
        EnableAfter();
        var after = new AfterDownload { HideDialog = ShowDialogBox.IsChecked != true };
        if (HangupBox.IsChecked == true) after.Actions.Add(new AfterAction { Kind = "hangup" });
        // Exit comes last: the computer action must still be reached.
        if (PowerBox.IsChecked == true)
            after.Actions.Add(new AfterAction { Kind = (string)((ComboBoxItem)PowerKind.SelectedItem).Tag, Args = ForceBox.IsChecked == true && ForceBox.IsEnabled ? ["force"] : [] });
        if (ExitBox.IsChecked == true) after.Actions.Add(new AfterAction { Kind = "exit" });
        await Call(() => App.Client.SetAfterAsync(_info.Id, after));
    }

    // -- buttons ----------------------------------------------------------------

    private async Task Call(Func<Task> action)
    {
        try { await action(); }
        catch (CoreException ex) { if (IsLoaded) MessageBox.Show(this, ex.Message, Title, MessageBoxButton.OK, MessageBoxImage.Error); }
    }

    private async void OnPauseResume(object sender, RoutedEventArgs e)
    {
        if (_info.Status == DownloadStatus.Completed)
        {
            if (_info.FinalPath is { } p) Shell.Open(this, p);
            Close();
            return;
        }
        bool pause = _info.Status is DownloadStatus.Downloading or DownloadStatus.Queued;
        if (pause && _info.Status == DownloadStatus.Downloading && !_info.Resumable && _info.Total is not null
            && MessageBox.Show(this, Loc.T("Prog_NoResumeQuestion"), Title, MessageBoxButton.YesNo, MessageBoxImage.Warning, MessageBoxResult.No) != MessageBoxResult.Yes) return;
        await Call(() => pause ? App.Client.PauseAsync([_info.Id]) : App.Client.ResumeAsync([_info.Id]));
        if (pause) await ForgetLimit();
    }

    private async Task ForgetLimit()
    {
        if (RememberBox.IsChecked == true || _info.SpeedLimit is not > 0 || _info.Status == DownloadStatus.Completed) return;
        _info.SpeedLimit = null;
        LimitBox.IsChecked = false;
        await Call(() => App.Client.SetSpeedLimitAsync(_info.Id, null));
    }

    /// <summary>Cancel stops the download and closes the window; the download stays in the list.</summary>
    private async void OnCancel(object sender, RoutedEventArgs e)
    {
        if (_info.Status is DownloadStatus.Downloading or DownloadStatus.Queued) await Call(() => App.Client.PauseAsync([_info.Id]));
        await ForgetLimit();
        Close();
    }
}
