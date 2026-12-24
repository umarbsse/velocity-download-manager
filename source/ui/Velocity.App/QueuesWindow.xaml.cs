using System.Collections.ObjectModel;
using System.Globalization;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using Microsoft.Win32;
using Velocity.Core.Ipc;

namespace Velocity.App;

public partial class QueuesWindow : Window
{
    public static System.Windows.Media.ImageSource QueueIcon => SmallIcons.Get("queue");

    /// <summary>The date picker brings its own English placeholder and button
    /// name; replace them with ours.</summary>
    private static void LocalizeDatePicker(DatePicker p)
    {
        if (p.Template.FindName("PART_Button", p) is Button b)
            System.Windows.Automation.AutomationProperties.SetName(b, Loc.T("Queues_ShowCalendar"));
        if (p.Template.FindName("PART_TextBox", p) is System.Windows.Controls.Primitives.DatePickerTextBox tb)
        {
            // Watermark is not public; without it the English text stays (harmless).
            var prop = typeof(System.Windows.Controls.Primitives.DatePickerTextBox).GetProperty("Watermark",
                System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic);
            prop?.SetValue(tb, Loc.T("Queues_SelectDate"));
        }
    }

    private static readonly string[] DayNames = CultureInfo.CurrentCulture.DateTimeFormat.AbbreviatedDayNames; // Sunday first

    private readonly Settings _s = App.Settings.Clone();
    private readonly ObservableCollection<QueueConfig> _queues;
    private readonly Dictionary<string, QueueStatus> _status;
    private QueueConfig? _current;
    private readonly CheckBox[] _days = new CheckBox[7];
    private readonly IReadOnlyCollection<DownloadItem> _items;

    public QueuesWindow(IReadOnlyDictionary<string, QueueStatus> status, string? select, IReadOnlyCollection<DownloadItem> items)
    {
        _items = items;
        InitializeComponent();
        ClockIcon.Content = new ToolIcon("ManageQueues") { Width = 28, Height = 28 };
        DatePick.Loaded += (_, _) => LocalizeDatePicker(DatePick);
        _status = status.ToDictionary(kv => kv.Key, kv => kv.Value);
        _queues = new ObservableCollection<QueueConfig>(_s.Queues);
        QueueList.ItemsSource = _queues;
        for (int d = 0; d < 7; d++)
        {
            _days[d] = new CheckBox { Content = DayNames[d], Margin = new Thickness(0, 2, 8, 2) };
            DaysPanel.Children.Add(_days[d]);
        }
        QueueList.SelectedItem = _queues.FirstOrDefault(q => q.Id == select) ?? _queues.FirstOrDefault();
        Closing += OnClosingAsk;
    }

    private static readonly string[] Power = ["shutdown", "sleep", "hibernate"];
    private bool _loadingQueue;

    private void OnSelect(object sender, SelectionChangedEventArgs e)
    {
        if (_loadingQueue || QueueList.SelectedItem == _current) return;
        if (!Commit()) { _loadingQueue = true; QueueList.SelectedItem = _current; _loadingQueue = false; return; }
        _current = QueueList.SelectedItem as QueueConfig;
        Editor.IsEnabled = NameBox.IsEnabled = _current is not null;
        if (_current is null) return;
        var q = _current;
        NameBox.Text = q.DisplayName;
        ParallelBox.Text = q.MaxParallel.ToString();
        RetriesBox.Text = q.MaxRetries?.ToString() ?? "";
        LaunchBox.IsChecked = q.StartAtLaunch;
        bool on = q.Schedule.Enabled;
        StartAtBox.IsChecked = on && q.Schedule.StartTime.Length > 0;
        StopAtBox.IsChecked = on && q.Schedule.StopTime.Length > 0;
        StartBox.Text = q.Schedule.StartTime.Length > 0 ? q.Schedule.StartTime : "23:00";
        StopBox.Text = q.Schedule.StopTime.Length > 0 ? q.Schedule.StopTime : "07:30";
        for (int d = 0; d < 7; d++) _days[d].IsChecked = q.Schedule.Days.Count == 0 || q.Schedule.Days.Contains(d);
        DatePick.SelectedDate = DateTime.TryParseExact(q.Schedule.Date, "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out var dt) ? dt : null;
        (DatePick.SelectedDate is null ? DailyBox : DateBox).IsChecked = true;
        SyncBox.Text = (q.SyncMinutes > 0 ? q.SyncMinutes : 120).ToString();
        (q.SyncMinutes > 0 ? SyncOnBox : OnceBox).IsChecked = true;
        var all = Actions(q);
        var run = all.FirstOrDefault(a => a.Kind == "run");
        RunBox.IsChecked = run is not null;
        ProgramBox.Text = run?.Program ?? "";
        ArgsBox.Text = string.Join(Environment.NewLine, run?.Args ?? []);
        HangupBox.IsChecked = all.Any(a => a.Kind == "hangup");
        ExitBox.IsChecked = all.Any(a => a.Kind == "exit");
        var power = all.FirstOrDefault(a => Power.Contains(a.Kind));
        PowerBox.IsChecked = power is not null;
        PowerKind.SelectedIndex = Math.Max(0, Array.IndexOf(Power, power?.Kind));
        ForceBox.IsChecked = power?.Args.Contains("force") == true;
        DeleteButton.IsEnabled = q.Id != QueueConfig.Main;
        RemoveFileButton.IsEnabled = q.Id != QueueConfig.Main;
        ErrorText.Text = "";
        FillFiles();
        RefreshStatus();
    }

    private static List<AfterAction> Actions(QueueConfig q) => q.AfterMore.Prepend(q.After).Where(a => a.Kind is not ("none" or "")).ToList();

    private void RefreshStatus()
    {
        if (_current is null) return;
        bool known = _status.TryGetValue(_current.Id, out var st);
        StatusText.Text = !known ? Loc.T("Queues_NotSaved")
            : st!.Running ? Loc.F("Queues_Running", st.Downloading, st.Waiting)
            : Loc.F("Queues_Stopped", st.Waiting);
        StartButton.IsEnabled = known && !st!.Running;
        StopButton.IsEnabled = known && st!.Running;
    }

    private static bool ValidTime(string t) =>
        t.Length == 0 || TimeOnly.TryParseExact(t, "HH:mm", CultureInfo.InvariantCulture, DateTimeStyles.None, out _);

    /// <summary>Copy the editor into the selected queue. False (with a message) if invalid.</summary>
    private bool Commit()
    {
        if (_current is null) return true;
        ErrorText.Text = "";
        string start = StartAtBox.IsChecked == true ? StartBox.Text.Trim() : "", stop = StopAtBox.IsChecked == true ? StopBox.Text.Trim() : "";
        if (!uint.TryParse(ParallelBox.Text.Trim(), out uint par) || par > 32) { ErrorText.Text = Loc.T("Queues_ErrParallel"); return false; }
        if (!ValidTime(start) || !ValidTime(stop) || (StartAtBox.IsChecked == true && start.Length == 0) || (StopAtBox.IsChecked == true && stop.Length == 0))
        { ErrorText.Text = Loc.T("Queues_ErrTime"); return false; }
        uint retries = 0;
        bool ownRetries = RetriesBox.Text.Trim().Length > 0;
        if (ownRetries && (!uint.TryParse(RetriesBox.Text.Trim(), out retries) || retries > 1000)) { ErrorText.Text = Loc.T("Queues_ErrRetries"); return false; }
        uint sync = 0;
        if (SyncOnBox.IsChecked == true && (!uint.TryParse(SyncBox.Text.Trim(), out sync) || sync is 0 or > 10080)) { ErrorText.Text = Loc.T("Queues_ErrSync"); return false; }
        string program = ProgramBox.Text.Trim().Trim('"');
        if (RunBox.IsChecked == true && (!Path.IsPathFullyQualified(program) || !File.Exists(program))) { ErrorText.Text = Loc.T("Queues_ErrProgram"); return false; }
        if (StartAtBox.IsChecked == true && DateBox.IsChecked == true && DatePick.SelectedDate is null) { ErrorText.Text = Loc.T("Queues_SelectDate"); return false; }
        var q = _current;
        string name = NameBox.Text.Trim();
        if (name.Length > 0 && name != q.DisplayName) q.Name = name; // built-in names are shown translated
        q.MaxParallel = par;
        q.MaxRetries = ownRetries ? retries : null;
        q.StartAtLaunch = LaunchBox.IsChecked == true;
        var days = Enumerable.Range(0, 7).Where(d => _days[d].IsChecked == true).ToList();
        q.Schedule = new Schedule
        {
            Enabled = start.Length > 0 || stop.Length > 0,
            StartTime = start,
            StopTime = stop,
            Days = days.Count == 7 ? [] : days,
            Date = DateBox.IsChecked == true ? DatePick.SelectedDate?.ToString("yyyy-MM-dd", CultureInfo.InvariantCulture) ?? "" : "",
        };
        // Actions without a control here (notification, sound) stay as they are.
        var all = Actions(q).Where(a => a.Kind is "notify" or "sound").ToList();
        if (RunBox.IsChecked == true)
            all.Add(new AfterAction { Kind = "run", Program = program, Args = ArgsBox.Text.Split('\n').Select(a => a.Trim('\r')).Where(a => a.Length > 0).ToList() });
        if (HangupBox.IsChecked == true) all.Add(new AfterAction { Kind = "hangup" });
        if (PowerBox.IsChecked == true)
        {
            string kind = Power[Math.Max(0, PowerKind.SelectedIndex)];
            all.Add(new AfterAction { Kind = kind, Args = kind == "shutdown" && ForceBox.IsChecked == true ? ["force"] : [] });
        }
        if (ExitBox.IsChecked == true) all.Add(new AfterAction { Kind = "exit" });
        q.After = all.FirstOrDefault() ?? new AfterAction();
        q.AfterMore = all.Skip(1).ToList();
        q.SyncMinutes = sync;
        _loadingQueue = true;
        QueueList.Items.Refresh();
        _loadingQueue = false;
        return true;
    }

    private void OnBrowseProgram(object s, RoutedEventArgs e)
    {
        var dlg = new OpenFileDialog { Filter = Loc.T("Queues_ProgramFilter") };
        if (dlg.ShowDialog(this) == true) ProgramBox.Text = dlg.FileName;
    }

    // -- files in the queue --------------------------------------------------------

    private void FillFiles(IReadOnlyCollection<long>? select = null)
    {
        Files.ItemsSource = _items.Where(i => i.QueueId == _current?.Id && !i.IsComplete).OrderBy(i => i.Position).ToList();
        if (select is not null) foreach (DownloadItem i in Files.Items) if (select.Contains(i.Id)) Files.SelectedItems.Add(i);
    }

    private async Task FileAction(Func<List<long>, List<DownloadItem>, Task> action)
    {
        var all = Files.Items.Cast<DownloadItem>().ToList();
        var ids = all.Where(i => Files.SelectedItems.Contains(i)).Select(i => i.Id).ToList();
        if (ids.Count == 0) return;
        try
        {
            await action(ids, all);
            await Task.Delay(150); // the list follows vdmcore's events
            FillFiles(ids);
        }
        catch (CoreException ex) { ErrorText.Text = ex.Message; }
    }

    private async void OnFileUp(object s, RoutedEventArgs e) => await MoveFiles(-1);
    private async void OnFileDown(object s, RoutedEventArgs e) => await MoveFiles(+1);

    private Task MoveFiles(int delta) => FileAction((ids, all) =>
    {
        var rest = all.Where(i => !ids.Contains(i.Id)).ToList();
        int before = all.TakeWhile(i => i.Id != ids[0]).Count(i => !ids.Contains(i.Id));
        int target = Math.Clamp(before + delta, 0, rest.Count);
        return App.Client.ReorderAsync(ids, target < rest.Count ? rest[target].Id : null);
    });

    private async void OnFileRemove(object s, RoutedEventArgs e) => await FileAction((ids, _) => App.Client.MoveToQueueAsync(ids, QueueConfig.Main));

    private void OnAdd(object s, RoutedEventArgs e)
    {
        if (!Commit()) return;
        int n = 1;
        while (_queues.Any(q => q.Name == Loc.F("Queues_NewName", n))) n++;
        var q = new QueueConfig { Id = "", Name = Loc.F("Queues_NewName", n) };
        _queues.Add(q);
        QueueList.SelectedItem = q;
    }

    private void OnDelete(object s, RoutedEventArgs e)
    {
        if (_current is null || _current.Id == QueueConfig.Main) return;
        if (MessageBox.Show(this, Loc.F("Queues_DeleteQuestion", _current.DisplayName), Title,
                MessageBoxButton.YesNo, MessageBoxImage.Question) != MessageBoxResult.Yes) return;
        var q = _current;
        _current = null;
        _queues.Remove(q);
        QueueList.SelectedIndex = 0;
    }

    private async Task<bool> Save()
    {
        if (!Commit()) return false;
        _s.Queues = _queues.ToList();
        try
        {
            // Only the queues: other settings may have changed meanwhile.
            var s = App.Settings.Clone();
            s.Queues = _s.Queues;
            string? open = _current?.Id is { Length: > 0 } id ? id : null;
            int index = QueueList.SelectedIndex;
            App.Settings = await App.Client.SetSettingsAsync(s);
            foreach (var st in await App.Client.QueueStatusAsync()) _status[st.Id] = st;
            // Continue with the saved queues (new ones have an id now).
            _current = null;
            _queues.Clear();
            foreach (var q in App.Settings.Clone().Queues) _queues.Add(q);
            QueueList.SelectedItem = _queues.FirstOrDefault(q => q.Id == open) ?? _queues.ElementAtOrDefault(index) ?? _queues[0];
            return true;
        }
        catch (CoreException ex) { ErrorText.Text = ex.Message; return false; }
    }

    private async void OnStartNow(object s, RoutedEventArgs e)
    {
        if (_current is null || !await Save()) return;
        try
        {
            await App.Client.StartQueueAsync(_current.Id);
            foreach (var st in await App.Client.QueueStatusAsync()) _status[st.Id] = st;
            RefreshStatus();
        }
        catch (CoreException ex) { ErrorText.Text = ex.Message; }
    }

    private async void OnStopNow(object s, RoutedEventArgs e)
    {
        if (_current is null) return;
        try
        {
            await App.Client.StopQueueAsync(_current.Id);
            foreach (var st in await App.Client.QueueStatusAsync()) _status[st.Id] = st;
            RefreshStatus();
        }
        catch (CoreException ex) { ErrorText.Text = ex.Message; }
    }

    private async void OnApply(object sender, RoutedEventArgs e) => await Save();

    /// <summary>Closing with changes that were not applied: ask.</summary>
    private async void OnClosingAsk(object? sender, System.ComponentModel.CancelEventArgs e)
    {
        bool valid = Commit();
        _s.Queues = [.. _queues];
        static string Text(List<QueueConfig> q) => System.Text.Json.JsonSerializer.Serialize(q);
        if (valid && Text(_s.Queues) == Text(App.Settings.Queues)) return;
        var answer = MessageBox.Show(this, Loc.T("Sch_ApplyQuestion"), Title, MessageBoxButton.YesNoCancel, MessageBoxImage.Question);
        if (answer == MessageBoxResult.No) return;
        e.Cancel = true;
        if (answer != MessageBoxResult.Yes || !await Save()) return;
        Closing -= OnClosingAsk;
        Close();
    }
}
