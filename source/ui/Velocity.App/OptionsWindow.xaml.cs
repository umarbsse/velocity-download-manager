using System.Collections.ObjectModel;
using System.Diagnostics;
using System.Text.Json;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using Microsoft.Win32;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>Icon, rule and heading at the top of an Options page.</summary>
public sealed class PageHead : Decorator
{
    private string _icon = "", _text = "";
    public string Icon { get => _icon; set { _icon = value; Build(); } }
    public string Text { get => _text; set { _text = value; Build(); } }

    private void Build()
    {
        if (_icon.Length == 0 || _text.Length == 0) return;
        var d = new DockPanel { Margin = new Thickness(0, 0, 0, 8) };
        FrameworkElement icon = ToolIcon.Has(_icon) ? new ToolIcon(_icon) : new Image { Source = SmallIcons.Get(_icon) };
        (icon.Width, icon.Height, icon.Margin) = (30, 30, new Thickness(2, 0, 10, 0));
        d.Children.Add(icon);
        var title = new TextBlock { Text = _text, TextAlignment = TextAlignment.Right, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 2, 3) };
        var rule = new Border { Child = title, BorderThickness = new Thickness(0, 0, 0, 1), VerticalAlignment = VerticalAlignment.Center };
        rule.SetResourceReference(Border.BorderBrushProperty, "Vdm.Edge");
        d.Children.Add(rule);
        Child = d;
    }
}

/// <summary>
/// Options. The main window has the nine classic pages; "more" (from
/// General → Edit..., the Help menu and similar) shows the pages for
/// Velocity's own additions in a second window of the same kind. OK stores
/// only what the window shows, on top of the settings as they are then.
/// </summary>
public partial class OptionsWindow : Window
{
    public sealed class LoginRow
    {
        public override string ToString() => Host;
        public string Host { get; set; } = "";
        public string Username { get; set; } = "";
        public string PasswordState { get; set; } = "";
    }

    public sealed class SoundRow(string name, SoundEvent e)
    {
        public string Name { get; } = name;
        public SoundEvent Event { get; } = e;
        public bool Enabled { get => Event.Enabled; set => Event.Enabled = value; }
        public string FileName => Path.GetFileName(Event.File);
        public override string ToString() => $"{Name} {FileName}";
    }

    private readonly Settings _s = App.Settings.Clone();
    private readonly ObservableCollection<LoginRow> _logins = [];
    private readonly ObservableCollection<HostLimit> _hosts = [];
    private readonly List<Category> _cats;
    private readonly bool _main;
    private readonly System.Windows.Threading.DispatcherTimer _updateTimer = new() { Interval = TimeSpan.FromSeconds(1) };

    private readonly bool _checkNow;
    // "Update now" was clicked: go on with the installation when the download is complete.
    private bool _installWhenReady;

    public OptionsWindow() : this("") { }

    /// <summary>"" = the main options; otherwise the additional ones, open on
    /// "velocity", "media", "security" or "updates".</summary>
    /// <param name="checkNow">The user asked for updates: look at once.</param>
    public OptionsWindow(string tab, bool checkNow = false)
    {
        _checkNow = checkNow;
        _main = tab.Length == 0;
        InitializeComponent();
        TabItem[] more = [VelocityTab, MediaTab, SecurityTab, UpdatesTab];
        foreach (var t in Tabs.Items.Cast<TabItem>().ToList())
            if (more.Contains(t) == _main) Tabs.Items.Remove(t);
        Tabs.SelectedItem = tab switch { "updates" => UpdatesTab, "security" => SecurityTab, "media" => MediaTab, "velocity" => VelocityTab, _ => GeneralTab };
        if (!_main)
        {
            HelpButton.Visibility = Visibility.Collapsed;
            Title = Loc.T("Opt_HeadMore");
        }
        Width = Math.Min(SystemParameters.WorkArea.Width, Width * TextScale.Factor);
        Height = Math.Min(SystemParameters.WorkArea.Height, Height * TextScale.Factor);
        _cats = _s.Categories;
        Closed += (_, _) => _updateTimer.Stop();
        if (_main) FillMain(); else FillMore();
    }

    private static void Pick(ComboBox box, string tag) =>
        box.SelectedItem = box.Items.Cast<ComboBoxItem>().FirstOrDefault(i => (string)i.Tag == tag) ?? box.Items[0];
    private static string Picked(ComboBox box) => (string)((ComboBoxItem)box.SelectedItem).Tag;

    private void FillMain()
    {
        // General
        AutostartBox.IsChecked = _s.StartWithWindows;
        ClipboardBox.IsChecked = _s.ClipboardMonitor;
        _ = LoadBrowsers();
        // File types
        ExtBox.Text = string.Join(" ", _s.Browser.Extensions).ToUpperInvariant();
        ExcludeBox.Text = string.Join(" ", _s.Browser.ExcludedSites.Where(x => !IsAddress(x)));
        _addresses = _s.Browser.ExcludedSites.Where(IsAddress).ToList();
        // Save to
        FillCategories(0);
        TempDirBox.Text = _s.TempDir ?? "";
        // Downloads
        ConfirmBox.IsChecked = _s.Browser.ConfirmDialog;
        CompleteBox.IsChecked = _s.ShowCompleteDialog;
        Pick(DuplicateBox, _s.DuplicateAction);
        UserAgentBox.Text = _s.UserAgent;
        // Connection
        foreach (uint n in Enumerable.Range(1, 16).Select(i => (uint)i)) ParallelBox.Items.Add(n);
        foreach (uint n in new uint[] { 1, 2, 4, 8, 12, 16, 24, 32 }) ConnBox.Items.Add(n);
        ParallelBox.SelectedItem = Math.Clamp(_s.MaxParallel, 1u, 16u);
        ConnBox.SelectedItem = ConnBox.Items.Cast<uint>().Contains(_s.DefaultConnections) ? _s.DefaultConnections : 8u;
        var net = _s.Network;
        PerHostBox.Text = net.MaxConnectionsPerHost.ToString();
        foreach (var h in net.HostLimits) _hosts.Add(h);
        HostGrid.ItemsSource = _hosts;
        ConnTypeBox.Items.Add(new ComboBoxItem { Content = Loc.T("Options_ConnCustom"), Tag = "" });
        foreach (var p in Velocity.Core.ConnectionPresets.All)
            ConnTypeBox.Items.Add(new ComboBoxItem { Content = p.Key switch
            {
                "slow" => Loc.T("Options_ConnSlow"),
                "medium" => Loc.T("Options_ConnMedium"),
                "high" => Loc.T("Options_ConnHigh"),
                _ => Loc.T("Options_ConnVeryHigh"),
            }, Tag = p.Key });
        UpdateConnType();
        ConnBox.SelectionChanged += (_, _) => UpdateConnType();
        ParallelBox.SelectionChanged += (_, _) => UpdateConnType();
        PerHostBox.TextChanged += (_, _) => UpdateConnType();
        QuotaBox.IsChecked = _s.Quota.Enabled;
        QuotaMbBox.Text = _s.Quota.Megabytes.ToString();
        QuotaHoursBox.Text = _s.Quota.Hours.ToString();
        // Proxy
        (net.ProxyMode switch { "none" => ProxyNone, "manual" => ProxyManual, _ => ProxySystem }).IsChecked = true;
        ProxyUrlBox.Text = net.ProxyUrl;
        ProxyUserBox.Text = net.ProxyUsername;
        ProxyBypassBox.Text = string.Join("; ", net.ProxyBypass);
        // Logins
        foreach (var l in net.SiteLogins) _logins.Add(new LoginRow { Host = l.Host, Username = l.Username });
        LoginGrid.ItemsSource = _logins;
        LoginGrid.MouseDoubleClick += (_, _) => OnEditLogin(LoginGrid, new RoutedEventArgs());
        _ = LoadSecretStates();
        // Dial-up
        DialupBox.IsChecked = _s.Dialup.Enabled;
        DialEntryBox.Text = _s.Dialup.Entry;
        DialUserBox.Text = _s.Dialup.Username;
        DialAttemptsBox.Text = _s.Dialup.Attempts.ToString();
        DialIntervalBox.Text = _s.Dialup.IntervalSecs.ToString();
        _ = LoadDialup();
        // Sounds
        SoundList.ItemsSource = new List<SoundRow>
        {
            new(Loc.T("Done_Title"), _s.Sounds.Complete),
            new(Loc.T("Snd_Failed"), _s.Sounds.Failed),
            new(Loc.T("Snd_QueueStarted"), _s.Sounds.QueueStarted),
            new(Loc.T("Snd_QueueFinished"), _s.Sounds.QueueFinished),
        };
        SoundList.SelectedIndex = 0;
    }

    private void FillMore()
    {
        Pick(ThemeBox, _s.Theme);
        FillLanguages(_s.Language);
        Pick(DoubleClickBox, _s.DoubleClick);
        NotifyBox.IsChecked = _s.NotifyOnComplete;
        MotwBox.IsChecked = _s.MarkOfTheWeb;
        SleepBox.IsChecked = _s.PreventSleep;
        TimeoutBox.Text = _s.ConnectTimeoutSecs.ToString();
        RetriesBox.Text = _s.MaxRetries.ToString();
        SpeedLimitBox.Text = _s.Network.GlobalSpeedLimitKbps.ToString();
        HistoryBox.Text = _s.HistoryDays.ToString();
        BrowserEnabledBox.IsChecked = _s.Browser.Enabled;
        CookiesBox.IsChecked = _s.Browser.SendCookies;
        MinSizeBox.Text = _s.Browser.MinSizeKb.ToString();
        SelectionButtonBox.IsChecked = _s.Browser.SelectionButton;
        BrowserProxyBox.IsChecked = _s.Browser.UseBrowserProxy;
        FfmpegBox.Text = _s.Media.FfmpegPath;
        FfmpegBox.TextChanged += (_, _) => UpdateFfmpegState();
        UpdateFfmpegState();
        Pick(MediaFormatBox, _s.Media.Container);
        MediaPanelBox.IsChecked = _s.Media.ShowPanel;
        YtdlpUseBox.IsChecked = _s.Media.UseYtdlp;
        PanelMinBox.Text = _s.Media.PanelMinKb.ToString();
        PanelAudioBox.IsChecked = _s.Media.PanelAudio;
        foreach (var type in new[] { "mp4", "mkv", "webm", "ts" })
            PanelTypesPanel.Children.Add(new CheckBox { Content = type.ToUpperInvariant(), Tag = type, Margin = new Thickness(0, 2, 14, 2), IsChecked = _s.Media.PanelTypes.Contains(type) });
        PanelHiddenBox.Text = string.Join(" ", _s.Media.PanelHidden);
        YtdlpBox.Text = _s.Media.YtdlpPath;
        Loaded += async (_, _) => await LoadYtdlpState();
        ScanBox.IsChecked = _s.Scan.Enabled;
        ScanProgramBox.Text = _s.Scan.Program;
        ScanArgsBox.Text = JoinArgs(_s.Scan.Args);
        ScanProgramBox.TextChanged += (_, _) => UpdateScanState();
        UpdateScanState();
        UpdateUrlBox.Text = _s.Updates.Url;
        UpdateAutoBox.IsChecked = _s.Updates.AutoCheck;
        _updateTimer.Tick += async (_, _) => await RefreshUpdateStatus();
        Loaded += async (_, _) =>
        {
            await RefreshUpdateStatus();
            if (_checkNow && CheckUpdateButton.IsEnabled && InstallUpdateButton.Visibility != Visibility.Visible) OnCheckUpdates(this, new RoutedEventArgs());
        };
    }

    // -- OK ------------------------------------------------------------------------

    /// <summary>Wrong input: the message, and the page it is on.</summary>
    private sealed class InputError(string message, TabItem page) : Exception(message)
    {
        public TabItem Page { get; } = page;
    }

    private async void OnOk(object sender, RoutedEventArgs e)
    {
        ErrorText.Text = "";
        try
        {
            var s = App.Settings.Clone(); // other windows may have stored changes meanwhile
            if (_main) ReadMain(s); else ReadMore(s);
            if (_main)
            {
                if (ProxyPassBox.Password.Length > 0) await App.Client.SetSecretAsync("proxy", "", s.Network.ProxyUsername, ProxyPassBox.Password);
                if (DialPassBox.Password.Length > 0) await App.Client.SetSecretAsync("dialup", "", s.Dialup.Username, DialPassBox.Password);
                await ApplyBrowsers();
            }
            App.Settings = await App.Client.SetSettingsAsync(s);
            Theme.Apply(App.Settings.Theme);
            DialogResult = true;
        }
        catch (InputError ex) { ErrorText.Text = ex.Message; Tabs.SelectedItem = ex.Page; }
        catch (Exception ex) when (ex is CoreException or FileNotFoundException or System.ComponentModel.Win32Exception) { ErrorText.Text = ex.Message; }
    }

    private static List<string> Split(string t, params char[] seps) =>
        t.Split(seps, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).Distinct().ToList();

    private void ReadMain(Settings s)
    {
        s.StartWithWindows = AutostartBox.IsChecked == true;
        s.ClipboardMonitor = ClipboardBox.IsChecked == true;

        s.Browser.Extensions = Split(ExtBox.Text, ' ', ',', ';', '\n', '\r').Select(x => x.TrimStart('.').ToLowerInvariant()).ToList();
        s.Browser.ExcludedSites = [.. Split(ExcludeBox.Text, ' ', ',', ';', '\n', '\r'), .. _addresses];

        KeepCategory();
        var bad = _cats.FirstOrDefault(c => string.IsNullOrWhiteSpace(c.Name) || !Path.IsPathFullyQualified(c.Folder));
        if (bad is not null) throw new InputError(Loc.F("Options_ErrCategory", DownloadItem.CategoryLabel(bad.Name)), SaveToTab);
        if (!Path.IsPathFullyQualified(_s.DefaultDir)) throw new InputError(Loc.T("Options_ErrDefaultDir"), SaveToTab);
        string temp = TempDirBox.Text.Trim();
        if (temp.Length > 0 && !Path.IsPathFullyQualified(temp)) throw new InputError(Loc.T("Options_ErrTempDir"), SaveToTab);
        s.Categories = _cats;
        s.DefaultDir = _s.DefaultDir;
        s.TempDir = temp.Length > 0 ? temp : null;

        s.Browser.ConfirmDialog = ConfirmBox.IsChecked == true;
        s.ShowCompleteDialog = CompleteBox.IsChecked == true;
        s.DuplicateAction = Picked(DuplicateBox);
        s.UserAgent = UserAgentBox.Text.Trim();

        s.MaxParallel = (uint)ParallelBox.SelectedItem;
        s.DefaultConnections = (uint)ConnBox.SelectedItem;
        if (!uint.TryParse(PerHostBox.Text.Trim(), out uint perHost) || perHost > 64) throw new InputError(Loc.T("Options_ErrPerHost"), ConnectionTab);
        if (!ulong.TryParse(QuotaMbBox.Text.Trim(), out ulong qmb) || qmb == 0 || !uint.TryParse(QuotaHoursBox.Text.Trim(), out uint qh) || qh == 0)
            throw new InputError(Loc.T("Options_ErrQuota"), ConnectionTab);
        s.Quota = new QuotaSettings { Enabled = QuotaBox.IsChecked == true, Megabytes = qmb, Hours = qh };
        var net = s.Network;
        net.MaxConnectionsPerHost = perHost;
        net.HostLimits = [.. _hosts];

        string mode = ProxyManual.IsChecked == true ? "manual" : ProxyNone.IsChecked == true ? "none" : "system", proxy = ProxyUrlBox.Text.Trim();
        if (mode == "manual" && !Uri.TryCreate(proxy.Contains("://") ? proxy : "http://" + proxy, UriKind.Absolute, out _))
            throw new InputError(Loc.T("Options_ErrProxy"), ProxyTab);
        net.ProxyMode = mode;
        net.ProxyUrl = proxy;
        net.ProxyUsername = ProxyUserBox.Text.Trim();
        net.ProxyBypass = Split(ProxyBypassBox.Text, ';', ',', ' ');
        net.SiteLogins = _logins.Select(l => new SiteLogin { Host = l.Host, Username = l.Username }).ToList();

        if (!uint.TryParse(DialAttemptsBox.Text.Trim(), out uint tries) || tries > 1000 || !uint.TryParse(DialIntervalBox.Text.Trim(), out uint pause) || pause is 0 or > 3600)
            throw new InputError(Loc.T("Opt_ErrRedial"), DialupTab);
        if (DialupBox.IsChecked == true && DialEntryBox.Text.Trim().Length == 0) throw new InputError(Loc.T("Opt_ErrDialEntry"), DialupTab);
        s.Dialup = new DialupSettings { Enabled = DialupBox.IsChecked == true, Entry = DialEntryBox.Text.Trim(), Username = DialUserBox.Text.Trim(), Attempts = tries, IntervalSecs = pause };
        s.Sounds = _s.Sounds;
    }

    private void ReadMore(Settings s)
    {
        if (!uint.TryParse(TimeoutBox.Text.Trim(), out uint timeout) || timeout is < 5 or > 300) throw new InputError(Loc.T("Options_ErrTimeout"), VelocityTab);
        if (!uint.TryParse(RetriesBox.Text.Trim(), out uint retries) || retries > 1000) throw new InputError(Loc.T("Options_ErrRetries"), VelocityTab);
        if (!ulong.TryParse(SpeedLimitBox.Text.Trim(), out ulong kbps)) throw new InputError(Loc.T("Options_ErrSpeed"), VelocityTab);
        if (!uint.TryParse(HistoryBox.Text.Trim(), out uint history)) throw new InputError(Loc.T("Options_ErrHistoryDays"), VelocityTab);
        if (!ulong.TryParse(MinSizeBox.Text.Trim(), out ulong minKb)) throw new InputError(Loc.T("Options_ErrMinSize"), VelocityTab);
        s.Theme = Picked(ThemeBox);
        s.Language = Picked(LanguageBox);
        s.DoubleClick = Picked(DoubleClickBox);
        s.NotifyOnComplete = NotifyBox.IsChecked == true;
        s.MarkOfTheWeb = MotwBox.IsChecked == true;
        s.PreventSleep = SleepBox.IsChecked == true;
        s.ConnectTimeoutSecs = timeout;
        s.MaxRetries = retries;
        s.Network.GlobalSpeedLimitKbps = kbps;
        s.HistoryDays = history;
        s.Browser.Enabled = BrowserEnabledBox.IsChecked == true;
        s.Browser.SendCookies = CookiesBox.IsChecked == true;
        s.Browser.MinSizeKb = minKb;
        s.Browser.SelectionButton = SelectionButtonBox.IsChecked == true;
        s.Browser.UseBrowserProxy = BrowserProxyBox.IsChecked == true;

        string ff = FfmpegBox.Text.Trim().Trim('"');
        if (ff.Length > 0 && !File.Exists(ff) && !File.Exists(Path.Combine(ff, "ffmpeg.exe"))) throw new InputError(Loc.T("Options_ErrFfmpeg"), MediaTab);
        if (!ulong.TryParse(PanelMinBox.Text.Trim(), out ulong panelMin)) throw new InputError(Loc.T("Options_ErrPanelMinKb"), MediaTab);
        s.Media = new MediaSettings
        {
            PanelMinKb = panelMin,
            PanelAudio = PanelAudioBox.IsChecked == true,
            PanelTypes = PanelTypesPanel.Children.OfType<CheckBox>().Where(b => b.IsChecked == true).Select(b => (string)b.Tag).ToList(),
            PanelHidden = CategoryWindow.Words(PanelHiddenBox.Text).Select(x => x.TrimStart('.')).ToList(),
            FfmpegPath = ff,
            Container = Picked(MediaFormatBox),
            ShowPanel = MediaPanelBox.IsChecked == true,
            UseYtdlp = YtdlpUseBox.IsChecked == true,
            YtdlpPath = YtdlpBox.Text.Trim().Trim('"'),
        };
        string scanner = ScanProgramBox.Text.Trim().Trim('"');
        if (scanner.Length > 0 && (!Path.IsPathFullyQualified(scanner) || !File.Exists(scanner))) throw new InputError(Loc.T("Options_ErrScanner"), SecurityTab);
        if (ScanBox.IsChecked == true && scanner.Length == 0 && DefenderPath() is null) throw new InputError(Loc.T("Options_ErrNoDefender"), SecurityTab);
        s.Scan = new ScanSettings { Enabled = ScanBox.IsChecked == true, Program = scanner, Args = SplitArgs(ScanArgsBox.Text) };
        string url = UpdateUrlBox.Text.Trim();
        if (!ValidUpdateUrl(url)) throw new InputError(Loc.T("Options_ErrUpdateUrl"), UpdatesTab);
        s.Updates = new UpdateSettings { Url = url, AutoCheck = UpdateAutoBox.IsChecked == true, Channel = "stable" };
    }

    // -- General: browsers --------------------------------------------------------------

    /// <summary>Registration keys of vdm-nmhost and the browsers that read them.</summary>
    private static readonly (string Key, string Name)[] Browsers =
    [
        ("Google\\Chrome", "Google Chrome, Opera, Vivaldi"), ("Microsoft\\Edge", "Microsoft Edge"), ("Mozilla\\NativeMessagingHosts", "Mozilla Firefox"),
        ("BraveSoftware\\Brave-Browser", "Brave"), ("Chromium\\NativeMessagingHosts", "Chromium"),
    ];

    private readonly List<(CheckBox Box, string Key, bool Was)> _browsers = [];

    private async Task LoadBrowsers()
    {
        Dictionary<string, bool> status = [];
        try
        {
            var (_, json) = await RunNmHost("--status");
            status = JsonSerializer.Deserialize<Dictionary<string, bool>>(json) ?? [];
            IntegrationStatus.Text = "";
        }
        catch (Exception ex) when (ex is FileNotFoundException or JsonException or System.ComponentModel.Win32Exception) { IntegrationStatus.Text = ex.Message; }
        IntegrationStatus.Visibility = IntegrationStatus.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
        BrowserList.Children.Clear();
        _browsers.Clear();
        foreach (var (key, name) in Browsers)
        {
            bool on = status.FirstOrDefault(kv => kv.Key.Contains(key, StringComparison.OrdinalIgnoreCase)).Value;
            var box = new CheckBox { Content = name, IsChecked = on, Margin = new Thickness(0, 1, 0, 1), IsEnabled = status.Count > 0 };
            BrowserList.Children.Add(box);
            _browsers.Add((box, key, on));
        }
    }

    private async Task ApplyBrowsers()
    {
        foreach (var (box, key, was) in _browsers.Where(b => b.Box.IsChecked != b.Was).ToList())
        {
            var (code, output) = await RunNmHost(was ? "--unregister" : "--register", "--only", key);
            if (code != 0) throw new CoreException(output);
        }
    }

    /// <summary>"Restart": register the browser connection of all browsers again.</summary>
    private async void OnRegisterBrowsers(object s, RoutedEventArgs e)
    {
        ErrorText.Text = "";
        try
        {
            var (code, output) = await RunNmHost("--register");
            if (code != 0) ErrorText.Text = output;
        }
        catch (Exception ex) when (ex is FileNotFoundException or System.ComponentModel.Win32Exception) { ErrorText.Text = ex.Message; }
        await LoadBrowsers();
    }

    private static string? NmHostPath()
    {
        if (Environment.GetEnvironmentVariable("VDM_NMHOST_PATH") is { Length: > 0 } p) return p;
        var local = Path.Combine(AppContext.BaseDirectory, "vdm-nmhost.exe");
        return File.Exists(local) ? local : null;
    }

    private static async Task<(int code, string output)> RunNmHost(params string[] args)
    {
        var exe = NmHostPath() ?? throw new FileNotFoundException(Loc.T("Options_NmHostMissing"));
        var psi = new ProcessStartInfo(exe) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true };
        foreach (var a in args) psi.ArgumentList.Add(a);
        using var p = Process.Start(psi)!;
        string output = await p.StandardOutput.ReadToEndAsync() + await p.StandardError.ReadToEndAsync();
        await p.WaitForExitAsync();
        return (p.ExitCode, output.Trim());
    }

    private void OnExtensionHelp(object s, RoutedEventArgs e) =>
        MessageBox.Show(this,
            Loc.T("Options_ExtHelp"),
            Loc.T("Options_ExtHelpTitle"), MessageBoxButton.OK, MessageBoxImage.Information);

    // -- small dialogs; each stores its own settings with OK ---------------------------------

    private bool Ask(string title, FrameworkElement content, double width = 400)
    {
        var w = new Window { Owner = this };
        Ui.Dialog(w, title, width * TextScale.Factor);
        var p = new StackPanel { Margin = new Thickness(12) };
        p.Children.Add(content);
        p.Children.Add(Ui.Buttons(Ui.Button(Loc.T("Common_OK"), () => w.DialogResult = true, isDefault: true), Ui.Button(Loc.T("Common_Cancel"), isCancel: true)));
        w.Content = p;
        return w.ShowDialog() == true;
    }

    private async Task Store(Action<Settings> change)
    {
        var s = App.Settings.Clone();
        change(s);
        try { App.Settings = await App.Client.SetSettingsAsync(s); }
        catch (CoreException ex) { ErrorText.Text = ex.Message; }
    }

    private async void OnKeys(object sender, RoutedEventArgs e)
    {
        ComboBox Keys(string now, string name)
        {
            var c = new ComboBox().Named(name);
            foreach (var (tag, text) in new[] { ("", Loc.T("Keys_None")), ("alt", "Alt"), ("ctrl", "Ctrl"), ("shift", "Shift") }) c.Items.Add(new ComboBoxItem { Content = text, Tag = tag });
            Pick(c, now);
            return c;
        }
        var prevent = Keys(App.Settings.Browser.BypassKey, "Keys_Prevent");
        var force = Keys(App.Settings.Browser.ForceKey, "Keys_Force");
        var p = new StackPanel();
        p.Children.Add(Ui.Text(Loc.T("Keys_Prevent")));
        p.Children.Add(prevent);
        p.Children.Add(new Border { Height = 10 });
        p.Children.Add(Ui.Text(Loc.T("Keys_Force")));
        p.Children.Add(force);
        prevent.SelectionChanged += (_, _) => { if (Picked(prevent) == Picked(force)) Pick(force, ""); };
        force.SelectionChanged += (_, _) => { if (Picked(force).Length > 0 && Picked(prevent) == Picked(force)) Pick(prevent, ""); };
        if (Ask(Loc.T("Keys_Title"), p)) await Store(s => (s.Browser.BypassKey, s.Browser.ForceKey) = (Picked(prevent), Picked(force)));
    }

    private async void OnMenus(object sender, RoutedEventArgs e)
    {
        var p = new StackPanel();
        p.Children.Add(Ui.Text(Loc.T("Menus_Text"), 8));
        var boxes = new[] { ("link", "Menus_Link"), ("media", "Menus_Media"), ("selection", "Menus_Selection"), ("all", "Menus_All") }
            .Select(m => new CheckBox { Tag = m.Item1, Content = Loc.T(m.Item2), Margin = new Thickness(0, 3, 0, 3), IsChecked = !App.Settings.Browser.HiddenMenus.Contains(m.Item1) }).ToList();
        boxes.ForEach(b => p.Children.Add(b));
        if (Ask(Loc.T("Menus_Title"), p)) await Store(s => s.Browser.HiddenMenus = boxes.Where(b => b.IsChecked != true).Select(b => (string)b.Tag).ToList());
    }

    private async void OnProgressOptions(object sender, RoutedEventArgs e)
    {
        var ui = UiState.Current;
        var view = new ComboBox().Named("Pd_StartView");
        foreach (var (tag, key) in new[] { ("normal", "Pd_Normal"), ("minimized", "Pd_Minimized"), ("none", "Pd_None") }) view.Items.Add(new ComboBoxItem { Content = Loc.T(key), Tag = tag });
        Pick(view, !App.Settings.ShowProgressWindow ? "none" : App.Settings.ProgressMinimized ? "minimized" : "normal");
        var limiter = new CheckBox { Content = Loc.T("Pd_ShowLimiter"), IsChecked = !ui.HideLimiterTab, Margin = new Thickness(0, 10, 0, 4) };
        var completion = new CheckBox { Content = Loc.T("Pd_ShowCompletion"), IsChecked = !ui.HideCompletionTab };
        var p = new StackPanel();
        p.Children.Add(Ui.Text(Loc.T("Pd_StartView")));
        p.Children.Add(view);
        p.Children.Add(limiter);
        p.Children.Add(completion);
        if (!Ask(Loc.T("Pd_Title"), p)) return;
        ui.HideLimiterTab = limiter.IsChecked != true;
        ui.HideCompletionTab = completion.IsChecked != true;
        ui.Save();
        await Store(s => (s.ShowProgressWindow, s.ProgressMinimized) = (Picked(view) != "none", Picked(view) == "minimized"));
    }

    private void OnMediaOptions(object sender, RoutedEventArgs e) => new OptionsWindow("media") { Owner = this }.ShowDialog();
    private void OnVirusOptions(object sender, RoutedEventArgs e) => new OptionsWindow("security") { Owner = this }.ShowDialog();
    private void OnMore(object sender, RoutedEventArgs e) => new OptionsWindow("velocity") { Owner = this }.ShowDialog();

    // -- File types ---------------------------------------------------------------------

    /// <summary>Same list as vdmcore's default (BrowserSettings in vdm-proto).</summary>
    private const string DefaultTypes =
        "7z ace arj bz2 cab gz gzip img iso lzh lzma r0? r1? rar tar tgz txz xz z zip zst apk appx appxbundle bin deb dmg exe msi " +
        "msix msixbundle msu pkg rpm aac aif aiff ape flac m4a mp3 mpa ogg opus ra wav wma 3g2 3gp asf avi flv m2ts m4v mkv mov " +
        "mp4 mpe mpeg mpg ogv qt rm rmvb ts webm wmv pdf pps ppt pptx doc docx xls xlsx epub djvu tif tiff";

    private List<string> _addresses = [];

    /// <summary>Entries with a path are addresses; the others are whole sites.</summary>
    private static bool IsAddress(string entry) => entry[(entry.IndexOf("://", StringComparison.Ordinal) is var i and >= 0 ? i + 3 : 0)..].TrimEnd('/').Contains('/');

    private void OnDefaultTypes(object s, RoutedEventArgs e) => ExtBox.Text = DefaultTypes.ToUpperInvariant();
    private void OnDefaultSites(object s, RoutedEventArgs e) => ExcludeBox.Text = "";

    private void OnAddresses(object s, RoutedEventArgs e)
    {
        var list = new TextBox { AcceptsReturn = true, Height = 160, Text = string.Join(Environment.NewLine, _addresses), VerticalContentAlignment = VerticalAlignment.Top, VerticalScrollBarVisibility = ScrollBarVisibility.Auto }.Named("Opt_AddressList");
        var p = new StackPanel();
        p.Children.Add(Ui.Text(Loc.T("Opt_AddressList")));
        p.Children.Add(list);
        if (Ask(Loc.T("Options_ExcludedSites"), p)) _addresses = Split(list.Text, ' ', '\n', '\r').Where(IsAddress).ToList();
    }

    // -- Save to ------------------------------------------------------------------------

    private int _shownCategory = -1; // 0 = General (the default folder), then _cats
    private bool _fillingCategories;

    private void FillCategories(int select)
    {
        _fillingCategories = true;
        CategoryBox.Items.Clear();
        CategoryBox.Items.Add(DownloadItem.CategoryLabel(DownloadItem.GeneralCategory));
        foreach (var c in _cats) CategoryBox.Items.Add(DownloadItem.CategoryLabel(c.Name));
        _fillingCategories = false;
        _shownCategory = -1;
        CategoryBox.SelectedIndex = select;
    }

    /// <summary>Take over what was typed for the category on screen.</summary>
    private void KeepCategory()
    {
        if (_shownCategory < 0) return;
        string folder = CategoryFolderBox.Text.Trim();
        if (_shownCategory == 0) { _s.DefaultDir = folder; return; }
        var c = _cats[_shownCategory - 1];
        c.Folder = folder;
        c.Extensions = CategoryWindow.Words(CategoryTypesBox.Text).Select(x => x.TrimStart('.')).ToList();
    }

    private void OnCategoryChanged(object s, SelectionChangedEventArgs e)
    {
        if (_fillingCategories || CategoryBox.SelectedIndex < 0) return;
        KeepCategory();
        _shownCategory = CategoryBox.SelectedIndex;
        var c = _shownCategory > 0 ? _cats[_shownCategory - 1] : null;
        string name = (string)CategoryBox.SelectedItem;
        CategoryTypesText.Text = Loc.F("Opt_CategoryTypes", name);
        CategoryFolderText.Text = Loc.F("Opt_CategoryFolder", name);
        CategoryTypesBox.Text = c is null ? Loc.T("Opt_AllOther") : string.Join(" ", c.Extensions);
        CategoryTypesBox.IsEnabled = EditCategoryButton.IsEnabled = c is not null;
        CategoryFolderBox.Text = c?.Folder ?? _s.DefaultDir;
    }

    private void OnNewCategory(object s, RoutedEventArgs e)
    {
        var dlg = new CategoryWindow(null) { Owner = this };
        if (dlg.ShowDialog() != true) return;
        KeepCategory();
        _cats.Add(dlg.Result);
        FillCategories(_cats.Count);
    }

    private void OnEditCategory(object s, RoutedEventArgs e)
    {
        KeepCategory();
        int i = CategoryBox.SelectedIndex;
        if (i < 1) return;
        var dlg = new CategoryWindow(_cats[i - 1]) { Owner = this };
        if (dlg.ShowDialog() != true) return;
        _cats[i - 1] = dlg.Result;
        FillCategories(i);
    }

    private void OnBrowseCategory(object s, RoutedEventArgs e) { if (Ui.PickFolder(this, CategoryFolderBox.Text) is { } f) CategoryFolderBox.Text = f; }
    private void OnBrowseTemp(object s, RoutedEventArgs e) { if (Ui.PickFolder(this, TempDirBox.Text) is { } f) TempDirBox.Text = f; }

    // -- Connection: servers with their own number ------------------------------------------

    private void EditHost(HostLimit? old)
    {
        var host = new TextBox { Text = old?.Host ?? "" };
        var number = new ComboBox { Width = 70, HorizontalAlignment = HorizontalAlignment.Left };
        foreach (uint n in new uint[] { 1, 2, 4, 8, 12, 16, 24, 32 }) number.Items.Add(n);
        number.SelectedItem = old is not null && number.Items.Contains(old.Connections) ? old.Connections : 4u;
        if (!Ask(Loc.T("Opt_HostTitle"), Ui.Form(0, ("Opt_Server", host), ("Opt_Number", number)))) return;
        string h = host.Text.Trim().ToLowerInvariant();
        if (Uri.TryCreate(h, UriKind.Absolute, out var u) && u.Host.Length > 0) h = u.Host;
        if (h.Length == 0) return;
        foreach (var same in _hosts.Where(x => x == old || x.Host == h).ToList()) _hosts.Remove(same);
        _hosts.Add(new HostLimit { Host = h, Connections = (uint)number.SelectedItem });
    }

    private void OnAddHost(object s, RoutedEventArgs e) => EditHost(null);
    private void OnEditHost(object s, RoutedEventArgs e) { if (HostGrid.SelectedItem is HostLimit h) EditHost(h); }
    private void OnRemoveHost(object s, RoutedEventArgs e) { if (HostGrid.SelectedItem is HostLimit h) _hosts.Remove(h); }

    // -- Sites logins ---------------------------------------------------------------------

    private async Task LoadSecretStates()
    {
        try
        {
            var secrets = await App.Client.ListSecretsAsync();
            foreach (var l in _logins) l.PasswordState = secrets.Contains($"site:{l.Host}") ? Loc.T("Options_PwSaved") : Loc.T("Options_PwNotSet");
            LoginGrid.Items.Refresh();
            if (secrets.Contains("proxy")) ProxyPassBox.ToolTip = Loc.T("Options_ProxyPwSaved");
            if (secrets.Contains("dialup")) DialPassBox.ToolTip = Loc.T("Options_ProxyPwSaved");
        }
        catch (CoreException) { }
    }

    private async Task EditLogin(LoginRow? old)
    {
        var host = new TextBox { Text = old?.Host ?? "" };
        var user = new TextBox { Text = old?.Username ?? "" };
        var pass = new PasswordBox();
        if (old is not null) pass.ToolTip = Loc.T("Options_ProxyPwSaved");
        if (!Ask(Loc.T("Opt_LoginTitle"), Ui.Form(0, ("Options_SiteEGExampleCom", host), ("Common_UserName", user), ("Common_Password", pass)))) return;
        string h = host.Text.Trim().ToLowerInvariant();
        if (Uri.TryCreate(h, UriKind.Absolute, out var u) && u.Host.Length > 0) h = u.Host;
        if (h.Length == 0) { ErrorText.Text = Loc.T("Opt_ErrLogin"); return; }
        var row = new LoginRow { Host = h, Username = user.Text.Trim(), PasswordState = old is not null && old.Host == h ? old.PasswordState : Loc.T("Options_PwNotSet") };
        try
        {
            // The password goes to Windows Credential Manager at once, never into the settings.
            if (pass.Password.Length > 0)
            {
                await App.Client.SetSecretAsync("site", h, row.Username, pass.Password);
                row.PasswordState = Loc.T("Options_PwSaved");
            }
        }
        catch (CoreException ex) { ErrorText.Text = ex.Message; return; }
        foreach (var same in _logins.Where(x => x == old || x.Host == h).ToList()) _logins.Remove(same);
        _logins.Add(row);
        LoginGrid.SelectedItem = row;
    }

    private async void OnAddLogin(object s, RoutedEventArgs e) => await EditLogin(null);
    private async void OnEditLogin(object s, RoutedEventArgs e) { if (LoginGrid.SelectedItem is LoginRow r) await EditLogin(r); }

    private async void OnRemoveLogin(object s, RoutedEventArgs e)
    {
        if (LoginGrid.SelectedItem is not LoginRow r) return;
        _logins.Remove(r);
        try { await App.Client.SetSecretAsync("site", r.Host, "", ""); } catch (CoreException ex) { ErrorText.Text = ex.Message; }
    }

    // -- Dial-up and sounds ------------------------------------------------------------------

    private async Task LoadDialup()
    {
        try
        {
            string now = DialEntryBox.Text;
            foreach (var entry in await App.Client.DialupEntriesAsync()) DialEntryBox.Items.Add(entry);
            DialEntryBox.Text = now;
        }
        catch (CoreException) { } // no dial-up service: the name can still be typed
    }

    private void OnBrowseSound(object s, RoutedEventArgs e)
    {
        if (SoundList.SelectedItem is not SoundRow row) return;
        var dlg = new OpenFileDialog { Filter = Loc.T("Opt_SoundFilter") };
        string media = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "Media");
        dlg.InitialDirectory = File.Exists(row.Event.File) ? Path.GetDirectoryName(row.Event.File) : media;
        if (dlg.ShowDialog(this) != true) return;
        row.Event.File = dlg.FileName;
        row.Event.Enabled = true;
        SoundList.Items.Refresh();
    }

    private void OnPlaySound(object s, RoutedEventArgs e)
    {
        if (SoundList.SelectedItem is not SoundRow row || !File.Exists(row.Event.File)) { System.Media.SystemSounds.Beep.Play(); return; }
        try
        {
            using var player = new System.Media.SoundPlayer(row.Event.File);
            player.Play();
        }
        catch (Exception ex) when (ex is InvalidOperationException or IOException) { ErrorText.Text = ex.Message; }
    }

    private static string YtdlpText(YtdlpStatus s) =>
        s.Path is null || s.Version is null
            ? Loc.T("Options_YtdlpMissing")
            : Loc.F("Options_YtdlpState", s.Version,
                s.JsRuntime is { Length: > 0 } js ? Loc.F("Options_YtdlpJs", js) : Loc.T("Options_YtdlpNoJs"));

    private async Task LoadYtdlpState()
    {
        try { YtdlpState.Text = YtdlpText(await App.Client.YtdlpStatusAsync()); }
        catch (CoreException ex) { YtdlpState.Text = ex.Message; }
    }

    private async void OnUpdateYtdlp(object sender, RoutedEventArgs e)
    {
        YtdlpUpdateButton.IsEnabled = false;
        YtdlpState.Text = Loc.T("Options_YtdlpUpdating");
        try { YtdlpState.Text = YtdlpText(await App.Client.YtdlpUpdateAsync()); }
        catch (CoreException ex) { YtdlpState.Text = ex.Message; }
        finally { YtdlpUpdateButton.IsEnabled = true; }
    }

    private bool _settingPreset;

    /// <summary>Show which preset the current numbers match (or Custom).</summary>
    private void UpdateConnType()
    {
        if (_settingPreset || ConnTypeBox.Items.Count == 0) return;
        uint.TryParse(PerHostBox.Text.Trim(), out uint perHost);
        var p = Velocity.Core.ConnectionPresets.Match((uint?)ConnBox.SelectedItem ?? 0, perHost, (uint?)ParallelBox.SelectedItem ?? 0);
        _settingPreset = true;
        ConnTypeBox.SelectedItem = ConnTypeBox.Items.Cast<ComboBoxItem>().First(i => (string)i.Tag == (p?.Key ?? ""));
        _settingPreset = false;
    }

    private void OnConnTypeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_settingPreset || ConnTypeBox.SelectedItem is not ComboBoxItem { Tag: string key } || key.Length == 0) return;
        var p = Velocity.Core.ConnectionPresets.All.First(x => x.Key == key);
        _settingPreset = true;
        ConnBox.SelectedItem = p.ConnectionsPerDownload;
        ParallelBox.SelectedItem = p.DownloadsAtOnce;
        PerHostBox.Text = p.ConnectionsPerServer.ToString();
        _settingPreset = false;
    }

    private void UpdateFfmpegState()
    {
        string ff = FfmpegBox.Text.Trim().Trim('"');
        FfmpegState.Text = ff.Length == 0
            ? Loc.T("Options_FfmpegAuto")
            : File.Exists(ff) || File.Exists(Path.Combine(ff, "ffmpeg.exe")) ? Loc.T("Options_FfmpegFound") : Loc.T("Options_FfmpegNotFound");
    }

    private void OnBrowseFfmpeg(object sender, RoutedEventArgs e)
    {
        var dlg = new Microsoft.Win32.OpenFileDialog { Title = Loc.T("Options_PickFfmpeg"), Filter = Loc.T("Options_FfmpegFilter") };
        if (dlg.ShowDialog(this) == true) FfmpegBox.Text = dlg.FileName;
    }

    private void FillLanguages(string select)
    {
        LanguageBox.Items.Clear();
        foreach (var (code, name) in Loc.Languages.Concat(Loc.UserLanguages()))
            LanguageBox.Items.Add(new ComboBoxItem { Content = code.Length == 0 ? Loc.T("Options_LanguageWindows") : name, Tag = code });
        Pick(LanguageBox, select);
    }

    private void OnExportLanguage(object sender, RoutedEventArgs e)
    {
        var dlg = new SaveFileDialog { Filter = Loc.T("Lang_Filter"), FileName = "velocity-language.json" };
        if (dlg.ShowDialog(this) != true) return;
        try
        {
            File.WriteAllText(dlg.FileName, Velocity.Core.LanguageFiles.Write("xx", "", Loc.English()));
            MessageBox.Show(this, Loc.T("Lang_ExportDone"), Title, MessageBoxButton.OK, MessageBoxImage.Information);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { ErrorText.Text = ex.Message; }
    }

    private void OnAddLanguage(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFileDialog { Filter = Loc.T("Lang_Filter") };
        if (dlg.ShowDialog(this) != true) return;
        try
        {
            var f = Loc.AddUserLanguage(dlg.FileName);
            FillLanguages(f.Code);
            MessageBox.Show(this, Loc.F("Lang_Added", f.Name, f.Texts.Count, Loc.English().Count), Title, MessageBoxButton.OK, MessageBoxImage.Information);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or FormatException)
        { MessageBox.Show(this, Loc.F("Lang_Invalid", ex.Message), Title, MessageBoxButton.OK, MessageBoxImage.Error); }
    }

    private void OnLanguageChanged(object sender, SelectionChangedEventArgs e)
    {
        if (LanguageBox.SelectedItem is ComboBoxItem { Tag: string code })
            LanguageHint.Text = code == App.Settings.Language ? "" : Loc.T("Options_LanguageRestart");
    }

    // -- security --------------------------------------------------------------

    /// <summary>Defender's command-line scanner (same lookup as vdmcore).</summary>
    internal static string? DefenderPath()
    {
        try
        {
            string platform = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), @"Microsoft\Windows Defender\Platform");
            if (Directory.Exists(platform))
            {
                var best = Directory.GetDirectories(platform)
                    .Select(d => Path.Combine(d, "MpCmdRun.exe")).Where(File.Exists)
                    .OrderBy(p => Version.TryParse(new string(Path.GetFileName(Path.GetDirectoryName(p)!).TakeWhile(c => char.IsDigit(c) || c == '.').ToArray()), out var v) ? v : new Version())
                    .LastOrDefault();
                if (best is not null) return best;
            }
        }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
        string pf = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Windows Defender", "MpCmdRun.exe");
        return File.Exists(pf) ? pf : null;
    }

    private void UpdateScanState()
    {
        string p = ScanProgramBox.Text.Trim().Trim('"');
        ScanArgsBox.IsEnabled = p.Length > 0;
        if (p.Length == 0)
        {
            string? d = DefenderPath();
            ScanState.Text = d is null
                ? Loc.T("Options_DefenderMissing")
                : Loc.F("Options_DefenderUsed", d);
        }
        else ScanState.Text = File.Exists(p) ? "" : Loc.T("Options_ProgramMissing");
    }

    private void OnBrowseScanner(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFileDialog { Filter = Loc.T("Options_ExeFilter"), Title = Loc.T("Options_PickScanner") };
        if (dlg.ShowDialog(this) == true) ScanProgramBox.Text = dlg.FileName;
    }

    /// <summary>Split on spaces; double quotes group an argument.</summary>
    internal static List<string> SplitArgs(string text)
    {
        var args = new List<string>();
        var cur = new System.Text.StringBuilder();
        bool quoted = false, any = false;
        foreach (char c in text)
        {
            if (c == '"') { quoted = !quoted; any = true; }
            else if (char.IsWhiteSpace(c) && !quoted)
            {
                if (any) { args.Add(cur.ToString()); cur.Clear(); any = false; }
            }
            else { cur.Append(c); any = true; }
        }
        if (any) args.Add(cur.ToString());
        return args;
    }

    internal static string JoinArgs(IEnumerable<string> args) =>
        string.Join(" ", args.Select(a => a.Length == 0 || a.Any(char.IsWhiteSpace) ? $"\"{a}\"" : a));

    // -- updates ---------------------------------------------------------------

    internal static bool ValidUpdateUrl(string url)
    {
        if (url.Length == 0) return true;
        if (!Uri.TryCreate(url, UriKind.Absolute, out var u)) return false;
        return u.Scheme == Uri.UriSchemeHttps || (u.Scheme == Uri.UriSchemeHttp && u.IsLoopback);
    }

    private async Task RefreshUpdateStatus()
    {
        try { ShowUpdate(await App.Client.UpdateStatusAsync()); }
        catch (CoreException ex) { UpdateStateText.Text = ex.Message; }
    }

    private void ShowUpdate(UpdateStatus u)
    {
        bool busy = u.State is "checking" or "downloading" or "installing";
        if (busy) _updateTimer.Start(); else _updateTimer.Stop();
        CheckUpdateButton.IsEnabled = u.KeyConfigured && !busy;
        DownloadUpdateButton.Visibility = u.State == "available" || (u.State == "failed" && u.Latest is not null) ? Visibility.Visible : Visibility.Collapsed;
        DownloadUpdateButton.IsEnabled = !busy;
        InstallUpdateButton.Visibility = u.State == "ready" ? Visibility.Visible : Visibility.Collapsed;
        string last = u.CheckedAt > 0 ? Loc.F("Updates_LastChecked", DateTimeOffset.FromUnixTimeSeconds(u.CheckedAt).LocalDateTime.ToString("g", System.Globalization.CultureInfo.CurrentCulture)) : "";
        UpdateStateText.Text = !u.KeyConfigured
            ? Loc.F("Updates_NoKey", u.CurrentVersion)
            : u.State switch
            {
                "checking" => Loc.T("Updates_Checking"),
                "available" => Loc.F("Updates_Available", u.Latest?.Version, Fmt.Bytes(u.Latest?.Size), u.CurrentVersion) + last,
                "up_to_date" => Loc.F("Updates_UpToDate", u.CurrentVersion) + last,
                "downloading" => Loc.F("Updates_Downloading", u.Latest?.Version, u.Latest?.Size is > 0 and var size ? 100 * Math.Min(u.Downloaded, size) / size : 0),
                "ready" => (u.Error is { } why ? why + " " : "") + Loc.F("Updates_Ready", u.Latest?.Version),
                "installing" => Loc.F("Updates_Installing", u.Latest?.Version),
                "failed" => (u.Error ?? Loc.T("Updates_Failed")) + last,
                _ => Loc.F("Updates_Current", u.CurrentVersion) + last,
            };
        string notes = u.Latest is null ? "" : (u.Latest.Notes + (u.Latest.NotesUrl is { Length: > 0 } nu ? "\n\n" + Loc.F("Updates_More", nu) : "")).Trim();
        UpdateNotesBox.Text = notes;
        UpdateNotesBox.Visibility = notes.Length > 0 && u.State is "available" or "downloading" or "ready" ? Visibility.Visible : Visibility.Collapsed;
        if (!_installWhenReady || u.State == "downloading") return;
        _installWhenReady = false;
        if (u.State == "ready") OnInstallUpdate(this, new RoutedEventArgs());
    }

    private async void OnCheckUpdates(object sender, RoutedEventArgs e)
    {
        string url = UpdateUrlBox.Text.Trim();
        if (!ValidUpdateUrl(url)) { UpdateStateText.Text = Loc.T("Options_ErrUpdateUrl"); return; }
        try
        {
            // Save the address first so the check uses what is on screen.
            var cur = App.Settings.Clone();
            if (cur.Updates.Url != url || cur.Updates.AutoCheck != (UpdateAutoBox.IsChecked == true))
            {
                cur.Updates = new UpdateSettings { Url = url, AutoCheck = UpdateAutoBox.IsChecked == true, Channel = "stable" };
                App.Settings = await App.Client.SetSettingsAsync(cur);
                _s.Updates = App.Settings.Updates;
            }
            CheckUpdateButton.IsEnabled = false;
            UpdateStateText.Text = Loc.T("Updates_Checking");
            ShowUpdate(await App.Client.UpdateCheckAsync());
        }
        catch (CoreException ex) { UpdateStateText.Text = ex.Message; CheckUpdateButton.IsEnabled = true; }
    }

    private async void OnDownloadUpdate(object sender, RoutedEventArgs e)
    {
        _installWhenReady = true;
        try { ShowUpdate(await App.Client.UpdateDownloadAsync()); }
        catch (CoreException ex) { _installWhenReady = false; UpdateStateText.Text = ex.Message; }
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool AllowSetForegroundWindow(int process);

    private async void OnInstallUpdate(object sender, RoutedEventArgs e)
    {
        if (MessageBox.Show(this,
                Loc.T("Updates_InstallQuestion"),
                Loc.T("Updates_InstallTitle"), MessageBoxButton.YesNo, MessageBoxImage.Question) != MessageBoxResult.Yes) return;
        AllowSetForegroundWindow(-1); // vdmcore starts the installer: Windows' question must come to the front
        try { await App.Client.UpdateInstallAsync(); await RefreshUpdateStatus(); }
        catch (CoreException ex) { UpdateStateText.Text = ex.Message; await RefreshUpdateStatus(); }
    }
}
