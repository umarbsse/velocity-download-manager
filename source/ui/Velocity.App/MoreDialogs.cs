using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>View → Font: font and size of the whole program.</summary>
public sealed class FontWindow : Window
{
    public FontWindow()
    {
        var ui = UiState.Current;
        Ui.Dialog(this, Loc.T("Font_Title"), 380);
        AutomationProperties.SetAutomationId(this, "FontWindow");
        string normal = Loc.T("Font_Default");
        var font = new ComboBox { IsTextSearchEnabled = true };
        AutomationProperties.SetAutomationId(font, "FontName");
        font.Items.Add(normal);
        foreach (var f in Fonts.SystemFontFamilies.Select(f => f.Source).Distinct().Order(StringComparer.CurrentCultureIgnoreCase)) font.Items.Add(f);
        font.SelectedItem = ui.FontName.Length > 0 && font.Items.Contains(ui.FontName) ? ui.FontName : normal;
        var size = new ComboBox { Width = 90, HorizontalAlignment = HorizontalAlignment.Left };
        AutomationProperties.SetAutomationId(size, "FontSize");
        size.Items.Add(normal);
        foreach (var n in new double[] { 7, 8, 9, 10, 11, 12, 14, 16, 18, 20 }) size.Items.Add(n);
        size.SelectedItem = ui.FontSize > 0 && size.Items.Contains(ui.FontSize) ? ui.FontSize : normal;
        var sample = new TextBlock { Text = Loc.T("Main_VelocityDownloadManager") + " 0123456789", Margin = new Thickness(8), TextWrapping = TextWrapping.Wrap };
        void Show()
        {
            if (font.SelectedItem is string f && f != normal) sample.FontFamily = new FontFamily(f + ", Tahoma, Segoe UI"); else sample.ClearValue(TextBlock.FontFamilyProperty);
            if (size.SelectedItem is double pt) sample.FontSize = pt * 96 / 72 * TextScale.Factor; else sample.ClearValue(TextBlock.FontSizeProperty);
        }
        font.SelectionChanged += (_, _) => Show();
        size.SelectionChanged += (_, _) => Show();
        Show();
        var frame = new Border { Child = sample, BorderThickness = new Thickness(1), MinHeight = 48, Margin = new Thickness(0, 8, 0, 0) };
        frame.SetResourceReference(Border.BorderBrushProperty, "Vdm.Edge");
        var p = new StackPanel { Margin = new Thickness(12) };
        p.Children.Add(Ui.Form(0, ("Font_Name", font), ("Font_Size", size)));
        p.Children.Add(frame);
        p.Children.Add(Ui.Buttons(Ui.Button(Loc.T("Common_OK"), () =>
        {
            ui.FontName = font.SelectedItem is string f && f != normal ? f : "";
            ui.FontSize = size.SelectedItem is double pt ? pt : 0;
            ui.Save();
            Theme.FontChanged();
            DialogResult = true;
        }, isDefault: true), Ui.Button(Loc.T("Common_Cancel"), isCancel: true)));
        Content = p;
    }
}

/// <summary>
/// "Refresh download address": waits for the browser to start this file again
/// (vdmcore then takes over the new address), or takes an address typed here.
/// </summary>
public sealed class RefreshWindow : Window
{
    private readonly DownloadInfo _d;
    private readonly TextBox _url = new();
    private readonly TextBlock _error = new() { Foreground = Brushes.Firebrick, TextWrapping = TextWrapping.Wrap };

    public RefreshWindow(DownloadInfo d)
    {
        _d = d;
        Ui.Dialog(this, Loc.T("Main_RefreshTitle"), 480);
        AutomationProperties.SetAutomationId(this, "RefreshWindow");
        var open = Ui.Button(Loc.T("Refresh_OpenPage"), OpenPage);
        open.HorizontalAlignment = HorizontalAlignment.Left;
        open.Margin = new Thickness(0, 4, 0, 10);
        open.IsEnabled = Page is not null;
        open.ToolTip = Page?.AbsoluteUri;
        AutomationProperties.SetAutomationId(_url, "NewAddress");
        var p = new StackPanel { Margin = new Thickness(12) };
        p.Children.Add(new TextBlock { Text = d.FileName ?? d.Url, FontWeight = FontWeights.Bold, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new Thickness(0, 0, 0, 6) });
        p.Children.Add(Ui.Text(Loc.T("Refresh_Text"), 6));
        p.Children.Add(open);
        p.Children.Add(Ui.Text(Loc.T("Refresh_Tip"), 10));
        p.Children.Add(Ui.Text(Loc.T("Main_RefreshPrompt")));
        p.Children.Add(_url.Named("Main_RefreshTitle"));
        p.Children.Add(_error);
        p.Children.Add(Ui.Buttons(Ui.Button(Loc.T("Common_OK"), Accept, isDefault: true), Ui.Button(Loc.T("Common_Cancel"), isCancel: true)));
        Content = p;
        Loaded += async (_, _) =>
        {
            App.Client.EventReceived += OnEvent;
            // Waiting is only a help: the address can still be typed.
            try { await App.Client.CaptureRefreshAsync(d.Id); } catch (CoreException ex) { _error.Text = ex.Message; }
        };
        Closed += async (_, _) =>
        {
            App.Client.EventReceived -= OnEvent;
            try { await App.Client.CaptureRefreshAsync(null); } catch (CoreException) { }
        };
    }

    private Uri? Page => Uri.TryCreate(_d.Referer, UriKind.Absolute, out var u) && u.Scheme is "http" or "https" ? u : null;

    private void OpenPage()
    {
        if (Page is not { } u) return;
        try { System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(u.AbsoluteUri) { UseShellExecute = true })?.Dispose(); }
        catch (System.ComponentModel.Win32Exception ex) { _error.Text = ex.Message; }
    }

    private void OnEvent(CoreEvent e)
    {
        if (e is ChangedEvent { Download: { } d } && d.Id == _d.Id && d.Url != _d.Url) Dispatcher.BeginInvoke(() => { if (IsLoaded) Close(); });
    }

    private async void Accept()
    {
        string url = _url.Text.Trim();
        if (!Velocity.Core.ListFiles.IsWebAddress(url)) { _error.Text = Loc.T("AddUrl_NeedAddress"); return; }
        try { await App.Client.RefreshUrlAsync(_d.Id, url); Close(); }
        catch (CoreException ex) { _error.Text = ex.Message; }
    }
}

/// <summary>When a grabber project runs by itself, and what happens afterwards.</summary>
public sealed class ScheduleEditor : StackPanel
{
    private static readonly string[] Power = ["shutdown", "sleep", "hibernate"];
    private readonly CheckBox _startAt = Box("Sch_StartAt"), _stopAt = Box("Sch_StopAt"), _run = Box("Sch_OpenFile"), _hangup = Box("Queues_ActHangup"),
        _exit = Box("Queues_ActExit"), _power = Box("Prog_TurnOff");
    private readonly TextBox _start = Time("Queues_StartTime"), _stop = Time("Queues_StopTime"), _program = new TextBox { MinWidth = 300 }.Named("Queues_ProgramToRun");
    private readonly ComboBox _kind = new ComboBox { Width = 110, Margin = new Thickness(8, 0, 0, 0) }.Named("Queues_ActionWhenFinished");
    private readonly CheckBox[] _days = CultureInfo.CurrentCulture.DateTimeFormat.AbbreviatedDayNames.Select(n => new CheckBox { Content = n, Margin = new Thickness(0, 0, 12, 0) }).ToArray();
    private List<string> _args = [];

    private static CheckBox Box(string key) => new() { Content = Loc.T(key), VerticalAlignment = VerticalAlignment.Center };
    private static TextBox Time(string key) => new TextBox { Width = 60, Margin = new Thickness(8, 0, 24, 0), ToolTip = Loc.T("Queues_ErrTime") }.Named(key);

    public ScheduleEditor()
    {
        Margin = new Thickness(10);
        foreach (var k in new[] { "Queues_ActShutdown", "Queues_ActSleep", "Queues_ActHibernate" }) _kind.Items.Add(new ComboBoxItem { Content = Loc.T(k) });
        var browse = Ui.Button(Loc.T("Common_Browse2"), () =>
        {
            var dlg = new Microsoft.Win32.OpenFileDialog { Filter = Loc.T("Queues_ProgramFilter") };
            if (dlg.ShowDialog(Window.GetWindow(this)) == true) { _program.Text = dlg.FileName; _args = []; }
        });
        Row(_startAt, _start, _stopAt, _stop);
        var days = Row([new TextBlock { Text = Loc.T("Sch_Daily") + ":", Margin = new Thickness(0, 0, 12, 0) }, .. _days]);
        days.Margin = new Thickness(18, 3, 0, 8);
        Children.Add(Ui.Text(Loc.T("Grabber_ScheduleNote"), 10));
        Row(_run);
        Row(_program, browse).Margin = new Thickness(18, 3, 0, 3);
        Row(_hangup);
        Row(_power, _kind);
        Row(_exit);
        void Enable()
        {
            _start.IsEnabled = days.IsEnabled = _startAt.IsChecked == true;
            _stop.IsEnabled = _stopAt.IsChecked == true;
            _program.IsEnabled = browse.IsEnabled = _run.IsChecked == true;
            _kind.IsEnabled = _power.IsChecked == true;
        }
        foreach (var b in new[] { _startAt, _stopAt, _run, _power }) { b.Checked += (_, _) => Enable(); b.Unchecked += (_, _) => Enable(); }
        Load(new Schedule(), []);
        Enable();
    }

    private WrapPanel Row(params UIElement[] parts)
    {
        var p = new WrapPanel { Margin = new Thickness(0, 3, 0, 3) };
        foreach (var x in parts) p.Children.Add(x);
        Children.Add(p);
        return p;
    }

    public void Load(Schedule s, List<AfterAction> after)
    {
        _startAt.IsChecked = s.Enabled && s.StartTime.Length > 0;
        _stopAt.IsChecked = s.Enabled && s.StopTime.Length > 0;
        _start.Text = s.StartTime.Length > 0 ? s.StartTime : "23:00";
        _stop.Text = s.StopTime.Length > 0 ? s.StopTime : "07:30";
        for (int d = 0; d < 7; d++) _days[d].IsChecked = s.Days.Count == 0 || s.Days.Contains(d);
        var run = after.FirstOrDefault(a => a.Kind == "run");
        _run.IsChecked = run is not null;
        _program.Text = run?.Program ?? "";
        _args = run?.Args ?? [];
        _hangup.IsChecked = after.Any(a => a.Kind == "hangup");
        _exit.IsChecked = after.Any(a => a.Kind == "exit");
        var power = after.FirstOrDefault(a => Power.Contains(a.Kind));
        _power.IsChecked = power is not null;
        _kind.SelectedIndex = Math.Max(0, Array.IndexOf(Power, power?.Kind));
    }

    /// <summary>Throws <see cref="FormatException"/> with the message to show.</summary>
    public (Schedule, List<AfterAction>) Read()
    {
        static string At(CheckBox on, TextBox box)
        {
            if (on.IsChecked != true) return "";
            string t = box.Text.Trim();
            return TimeOnly.TryParseExact(t, "HH:mm", CultureInfo.InvariantCulture, DateTimeStyles.None, out _) ? t : throw new FormatException(Loc.T("Queues_ErrTime"));
        }
        string start = At(_startAt, _start), stop = At(_stopAt, _stop);
        var days = Enumerable.Range(0, 7).Where(d => _days[d].IsChecked == true).ToList();
        var after = new List<AfterAction>();
        if (_run.IsChecked == true)
        {
            string program = _program.Text.Trim().Trim('"');
            if (!Path.IsPathFullyQualified(program) || !File.Exists(program)) throw new FormatException(Loc.T("Queues_ErrProgram"));
            after.Add(new AfterAction { Kind = "run", Program = program, Args = _args });
        }
        if (_hangup.IsChecked == true) after.Add(new AfterAction { Kind = "hangup" });
        if (_power.IsChecked == true) after.Add(new AfterAction { Kind = Power[Math.Max(0, _kind.SelectedIndex)] });
        if (_exit.IsChecked == true) after.Add(new AfterAction { Kind = "exit" });
        return (new Schedule { Enabled = start.Length + stop.Length > 0, StartTime = start, StopTime = stop, Days = days.Count == 7 ? [] : days }, after);
    }
}

/// <summary>Numbers of the running grabber project, on top of other windows.</summary>
public sealed class GrabberStatsWindow : Window
{
    private readonly Dictionary<string, TextBlock> _values = [];

    public GrabberStatsWindow()
    {
        Ui.Dialog(this, Loc.T("Stat_Title"), 300);
        AutomationProperties.SetAutomationId(this, "GrabberStats");
        Topmost = true;
        var g = new Grid { Margin = new Thickness(12) };
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        foreach (var key in new[] { "Stat_Explored", "Stat_Waiting", "Stat_Depth", "Stat_Errors", "Stat_ReadSize", "Stat_Found", "Stat_Done", "Stat_Left", "Stat_Failed", "Common_Downloaded", "Stat_Time" })
        {
            int row = g.RowDefinitions.Count;
            g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            var name = Ui.Text(Loc.T(key));
            var value = new TextBlock { HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(12, 0, 0, 4) }.Named(key);
            Grid.SetRow(name, row);
            Grid.SetRow(value, row);
            Grid.SetColumn(value, 1);
            g.Children.Add(name);
            g.Children.Add(value);
            _values[key] = value;
        }
        Content = g;
    }

    public void Show(string project, GrabberRun run, IReadOnlyCollection<DownloadInfo> files)
    {
        Title = Loc.T("Stat_Title") + (project.Length > 0 ? $": {project}" : "");
        int done = files.Count(f => f.Status == DownloadStatus.Completed), failed = files.Count(f => f.Status == DownloadStatus.Failed);
        long end = run.FinishedAt ?? DateTimeOffset.UtcNow.ToUnixTimeSeconds();
        void Set(string key, string text)
        {
            _values[key].Text = text;
            AutomationProperties.SetHelpText(_values[key], text);
        }
        Set("Stat_Explored", run.Pages.ToString());
        Set("Stat_Waiting", run.PagesWaiting.ToString());
        Set("Stat_Depth", run.Depth.ToString());
        Set("Stat_Errors", run.Errors.ToString());
        Set("Stat_Found", run.Files.ToString());
        Set("Stat_ReadSize", Fmt.Bytes(run.Bytes));
        Set("Stat_Done", done.ToString());
        Set("Stat_Failed", failed.ToString());
        Set("Stat_Left", (files.Count - done - failed).ToString());
        Set("Common_Downloaded", Fmt.Bytes((ulong)files.Sum(f => (decimal)f.Downloaded)));
        Set("Stat_Time", run.StartedAt is { } s ? TimeSpan.FromSeconds(Math.Max(0, end - s)).ToString(@"h\:mm\:ss") : "");
    }
}
