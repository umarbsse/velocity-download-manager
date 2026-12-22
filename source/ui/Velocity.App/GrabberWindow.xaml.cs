using System.Collections.ObjectModel;
using System.ComponentModel;
using System.IO;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using Microsoft.Win32;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>Site grabber: projects, exploring a site, reviewing and downloading what was found.</summary>
public partial class GrabberWindow : Window
{
    private sealed record Choice(string Id, string Label)
    {
        public override string ToString() => Label;
    }

    private sealed record ProjectItem(GrabberProjectInfo Info)
    {
        public override string ToString() => Info.Project.Name;
    }

    public sealed class ResultRow : INotifyPropertyChanged
    {
        public required GrabbedFile File0 { get; init; }
        public string File => File0.LocalPath;
        public override string ToString() => $"{File}, {StatusText}";
        public string Url => File0.Url;
        public string Type => File0.Kind == "page" ? Loc.T("Grabber_KindPage") : Path.GetExtension(File0.LocalPath).TrimStart('.').ToLowerInvariant();
        public string SizeText => File0.Size is { } s ? Fmt.Bytes(s) : "";
        public ulong SizeValue => File0.Size ?? 0;
        public string StatusText => File0.Status switch
        {
            "unchanged" => Loc.T("Grabber_StUnchanged"),
            "changed" => Loc.T("Grabber_StChanged"),
            "queued" => Loc.T("Grabber_StAdded"),
            _ => Loc.T("Grabber_StNew"),
        };
        private bool _selected;
        public bool Selected { get => _selected; set { _selected = value; PropertyChanged?.Invoke(this, new(nameof(Selected))); } }
        public event PropertyChangedEventHandler? PropertyChanged;
    }

    /// <summary>What each template presets: file types, save pages, rewrite links, files from other sites.</summary>
    private static readonly Dictionary<string, (string Types, bool Pages, bool OtherSites)> Templates = new()
    {
        ["images"] = ("jpg jpeg png gif webp bmp svg avif ico", false, true),
        ["audio"] = ("mp3 m4a aac ogg oga opus wav flac wma", false, true),
        ["video"] = ("mp4 m4v webm mkv avi mov wmv flv mpg mpeg 3gp", false, true),
        ["documents"] = ("pdf doc docx xls xlsx ppt pptx odt ods odp rtf txt csv epub", false, true),
        ["site"] = ("", true, false),
    };

    private readonly ObservableCollection<ResultRow> _rows = [];
    private GrabberProject _project = new();
    private GrabberRun _run = new();
    private bool _loading;

    public GrabberWindow()
    {
        InitializeComponent();
        TemplateBox.ItemsSource = new List<Choice>
        {
            new("images", Loc.T("Grabber_TplImages")), new("audio", Loc.T("Grabber_TplAudio")), new("video", Loc.T("Grabber_TplVideo")),
            new("documents", Loc.T("Grabber_TplDocuments")), new("site", Loc.T("Grabber_TplSite")), new("custom", Loc.T("Grabber_TplCustom")),
        };
        ScopeBox.ItemsSource = new List<Choice>
        {
            new("site", Loc.T("Grabber_ScopeSite")), new("host", Loc.T("Grabber_ScopeHost")), new("list", Loc.T("Grabber_ScopeList")),
        };
        QueueBox.ItemsSource = App.Settings.Queues;
        ResultsGrid.ItemsSource = _rows;
        Loaded += async (_, _) => await Reload(null);
    }

    // -- projects ------------------------------------------------------------

    private async Task Reload(long? select)
    {
        List<GrabberProjectInfo> list;
        try { list = await App.Client.GrabberListAsync(); }
        catch (CoreException ex) { ShowError(ex.Message); return; }
        _loading = true;
        var items = list.Select(i => new ProjectItem(i)).ToList();
        ProjectBox.ItemsSource = items;
        var pick = items.FirstOrDefault(i => i.Info.Project.Id == (select ?? _project.Id)) ?? items.FirstOrDefault();
        ProjectBox.SelectedItem = pick;
        _loading = false;
        if (pick is null)
        {
            ShowProject(new GrabberProject(), new GrabberRun());
            ApplyTemplate(_project.Template);
        }
        else await Open(pick.Info);
    }

    private async void OnProjectChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading || ProjectBox.SelectedItem is not ProjectItem p) return;
        await Open(p.Info);
    }

    private async Task Open(GrabberProjectInfo info)
    {
        ShowProject(info.Project, info.Run);
        await LoadResults();
    }

    private void ShowProject(GrabberProject p, GrabberRun run)
    {
        _loading = true;
        _project = p;
        _run = run;
        UrlBox.Text = p.StartUrl;
        NameBox.Text = p.Name;
        TemplateBox.SelectedItem = ((List<Choice>)TemplateBox.ItemsSource).FirstOrDefault(c => c.Id == p.Template)
            ?? ((List<Choice>)TemplateBox.ItemsSource).Last();
        FolderBox.Text = p.DestDir;
        QueueBox.SelectedItem = App.Settings.Queues.FirstOrDefault(q => q.Id == p.QueueId) ?? App.Settings.Queues.FirstOrDefault();
        TypesBox.Text = string.Join(" ", p.FileTypes);
        IncludeBox.Text = string.Join(Environment.NewLine, p.Include);
        ExcludeBox.Text = string.Join(Environment.NewLine, p.Exclude);
        MinSizeBox.Text = p.MinSize is { } a ? (a / 1024).ToString() : "";
        MaxSizeBox.Text = p.MaxSize is { } b ? (b / 1024).ToString() : "";
        OtherSitesBox.IsChecked = p.FilesFromOtherSites;
        DepthBox.Text = p.MaxDepth.ToString();
        PagesBox.Text = p.MaxPages.ToString();
        FilesBox.Text = p.MaxFiles.ToString();
        DelayBox.Text = p.DelayMs.ToString();
        ScopeBox.SelectedItem = ((List<Choice>)ScopeBox.ItemsSource).FirstOrDefault(c => c.Id == p.Scope) ?? ((List<Choice>)ScopeBox.ItemsSource)[0];
        DomainsBox.Text = string.Join(" ", p.Domains);
        RobotsBox.IsChecked = p.RespectRobots;
        StructureBox.IsChecked = p.PreserveStructure;
        PagesBoxSave.IsChecked = p.SavePages;
        RewriteBox.IsChecked = p.RewriteLinks;
        OnlyNewBox.IsChecked = p.OnlyNew;
        RerunBox.Text = p.RerunHours.ToString();
        _loading = false;
        DeleteButton.IsEnabled = ExportButton.IsEnabled = p.Id != 0;
        UpdateScope();
        UpdateRobots();
        _rows.Clear();
        ShowRun(run);
    }

    private static List<string> Words(string s) =>
        s.Split([' ', ',', ';', '\t', '\r', '\n'], StringSplitOptions.RemoveEmptyEntries).ToList();

    private static List<string> Lines(string s) =>
        s.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries).Select(l => l.Trim()).Where(l => l.Length > 0).ToList();

    /// <summary>The form as a project, or null (after showing what is wrong).</summary>
    private GrabberProject? FromForm()
    {
        uint Num(TextBox box, string what)
        {
            if (uint.TryParse(box.Text.Trim(), out var v)) return v;
            throw new FormatException(Loc.F("Grabber_ErrWhole", what));
        }
        ulong? Kb(TextBox box, string what)
        {
            var t = box.Text.Trim();
            if (t.Length == 0) return null;
            if (ulong.TryParse(t, out var v)) return v * 1024;
            throw new FormatException(Loc.F("Grabber_ErrKb", what));
        }
        try
        {
            return new GrabberProject
            {
                Id = _project.Id,
                Name = NameBox.Text.Trim(),
                StartUrl = UrlBox.Text.Trim(),
                Template = (TemplateBox.SelectedItem as Choice)?.Id ?? "custom",
                FileTypes = Words(TypesBox.Text),
                Include = Lines(IncludeBox.Text),
                Exclude = Lines(ExcludeBox.Text),
                MinSize = Kb(MinSizeBox, Loc.T("Grabber_FieldMinSize")),
                MaxSize = Kb(MaxSizeBox, Loc.T("Grabber_FieldMaxSize")),
                FilesFromOtherSites = OtherSitesBox.IsChecked == true,
                MaxDepth = Num(DepthBox, Loc.T("Grabber_FieldDepth")),
                MaxPages = Num(PagesBox, Loc.T("Grabber_FieldPages")),
                MaxFiles = Num(FilesBox, Loc.T("Grabber_FieldFiles")),
                DelayMs = Num(DelayBox, Loc.T("Grabber_FieldDelay")),
                Scope = (ScopeBox.SelectedItem as Choice)?.Id ?? "site",
                Domains = Words(DomainsBox.Text),
                RespectRobots = RobotsBox.IsChecked == true,
                PreserveStructure = StructureBox.IsChecked == true,
                SavePages = PagesBoxSave.IsChecked == true,
                RewriteLinks = RewriteBox.IsChecked == true,
                OnlyNew = OnlyNewBox.IsChecked == true,
                RerunHours = Num(RerunBox, Loc.T("Grabber_FieldRerun")),
                DestDir = FolderBox.Text.Trim(),
                QueueId = (QueueBox.SelectedItem as QueueConfig)?.Id ?? QueueConfig.Main,
            };
        }
        catch (FormatException ex)
        {
            ShowError(ex.Message);
            return null;
        }
    }

    /// <summary>Save the form; returns the saved project id, or null.</summary>
    private async Task<long?> SaveForm()
    {
        if (FromForm() is not { } p) return null;
        try
        {
            var saved = await App.Client.GrabberSaveAsync(p);
            _project = saved;
            await Reload(saved.Id);
            return saved.Id;
        }
        catch (CoreException ex)
        {
            ShowError(ex.Message);
            return null;
        }
    }

    private void OnNew(object sender, RoutedEventArgs e)
    {
        _loading = true;
        ProjectBox.SelectedItem = null;
        _loading = false;
        ShowProject(new GrabberProject(), new GrabberRun());
        ApplyTemplate("images");
        Tabs.SelectedIndex = 0;
        UrlBox.Focus();
    }

    private async void OnSave(object sender, RoutedEventArgs e)
    {
        if (await SaveForm() is not null) StatusText.Text = Loc.T("Grabber_Saved");
    }

    private async void OnDelete(object sender, RoutedEventArgs e)
    {
        if (_project.Id == 0) return;
        if (MessageBox.Show(this, Loc.F("Grabber_DeleteQuestion", _project.Name), Title,
                MessageBoxButton.YesNo, MessageBoxImage.Question) != MessageBoxResult.Yes) return;
        try { await App.Client.GrabberDeleteAsync(_project.Id); }
        catch (CoreException ex) { ShowError(ex.Message); return; }
        _project = new GrabberProject();
        await Reload(null);
    }

    private void OnExport(object sender, RoutedEventArgs e)
    {
        if (FromForm() is not { } p) return;
        var dlg = new SaveFileDialog
        {
            Title = Loc.T("Grabber_ExportTitle"),
            Filter = Loc.T("Grabber_FileFilter"),
            FileName = (p.Name.Length > 0 ? p.Name : "project") + ".vdmgrab.json",
        };
        if (dlg.ShowDialog(this) != true) return;
        p.Id = 0;
        try { File.WriteAllText(dlg.FileName, JsonSerializer.Serialize(p, new JsonSerializerOptions(Json.Options) { WriteIndented = true })); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { ShowError(ex.Message); }
    }

    private void OnImport(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFileDialog { Title = Loc.T("Grabber_ImportTitle"), Filter = Loc.T("Grabber_FileFilterAll") };
        if (dlg.ShowDialog(this) != true) return;
        GrabberProject? p;
        try { p = JsonSerializer.Deserialize<GrabberProject>(File.ReadAllText(dlg.FileName), Json.Options); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException)
        {
            ShowError(Loc.F("Grabber_ImportFailed", ex.Message));
            return;
        }
        if (p is null) return;
        p.Id = 0;
        _loading = true;
        ProjectBox.SelectedItem = null;
        _loading = false;
        ShowProject(p, new GrabberRun());
        StatusText.Text = Loc.T("Grabber_Imported");
    }

    // -- form behaviour --------------------------------------------------------

    private void OnTemplateChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_loading && TemplateBox.SelectedItem is Choice c) ApplyTemplate(c.Id);
    }

    private void ApplyTemplate(string id)
    {
        if (!Templates.TryGetValue(id, out var t)) return;
        TypesBox.Text = t.Types;
        PagesBoxSave.IsChecked = t.Pages;
        RewriteBox.IsChecked = t.Pages;
        OtherSitesBox.IsChecked = t.OtherSites;
        _loading = true;
        TemplateBox.SelectedItem = ((List<Choice>)TemplateBox.ItemsSource).First(c => c.Id == id);
        _loading = false;
    }

    private void OnScopeChanged(object sender, SelectionChangedEventArgs e) => UpdateScope();
    private void UpdateScope() => DomainsBox.IsEnabled = (ScopeBox.SelectedItem as Choice)?.Id == "list";

    private void OnRobotsChanged(object sender, RoutedEventArgs e) => UpdateRobots();
    private void UpdateRobots() => RobotsWarning.Visibility = RobotsBox.IsChecked == true ? Visibility.Collapsed : Visibility.Visible;

    private void OnBrowse(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFolderDialog { Title = Loc.T("Common_SaveToDialog") };
        if (Directory.Exists(FolderBox.Text)) dlg.InitialDirectory = FolderBox.Text;
        if (dlg.ShowDialog(this) == true) FolderBox.Text = dlg.FolderName;
    }

    // -- running -----------------------------------------------------------------

    private async void OnExplore(object sender, RoutedEventArgs e) => await Explore(false);
    private async void OnExploreAll(object sender, RoutedEventArgs e) => await Explore(true);

    private async Task Explore(bool downloadAll)
    {
        if (await SaveForm() is not { } id) return;
        try { await App.Client.GrabberStartAsync(id, downloadAll); }
        catch (CoreException ex) { ShowError(ex.Message); return; }
        _rows.Clear();
        UpdateSelection();
    }

    private async void OnStop(object sender, RoutedEventArgs e)
    {
        if (_project.Id == 0) return;
        try { await App.Client.GrabberStopAsync(_project.Id); }
        catch (CoreException ex) { ShowError(ex.Message); }
    }

    /// <summary>Progress from vdmcore (forwarded by the main window).</summary>
    public async void OnGrabber(GrabberRun run)
    {
        if (run.ProjectId != _project.Id) return;
        bool finished = _run.State == "crawling" && run.State != "crawling";
        ShowRun(run);
        if (finished) await LoadResults();
    }

    private void ShowRun(GrabberRun run)
    {
        _run = run;
        bool crawling = run.State == "crawling";
        StopButton.IsEnabled = crawling;
        ExploreButton.IsEnabled = ExploreAllButton.IsEnabled = SaveButton.IsEnabled = !crawling;
        static string Plural(uint n, string key) => n == 1 ? Loc.T(key + "One") : Loc.F(key + "Many", n);
        string counts = Loc.F("Grabber_Counts", Plural(run.Files, "Grabber_FileCount"), Plural(run.Pages, "Grabber_Pages"))
            + (run.Errors > 0 ? Loc.F("Grabber_CountsErrors", Plural(run.Errors, "Grabber_Addresses")) : "");
        string extra = run.Message is { Length: > 0 } m ? $". {m}" : "";
        StatusText.Text = run.State switch
        {
            "crawling" => Loc.F("Grabber_RunExploring", counts) + (run.Current is { } c ? $" — {c}" : ""),
            "ready" => Loc.F("Grabber_RunReady", counts, extra),
            "downloading" => Loc.F("Grabber_RunDownloading", counts, extra),
            "stopped" => Loc.F("Grabber_RunStopped", counts, extra),
            "failed" => Loc.F("Grabber_RunFailed", run.Message),
            _ => _project.Id == 0 ? Loc.T("Grabber_RunNew") : Loc.T("Grabber_RunIdle"),
        };
        StatusText.ToolTip = StatusText.Text;
    }

    private async Task LoadResults()
    {
        if (_project.Id == 0) return;
        GrabberResults r;
        try { r = await App.Client.GrabberResultsAsync(_project.Id); }
        catch (CoreException ex) { ShowError(ex.Message); return; }
        _rows.Clear();
        foreach (var f in r.Files)
            _rows.Add(new ResultRow { File0 = f, Selected = f.Status is "found" or "changed" });
        ShowRun(r.Run);
        UpdateSelection();
    }

    private void UpdateSelection()
    {
        int n = _rows.Count(r => r.Selected);
        ulong bytes = (ulong)_rows.Where(r => r.Selected).Sum(r => (decimal)r.SizeValue);
        SelectionText.Text = _rows.Count == 0 ? "" : Loc.F("Grabber_Selected", n, _rows.Count) + (bytes > 0 ? Loc.F("Grabber_SelectedBytes", Fmt.Bytes(bytes)) : "");
        DownloadButton.IsEnabled = n > 0 && _run.State != "crawling";
    }

    private void OnCheckClick(object sender, RoutedEventArgs e) => UpdateSelection();

    private void OnSelectAll(object sender, RoutedEventArgs e) { foreach (var r in _rows) r.Selected = true; UpdateSelection(); }
    private void OnSelectNone(object sender, RoutedEventArgs e) { foreach (var r in _rows) r.Selected = false; UpdateSelection(); }

    private void OnGridKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Space || ResultsGrid.SelectedItems.Count == 0) return;
        var rows = ResultsGrid.SelectedItems.OfType<ResultRow>().ToList();
        bool on = !rows.All(r => r.Selected);
        foreach (var r in rows) r.Selected = on;
        UpdateSelection();
        e.Handled = true;
    }

    private async void OnDownload(object sender, RoutedEventArgs e)
    {
        var urls = _rows.Where(r => r.Selected).Select(r => r.Url).ToList();
        if (urls.Count == 0 || _project.Id == 0) return;
        try
        {
            var n = await App.Client.GrabberDownloadAsync(_project.Id, urls);
            await LoadResults();
            StatusText.Text = n == 1 ? Loc.T("Grabber_AddedOne") : Loc.F("Grabber_AddedMany", n);
        }
        catch (CoreException ex) { ShowError(ex.Message); }
    }

    private void OnClose(object sender, RoutedEventArgs e) => Close();

    private void ShowError(string msg) => MessageBox.Show(this, msg, Title, MessageBoxButton.OK, MessageBoxImage.Error);
}
