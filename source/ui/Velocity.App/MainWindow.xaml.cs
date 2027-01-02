using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Velocity.Core.Ipc;

namespace Velocity.App;

public partial class MainWindow : Window
{
    private enum FilterKind { All, Unfinished, Finished, Category, Queue }
    private sealed record Filter(FilterKind Kind, string? Category = null, string? Queue = null);

    private readonly BulkCollection<DownloadItem> _items = [];
    private readonly Dictionary<long, DownloadItem> _byId = [];
    private readonly Dictionary<long, ProgressWindow> _progressWindows = [];
    private GrabberWindow? _grabber;
    private readonly Dictionary<string, QueueStatus> _queueStatus = [];
    private readonly ICollectionView _view;
    private Filter _filter = new(FilterKind.All);
    private readonly UiState _ui = UiState.Current;
    /// <summary>Downloads the user started one by one: these get a "download complete" window.</summary>
    private readonly HashSet<long> _interactive = [];
    private bool _closingForShutdown;
    /// <summary>False until the window was seen once: before that it has no layout to save.</summary>
    private bool _shown;
    /// <summary>Running downloads whose window the user closed: they do not come back by themselves.</summary>
    private readonly HashSet<long> _windowClosed = [];
    private int _trayWaits;

    public MainWindow()
    {
        InitializeComponent();
        Title = Loc.T("Main_VelocityDownloadManager") + " " + typeof(App).Assembly.GetName().Version?.ToString(3);
        Grid.ItemsSource = _items;
        Lines.Attach(Grid);
        BuildToolbar();
        _view = CollectionViewSource.GetDefaultView(_items);
        _view.Filter = o => o is DownloadItem d && PassesFilter(d);
        // Newest first with a typed comparer (a SortDescription reads the
        // property through reflection on every comparison). Clicking a column
        // header replaces it with that column's sort.
        if (_view is ListCollectionView lcv) lcv.CustomSort = NewestFirst.Instance;
        else _view.SortDescriptions.Add(new SortDescription(nameof(DownloadItem.CreatedAt), ListSortDirection.Descending));
        RestoreLayout();
        ApplyTextSize(_ui.TextSize);
        BuildToolbarMenu();
        TextScale.Changed += () => ApplyTextSize(_ui.TextSize);
        Theme.Changed += () => { ApplyTextSize(_ui.TextSize); ApplyToolbar(); };
        ApplyToolbar();
        IsVisibleChanged += (_, _) =>
        {
            if (!IsVisible) return;
            _shown = true;
            if (_ui.DropTarget && _dropTarget is null) SetDropTarget(true); // closed with this window
        };
        BuildColumnsMenu();
        UpdateThemeChecks();
        _glide.Tick += OnGlide;
        Closed += (_, _) => _glide.Stop();
    }

    public async Task InitializeAsync()
    {
        App.Client.EventReceived += e => Dispatcher.InvokeAsync(() => OnCoreEvent(e));
        App.Client.Disconnected += _ => Dispatcher.InvokeAsync(OnDisconnected);
        try
        {
            await App.Client.SubscribeAsync();
            var fresh = new List<DownloadItem>();
            foreach (var d in await App.Client.ListAsync())
            {
                if (_byId.TryGetValue(d.Id, out var existing)) existing.Update(d);
                else
                {
                    var item = new DownloadItem(d);
                    _byId[d.Id] = item;
                    fresh.Add(item);
                }
            }
            _items.AddRange(fresh);
            foreach (var q in await App.Client.QueueStatusAsync()) _queueStatus[q.Id] = q;
        }
        catch (CoreException ex)
        {
            ShowError(ex.Message);
        }
        BuildCategoryTree();
        RefreshStatus();
        await ShowPendingAdds();
    }

    private bool _showingPending;

    /// <summary>Confirm downloads handed over by the browser (if any are waiting).</summary>
    private async Task ShowPendingAdds()
    {
        if (_showingPending) return;
        _showingPending = true;
        try
        {
            while (true)
            {
                List<PendingAdd> pending;
                try { pending = await App.Client.TakePendingAddsAsync(); }
                catch (CoreException) { return; }
                if (pending.Count == 0) return;
                // Videos picked in the browser: each has its own quality, so its own window.
                foreach (var video in pending.Where(p => p.Add.Media is not null)) AskAbout(video.Add);
                pending.RemoveAll(p => p.Add.Media is not null);
                if (pending.Count == 0) continue;
                if (pending.Count == 1) { AskAbout(pending[0].Add); continue; }
                var dlg = new AddUrlWindow(pending.Select(p => p.Add).ToList());
                Ui.StandAlone(dlg);
                dlg.ShowAndFollow();
                ShowStarted(dlg.Started);
            }
        }
        finally { _showingPending = false; CloseWhenUnused(); }
    }

    /// <summary>A download from another program: the question has its own window, the main window stays as it is.</summary>
    private void AskAbout(AddRequest r)
    {
        if (NeedsStreamDialog(r))
        {
            var media = new MediaWindow(r);
            Ui.StandAlone(media);
            media.ShowDialog();
            if (media.Started is { } m) ShowStarted([m]);
            return;
        }
        var dlg = new DownloadInfoWindow(r);
        dlg.Closed += (_, _) =>
        {
            if (dlg.Started is { } d) ShowStarted([d]);
            CloseWhenUnused();
        };
        dlg.ShowAlone();
    }

    /// <summary>Started without being seen: downloads that already run are listed near the clock.</summary>
    public void StartedHidden()
    {
        foreach (var d in _items.Where(i => i.IsRunning).ToList()) ListInTray(d.Id);
        CloseWhenUnused();
    }

    // -- events from vdmcore ------------------------------------------------

    private void OnCoreEvent(CoreEvent e)
    {
        switch (e)
        {
            case ProgressEvent p:
                foreach (var item in p.Items)
                    if (_byId.TryGetValue(item.Id, out var d)) d.ApplyProgress(item);
                foreach (var w in _progressWindows.Values) w.OnProgress(p);
                break;
            case ChangedEvent c:
                if (c.Download.Status == DownloadStatus.Downloading && !(_byId.TryGetValue(c.Download.Id, out var before) && before.IsRunning))
                {
                    if (before?.Status != DownloadStatus.Queued) _windowClosed.Remove(c.Download.Id);
                    ListInTray(c.Download.Id);
                }
                Upsert(c.Download);
                ShowCompleteIfWanted(c.Download);
                if (_progressWindows.TryGetValue(c.Download.Id, out var pw)) pw.OnChanged(c.Download);
                _view.Refresh();
                break;
            case RemovedEvent r:
                foreach (var id in r.Ids)
                {
                    if (_byId.Remove(id, out var d)) _items.Remove(d);
                    if (_progressWindows.TryGetValue(id, out var w)) w.Close();
                }
                break;
            case SettingsChangedEvent s:
                App.Settings = s.Settings;
                Theme.Apply(s.Settings.Theme);
                UpdateThemeChecks();
                BuildCategoryTree();
                break;
            case ShowUiEvent:
                BringToFront();
                break;
            case PendingAddEvent:
                _ = ShowPendingAdds();
                break;
            case QueuesEvent q:
                _queueStatus.Clear();
                foreach (var st in q.Queues) _queueStatus[st.Id] = st;
                UpdateQueueNodes();
                break;
            case GrabberEvent g:
                _grabber?.OnGrabber(g.Run);
                break;
            case ShutdownEvent:
                _closingForShutdown = true;
                Close();
                return;
        }
        RefreshStatus();
        if (!IsVisible && e is ChangedEvent or RemovedEvent or QueuesEvent) CloseWhenUnused();
    }

    private void OnDisconnected()
    {
        if (_closingForShutdown) return;
        _closingForShutdown = true;
        MessageBox.Show(this, Loc.T("Main_ConnectionLost"),
            Title, MessageBoxButton.OK, MessageBoxImage.Warning);
        Close();
    }

    private void Upsert(DownloadInfo d)
    {
        if (_byId.TryGetValue(d.Id, out var existing)) existing.Update(d);
        else
        {
            var item = new DownloadItem(d);
            _byId[d.Id] = item;
            _items.Add(item);
        }
    }

    public void BringToFront()
    {
        if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
        Show();
        Activate();
        Topmost = true;
        Topmost = false;
        Focus();
    }

    private void RefreshStatus()
    {
        int active = _items.Count(i => i.IsRunning);
        int queued = _items.Count(i => i.Status == DownloadStatus.Queued);
        StatusText.Text = Loc.F("Main_StatusCounts", _items.Count, active) + (queued > 0 ? Loc.F("Main_StatusQueued", queued) : "")
            + (_queueStatus.Values.Any(q => q.QuotaReached) ? Loc.T("Main_StatusQuota") : "");
        ShowTotalSpeed();
        _glide.IsEnabled = active > 0;
        CommandManager.InvalidateRequerySuggested();
    }

    private void ShowTotalSpeed()
    {
        ulong speed = (ulong)_items.Where(i => i.IsRunning).Sum(i => (double)i.Speed);
        SpeedText.Text = speed > 0 ? Loc.F("Main_TotalSpeed", Fmt.Speed(speed)) : "";
    }

    // Speeds, sizes and bars glide between vdmcore's reports; runs only while something downloads.
    private readonly DispatcherTimer _glide = new() { Interval = TimeSpan.FromMilliseconds(150) };
    private long _glideAt;

    private void OnGlide(object? sender, EventArgs e)
    {
        var now = Stopwatch.GetTimestamp();
        var passed = _glideAt == 0 ? _glide.Interval : Stopwatch.GetElapsedTime(_glideAt, now);
        if (passed > TimeSpan.FromSeconds(1)) passed = _glide.Interval; // the timer was off
        _glideAt = now;
        foreach (var i in _items) i.Advance(passed);
        foreach (var w in _progressWindows.Values) w.Advance(passed);
        ShowTotalSpeed();
    }

    // -- filtering ----------------------------------------------------------

    private bool PassesFilter(DownloadItem d)
    {
        bool ok = _filter.Kind switch
        {
            FilterKind.Unfinished => d.IsUnfinished && (_filter.Category is null || d.Category == _filter.Category),
            FilterKind.Finished => d.IsComplete && (_filter.Category is null || d.Category == _filter.Category),
            FilterKind.Category => d.Category == _filter.Category,
            FilterKind.Queue => d.QueueId == _filter.Queue && !d.IsComplete,
            _ => true,
        };
        return ok && d.Matches(SearchBox.Text);
    }

    private readonly HashSet<string> _expanded = ["all"];

    private void BuildCategoryTree()
    {
        var selected = _filter;
        CategoryTree.Items.Clear();
        TreeViewItem Node(string icon, string text, object? tag, string? group = null)
        {
            var n = new TreeViewItem { Header = new TreeNodeLabel(SmallIcons.Get(icon), text), Tag = tag, Style = (Style)FindResource("CategoryNode") };
            AutomationPropertiesHelper.SetName(n, text);
            if (group is not null)
            {
                n.IsExpanded = _expanded.Contains(group);
                n.Expanded += (_, e) => { if (e.OriginalSource == n) _expanded.Add(group); };
                n.Collapsed += (_, e) => { if (e.OriginalSource == n) _expanded.Remove(group); };
            }
            if (tag is Filter f && f == selected) n.IsSelected = true;
            return n;
        }
        var names = App.Settings.Categories.Select(c => c.Name).Concat(_items.Select(i => i.Category)).Distinct().ToList();
        void AddGroup(string icon, string text, FilterKind own, FilterKind children, string group)
        {
            var g = Node(icon, text, new Filter(own), group);
            foreach (var name in names) g.Items.Add(Node(name, DownloadItem.CategoryLabel(name), new Filter(children, name)));
            CategoryTree.Items.Add(g);
        }
        AddGroup("all", Loc.T("Main_AllDownloads"), FilterKind.All, FilterKind.Category, "all");
        AddGroup("unfinished", Loc.T("Main_Unfinished"), FilterKind.Unfinished, FilterKind.Unfinished, "unfinished");
        AddGroup("finished", Loc.T("Main_Finished"), FilterKind.Finished, FilterKind.Finished, "finished");
        CategoryTree.Items.Add(Node("grabber", Loc.T("Main_GrabberProjects"), GrabberTag));
        var queues = Node("queues", Loc.T("Main_QueuesNode"), null, "queues"); // grouping only, no filter
        foreach (var q in App.Settings.Queues)
            queues.Items.Add(Node("queue", QueueLabel(q), new Filter(FilterKind.Queue, null, q.Id)));
        CategoryTree.Items.Add(queues);
        if (CategoryTree.SelectedItem is null) _filter = new Filter(FilterKind.All);
    }

    private const string GrabberTag = "grabber";

    private void OnTreeDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (e.OriginalSource is DependencyObject o && FindParent<TreeViewItem>(o) is { Tag: GrabberTag }) { Commands.Grabber.Execute(null, this); e.Handled = true; }
    }

    // -- categories (right-click in the tree) ---------------------------------

    private async Task SaveCategories(Action<Settings> change)
    {
        var s = App.Settings.Clone();
        change(s);
        await Run(async () => App.Settings = await App.Client.SetSettingsAsync(s));
        BuildCategoryTree();
    }

    private async void OnAddCategory(object sender, RoutedEventArgs e)
    {
        var dlg = new CategoryWindow(null) { Owner = this };
        if (dlg.ShowDialog() == true) await SaveCategories(s => s.Categories.Add(dlg.Result));
    }

    private int SelectedCategory => _filter.Category is { } c ? App.Settings.Categories.FindIndex(x => x.Name == c) : -1;

    private async void OnEditCategory(object sender, RoutedEventArgs e)
    {
        int i = SelectedCategory;
        if (i < 0) return;
        var dlg = new CategoryWindow(App.Settings.Categories[i]) { Owner = this };
        if (dlg.ShowDialog() == true) await SaveCategories(s => s.Categories[i] = dlg.Result);
    }

    private async void OnDeleteCategory(object sender, RoutedEventArgs e)
    {
        int i = SelectedCategory;
        if (i < 0) return;
        if (MessageBox.Show(this, Loc.F("Main_DeleteCategoryQuestion", DownloadItem.CategoryLabel(App.Settings.Categories[i].Name)), Loc.T("Main_DeleteTitle"),
                MessageBoxButton.YesNo, MessageBoxImage.Question, MessageBoxResult.No) == MessageBoxResult.Yes)
            await SaveCategories(s => s.Categories.RemoveAt(i));
    }

    // -- parts of the window (View) --------------------------------------------

    private void SetSidebar(bool show)
    {
        if (!show && Sidebar.Visibility == Visibility.Visible && SidebarColumn.ActualWidth > 0) _ui.SidebarWidth = SidebarColumn.ActualWidth;
        _ui.HideSidebar = !show;
        CategoriesMenu.IsChecked = show;
        Sidebar.Visibility = SidebarSplitter.Visibility = show ? Visibility.Visible : Visibility.Collapsed;
        SidebarColumn.MinWidth = show ? 100 : 0;
        SidebarColumn.Width = new GridLength(show ? Math.Clamp(_ui.SidebarWidth, 100, 500) : 0);
    }

    private void OnHideCategories(object sender, RoutedEventArgs e) => SetSidebar(false);
    private void OnCategoriesMenu(object sender, RoutedEventArgs e) => SetSidebar(CategoriesMenu.IsChecked);

    private void OnStatusBarMenu(object sender, RoutedEventArgs e)
    {
        _ui.ShowStatusBar = StatusBarMenu.IsChecked;
        StatusStrip.Visibility = _ui.ShowStatusBar ? Visibility.Visible : Visibility.Collapsed;
    }

    /// <summary>View → Arrange files: sort by any shown column, or newest first.</summary>
    private void OnArrangeOpened(object sender, RoutedEventArgs e)
    {
        if (e.OriginalSource != ArrangeMenu) return;
        ArrangeMenu.Items.Clear();
        var newest = new MenuItem { Header = Loc.T("Main_ArrangeNewest"), IsCheckable = true, IsChecked = Grid.Columns.All(c => c.SortDirection is null) };
        newest.Click += (_, _) => Sort(null);
        ArrangeMenu.Items.Add(newest);
        foreach (var col in Grid.Columns.Where(c => c.Visibility == Visibility.Visible).OrderBy(c => c.DisplayIndex))
        {
            var mi = new MenuItem { Header = col.Header, IsCheckable = true, IsChecked = col.SortDirection is not null };
            mi.Click += (_, _) => Sort(col);
            ArrangeMenu.Items.Add(mi);
        }
    }

    private void Sort(DataGridColumn? col)
    {
        var dir = col?.SortDirection == ListSortDirection.Ascending ? ListSortDirection.Descending : ListSortDirection.Ascending;
        foreach (var c in Grid.Columns) c.SortDirection = null;
        _view.SortDescriptions.Clear();
        if (col is null) { if (_view is ListCollectionView l) l.CustomSort = NewestFirst.Instance; return; }
        _view.SortDescriptions.Add(new SortDescription(col.SortMemberPath, dir));
        col.SortDirection = dir;
    }

    private string QueueLabel(QueueConfig q) =>
        _queueStatus.TryGetValue(q.Id, out var st) ? Loc.F("Main_QueueLabel", q.DisplayName, Loc.T(st.Running ? "Main_QueueRunning" : "Main_QueueStopped")) : q.DisplayName;

    private string QueueDetails(QueueConfig q) =>
        _queueStatus.TryGetValue(q.Id, out var st)
            ? Loc.F("Main_QueueDetails", q.DisplayName, Loc.T(st.Running ? "Main_QueueRunning" : "Main_QueueStopped"), st.Downloading, st.Waiting)
            : q.DisplayName;

    private void UpdateQueueNodes()
    {
        foreach (TreeViewItem root in CategoryTree.Items)
            foreach (var child in root.Items.OfType<TreeViewItem>())
                if (child.Tag is Filter { Kind: FilterKind.Queue, Queue: { } id } && App.Settings.Queues.FirstOrDefault(q => q.Id == id) is { } qc)
                {
                    ((TreeNodeLabel)child.Header).Text = QueueLabel(qc);
                    child.ToolTip = QueueDetails(qc);
                    AutomationPropertiesHelper.SetName(child, QueueDetails(qc));
                }
        RefreshStatus();
    }

    /// <summary>Queue selected in the tree, or Main.</summary>
    private string SelectedQueue => _filter.Kind == FilterKind.Queue && _filter.Queue is { } id ? id : QueueConfig.Main;

    private async void OnStartQueue(object s, ExecutedRoutedEventArgs e) => await Run(() => App.Client.StartQueueAsync(SelectedQueue));
    private async void OnStopQueue(object s, ExecutedRoutedEventArgs e) => await Run(() => App.Client.StopQueueAsync(SelectedQueue));

    private void OnManageQueues(object s, ExecutedRoutedEventArgs e)
    {
        var w = new QueuesWindow(_queueStatus, SelectedQueue, _items) { Owner = this };
        w.ShowDialog();
        BuildCategoryTree();
    }

    private void OnContextOpened(object sender, RoutedEventArgs e)
    {
        MoveToMenu.Items.Clear();
        foreach (var q in App.Settings.Queues)
        {
            var mi = new MenuItem { Header = q.DisplayName };
            string id = q.Id;
            mi.Click += async (_, _) => await Run(() => App.Client.MoveToQueueAsync(Selected.Select(d => d.Id), id));
            MoveToMenu.Items.Add(mi);
        }
        MoveToMenu.IsEnabled = Grid.SelectedItems.Count > 0;
    }

    /// <summary>Downloads of the first selected item's queue, in queue order.</summary>
    private List<DownloadItem> QueueOrder(string queueId) =>
        _items.Where(i => i.QueueId == queueId && !i.IsComplete).OrderBy(i => i.Position).ToList();

    private async void OnMoveUp(object s, ExecutedRoutedEventArgs e) => await MoveBy(-1);
    private async void OnMoveDown(object s, ExecutedRoutedEventArgs e) => await MoveBy(+1);

    private async Task MoveBy(int delta)
    {
        var sel = Selected;
        if (sel.Count == 0) return;
        var order = QueueOrder(sel[0].QueueId);
        var ids = sel.Where(d => d.QueueId == sel[0].QueueId).OrderBy(d => d.Position).Select(d => d.Id).ToList();
        var rest = order.Where(d => !ids.Contains(d.Id)).ToList();
        int first = order.FindIndex(d => d.Id == ids[0]);
        if (first < 0) return;
        // Position among the remaining items after moving one step.
        int target = Math.Clamp(order.Take(first).Count(d => !ids.Contains(d.Id)) + delta, 0, rest.Count);
        long? before = target < rest.Count ? rest[target].Id : null;
        await Run(() => App.Client.ReorderAsync(ids, before));
    }

    // -- drag downloads to reorder or move between queues ----------------------------

    private const string DragFormat = "VelocityDownloadIds";
    private Point _dragStart;

    private void OnGridMouseDown(object sender, MouseButtonEventArgs e) => _dragStart = e.GetPosition(null);

    private void OnGridMouseMove(object sender, MouseEventArgs e)
    {
        if (e.LeftButton != MouseButtonState.Pressed || Grid.SelectedItems.Count == 0) return;
        var d = e.GetPosition(null) - _dragStart;
        if (Math.Abs(d.X) < SystemParameters.MinimumHorizontalDragDistance && Math.Abs(d.Y) < SystemParameters.MinimumVerticalDragDistance) return;
        if (e.OriginalSource is not DependencyObject src || FindParent<DataGridRow>(src) is null) return;
        var ids = string.Join(",", Selected.Select(x => x.Id));
        var data = new DataObject(DragFormat, ids);
        // Finished files can be dropped on a folder or another program too. Only
        // as a copy: by default Windows would move them out of their folder.
        var files = Selected.Where(x => x.IsComplete).Select(x => x.Info.FinalPath).Where(File.Exists).OfType<string>().ToArray();
        if (files.Length > 0) data.SetData(DataFormats.FileDrop, files);
        DragDrop.DoDragDrop(Grid, data, files.Length > 0 ? DragDropEffects.Copy : DragDropEffects.Move);
    }

    private static T? FindParent<T>(DependencyObject o) where T : DependencyObject
    {
        while (o is not null and not T) o = System.Windows.Media.VisualTreeHelper.GetParent(o);
        return o as T;
    }

    /// <summary>Effect for downloads dragged inside the window (see OnGridMouseMove).</summary>
    private static DragDropEffects Inside(DragEventArgs e) => e.AllowedEffects.HasFlag(DragDropEffects.Move) ? DragDropEffects.Move : DragDropEffects.Copy;

    private static List<long> DraggedIds(IDataObject data) =>
        data.GetDataPresent(DragFormat) && data.GetData(DragFormat) is string s
            ? s.Split(',', StringSplitOptions.RemoveEmptyEntries).Select(long.Parse).ToList()
            : [];

    private void OnTreeDragOver(object sender, DragEventArgs e)
    {
        bool overQueue = e.OriginalSource is DependencyObject o && FindParent<TreeViewItem>(o) is { Tag: Filter { Kind: FilterKind.Queue } };
        e.Effects = DraggedIds(e.Data).Count > 0 && overQueue ? Inside(e) : DragDropEffects.None;
        e.Handled = true;
    }

    private async void OnTreeDrop(object sender, DragEventArgs e)
    {
        var ids = DraggedIds(e.Data);
        if (ids.Count > 0 && e.OriginalSource is DependencyObject o && FindParent<TreeViewItem>(o) is { Tag: Filter { Kind: FilterKind.Queue, Queue: { } q } })
            await Run(() => App.Client.MoveToQueueAsync(ids, q));
    }

    private void OnGridDragOver(object sender, DragEventArgs e)
    {
        if (DraggedIds(e.Data).Count > 0) { e.Effects = Inside(e); e.Handled = true; }
        else OnDragOver(sender, e);
    }

    private async void OnGridDrop(object sender, DragEventArgs e)
    {
        var ids = DraggedIds(e.Data);
        if (ids.Count == 0) { OnDrop(sender, e); return; }
        e.Handled = true;
        if (e.OriginalSource is DependencyObject o && FindParent<DataGridRow>(o)?.Item is DownloadItem target && !ids.Contains(target.Id))
            await Run(() => App.Client.ReorderAsync(ids, target.Id));
    }

    private void OnCategoryChanged(object sender, RoutedPropertyChangedEventArgs<object> e)
    {
        if (e.NewValue is TreeViewItem { Tag: Filter f })
        {
            _filter = f;
            _view.Refresh();
        }
    }

    private void OnSearchChanged(object sender, TextChangedEventArgs e) => _view.Refresh();
    private void OnFind(object sender, ExecutedRoutedEventArgs e) { FindBar.Visibility = Visibility.Visible; SearchBox.Focus(); SearchBox.SelectAll(); }

    private string _lastSearch = "";

    /// <summary>F3: select the next download that matches (from the top again after the last).</summary>
    private void OnFindNext(object sender, ExecutedRoutedEventArgs e)
    {
        string text = SearchBox.Text.Trim().Length > 0 ? SearchBox.Text : _lastSearch;
        if (text.Trim().Length == 0) { Commands.Find.Execute(null, this); return; }
        int n = Grid.Items.Count, from = Grid.SelectedIndex;
        for (int i = 1; i <= n; i++)
        {
            if (Grid.Items[(from + i) % n] is not DownloadItem d || !d.Matches(text)) continue;
            Grid.SelectedItem = d;
            Grid.ScrollIntoView(d);
            return;
        }
        System.Media.SystemSounds.Beep.Play();
    }

    private void OnFont(object sender, RoutedEventArgs e) => new FontWindow { Owner = this }.ShowDialog();

    private void OnSearchKey(object sender, KeyEventArgs e) { if (e.Key == Key.Escape) { CloseFind(); e.Handled = true; } }
    private void OnCloseFind(object sender, RoutedEventArgs e) => CloseFind();
    private void CloseFind() { if (SearchBox.Text.Trim().Length > 0) _lastSearch = SearchBox.Text; SearchBox.Text = ""; FindBar.Visibility = Visibility.Collapsed; Grid.Focus(); }

    // -- selection helpers ----------------------------------------------------

    // The toolbar queries CanExecute during InitializeComponent, before Grid exists.
    private List<DownloadItem> Selected => Grid?.SelectedItems.Cast<DownloadItem>().ToList() ?? [];
    private DownloadItem? Single => Grid?.SelectedItems.Count == 1 ? Grid.SelectedItem as DownloadItem : null;

    private void OnSelectionChanged(object sender, SelectionChangedEventArgs e) => CommandManager.InvalidateRequerySuggested();
    private void CanHaveSelection(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = Grid?.SelectedItems.Count > 0;
    private void CanSingle(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = Single is not null;
    private void CanResume(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = Selected.Any(d => d.CanResume);
    private void CanPause(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = Selected.Any(d => d.CanPause);
    private void CanOpenFile(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = Single is { IsComplete: true };
    private void CanRefreshAddress(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = Single is { IsComplete: false };

    private async Task Run(Func<Task> action)
    {
        try { await action(); }
        catch (CoreException ex) { ShowError(ex.Message); }
    }

    private void ShowError(string msg) => MessageBox.Show(this, msg, Title, MessageBoxButton.OK, MessageBoxImage.Error);

    // -- commands -----------------------------------------------------------

    /// <summary>"Add URL": first the address, then the file information.</summary>
    private void OnAddUrl(object sender, ExecutedRoutedEventArgs e)
    {
        var dlg = new AddressWindow { Owner = this };
        if (dlg.ShowDialog() != true) return;
        if (dlg.Several is { } many) ShowAddDialog(many);
        else if (dlg.Request is { } r) AddOne(r);
    }

    private void OnAddBatch(object sender, ExecutedRoutedEventArgs e) => ShowAddDialog(null);

    /// <summary>One address: streams continue in the stream dialog, files in "Download File Info".</summary>
    private void AddOne(AddRequest r)
    {
        if (NeedsStreamDialog(r))
        {
            var media = new MediaWindow(r) { Owner = this };
            media.ShowDialog();
            if (media.Started is { } m) ShowStarted([m]);
            return;
        }
        var dlg = new DownloadInfoWindow(r) { Owner = this };
        dlg.ShowDialog();
        if (dlg.Started is { } d) ShowStarted([d]);
    }

    // With a quality chosen in the browser nothing is left to ask about the stream.
    private static bool NeedsStreamDialog(AddRequest r) =>
        r.Media is null && (AddUrlWindow.IsStreamManifest(r.Url) || AddUrlWindow.IsVideoPage(r.Url));

    private void ShowCompleteIfWanted(DownloadInfo d)
    {
        if (d.Status != DownloadStatus.Completed || !_interactive.Remove(d.Id)) return;
        if (_progressWindows.TryGetValue(d.Id, out var pw)) pw.Close();
        if (!App.Settings.ShowCompleteDialog || d.After.HideDialog) return;
        var done = new CompleteWindow(d);
        done.Closed += (_, _) => CloseWhenUnused();
        done.Show();
    }

    private void OnDeleteCompleted(object s, ExecutedRoutedEventArgs e)
    {
        var done = _items.Where(i => i.IsComplete).Select(i => i.Id).ToList();
        if (done.Count == 0) return;
        if (MessageBox.Show(this, Loc.T("Main_DeleteCompletedQuestion"), Loc.T("Main_DeleteTitle"), MessageBoxButton.YesNo,
                MessageBoxImage.Question, MessageBoxResult.No) != MessageBoxResult.Yes) return;
        _ = Run(() => App.Client.RemoveAsync(done, false));
    }

    private void CanDeleteCompleted(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = _items?.Any(i => i.IsComplete) == true;

    /// <summary>Opens the user's mail program with a short text; nothing is sent by Velocity.</summary>
    private void OnTellFriend(object s, ExecutedRoutedEventArgs e)
    {
        string uri = $"mailto:?subject={Uri.EscapeDataString(Loc.T("Main_VelocityDownloadManager"))}&body={Uri.EscapeDataString(Loc.T("Main_TellBody"))}";
        try { Process.Start(new ProcessStartInfo(uri) { UseShellExecute = true }); }
        catch (Win32Exception ex) { ShowError(ex.Message); }
    }

    private void OnOpenWith(object s, ExecutedRoutedEventArgs e)
    {
        if (Single?.Info.FinalPath is { } path) Shell.OpenWith(this, path);
    }

    private void OnShowDownload(object s, ExecutedRoutedEventArgs e)
    {
        if (Single is { } d) ShowProgress(d.Id);
    }

    private void OnAddMedia(object sender, ExecutedRoutedEventArgs e)
    {
        var dlg = new MediaWindow(null) { Owner = this };
        dlg.ShowDialog();
        if (dlg.Started is { } info) ShowStarted([info]);
    }

    /// <summary>One grabber window; it stays open beside the main window.</summary>
    private void OnGrabber(object sender, ExecutedRoutedEventArgs e)
    {
        if (_grabber is null)
        {
            _grabber = new GrabberWindow(_items) { Owner = this };
            _grabber.Closed += (_, _) => _grabber = null;
            _grabber.Show();
        }
        else
        {
            if (_grabber.WindowState == WindowState.Minimized) _grabber.WindowState = WindowState.Normal;
            _grabber.Activate();
        }
    }

    private void ShowAddDialog(IEnumerable<string>? urls)
    {
        if (urls?.ToList() is [var only]) { AddOne(new AddRequest { Url = only }); return; }
        var dlg = new AddUrlWindow(urls) { Owner = this };
        dlg.ShowAndFollow();
        ShowStarted(dlg.Started);
    }

    /// <summary>
    /// Opens the download window for a download the user just started, when the
    /// setting is on. Several at once (a list of links) open none: one window per
    /// file would bury the screen.
    /// </summary>
    private void ShowStarted(IReadOnlyList<DownloadInfo> started)
    {
        if (started.Count != 1) return;
        _interactive.Add(started[0].Id);
        if (!_byId.ContainsKey(started[0].Id)) Upsert(started[0]);
        // A small file can be finished before the dialog that started it is closed.
        if (_byId.TryGetValue(started[0].Id, out var now) && now.IsComplete) { ShowCompleteIfWanted(now.Info); return; }
        if (!App.Settings.ShowProgressWindow) return;
        ShowProgress(started[0].Id, started[0]);
    }

    private async void OnResume(object s, ExecutedRoutedEventArgs e)
    {
        // Like ShowStarted: no "Download complete" window for each of several files.
        var resumed = Selected.Where(d => d.CanResume).ToList();
        if (resumed.Count == 1) _interactive.Add(resumed[0].Id);
        await Run(() => App.Client.ResumeAsync(Selected.Where(d => d.CanResume).Select(d => d.Id)));
    }
    private async void OnPause(object s, ExecutedRoutedEventArgs e) =>
        await Run(() => App.Client.PauseAsync(Selected.Where(d => d.CanPause).Select(d => d.Id)));
    private async void OnResumeAll(object s, ExecutedRoutedEventArgs e) => await Run(App.Client.ResumeAllAsync);
    private void CanPauseAll(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = _items?.Any(i => i.CanPause) == true;
    private void CanResumeAll(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = _items?.Any(i => i.CanResume) == true;
    private async void OnPauseAll(object s, ExecutedRoutedEventArgs e) => await Run(App.Client.PauseAllAsync);

    private async void OnDelete(object s, ExecutedRoutedEventArgs e) => await DeleteSelected(true);
    private async void OnRemoveFromList(object s, ExecutedRoutedEventArgs e) => await DeleteSelected(false);

    private async Task DeleteSelected(bool withFiles)
    {
        var sel = Selected;
        if (sel.Count == 0) return;
        string what = sel.Count == 1 ? $"\"{sel[0].Name}\"" : Loc.F("Main_NDownloads", sel.Count);
        bool permanent = false;
        if (withFiles)
        {
            var dlg = new DeleteDialog(what) { Owner = this };
            if (dlg.ShowDialog() != true) return;
            permanent = dlg.Permanent;
        }
        else if (MessageBox.Show(this, Loc.F("Main_RemoveKeepFiles", what), Loc.T("Main_DeleteTitle"), MessageBoxButton.YesNo, MessageBoxImage.Question, MessageBoxResult.No) != MessageBoxResult.Yes)
            return;
        await Run(() => App.Client.RemoveAsync(sel.Select(d => d.Id), withFiles, permanent));
    }

    private async void OnRestart(object s, ExecutedRoutedEventArgs e)
    {
        if (Single is not { } d) return;
        if (MessageBox.Show(this, Loc.F("Main_RestartQuestion", d.Name), Loc.T("Main_RestartTitle"),
                MessageBoxButton.YesNo, MessageBoxImage.Question) == MessageBoxResult.Yes)
            await Run(() => App.Client.RestartAsync(d.Id));
    }

    private void CanMoveRename(object s, CanExecuteRoutedEventArgs e) => e.CanExecute = Single is { IsComplete: true, Info.FinalPath: not null };

    private async void OnMoveRename(object s, ExecutedRoutedEventArgs e)
    {
        if (Single is not { Info.FinalPath: { } path } d) return;
        var dlg = new InputDialog(Loc.T("Main_MoveTitle"), Loc.T("Main_MovePrompt"), path) { Owner = this };
        if (dlg.ShowDialog() != true || string.IsNullOrWhiteSpace(dlg.Value)) return;
        string target = dlg.Value.Trim().Trim('"');
        if (!Path.IsPathFullyQualified(target)) { ShowError(Loc.T("Main_MovePrompt")); return; }
        await Run(() => App.Client.MoveDownloadAsync(d.Id, Path.GetDirectoryName(target), Path.GetFileName(target)));
    }

    private void OnRefreshAddress(object s, ExecutedRoutedEventArgs e)
    {
        if (Single is { } d) new RefreshWindow(d.Info) { Owner = this }.ShowDialog();
    }

    private void OnOpenFile(object s, ExecutedRoutedEventArgs e)
    {
        if (Single is { IsComplete: true, Info.FinalPath: { } path }) Shell.Open(this, path);
    }

    private void OnOpenFolder(object s, ExecutedRoutedEventArgs e)
    {
        if (Single is { } d) Shell.OpenFolder(this, d.Info.FinalPath, d.Folder);
    }

    private void OnCopyUrl(object s, ExecutedRoutedEventArgs e)
    {
        if (e.OriginalSource is TextBox) return; // let text boxes copy text
        try { Clipboard.SetText(string.Join(Environment.NewLine, Selected.Select(d => d.Url))); }
        catch (System.Runtime.InteropServices.COMException) { }
    }

    private void OnProperties(object s, ExecutedRoutedEventArgs e)
    {
        if (Single is { } d) ShowProperties(d);
    }

    private void ShowProperties(DownloadItem d) => new PropertiesWindow(d) { Owner = this }.ShowDialog();

    private void OnGridDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (e.OriginalSource is not FrameworkElement { DataContext: DownloadItem d }) return;
        switch (App.Settings.DoubleClick)
        {
            case "properties": ShowProperties(d); break;
            case "folder": Commands.OpenFolder.Execute(null, Grid); break;
            default:
                if (d.IsComplete) Commands.OpenFile.Execute(null, Grid);
                else ShowProgress(d.Id);
                break;
        }
    }

    private void OnTextSize(object sender, RoutedEventArgs e)
    {
        if (sender is MenuItem { Tag: string t } && int.TryParse(t, out int n)) ApplyTextSize(n);
        _ui.Save();
    }

    /// <summary>Larger text in the download list and side bar (View → Text size).</summary>
    private void ApplyTextSize(int n)
    {
        n = Math.Clamp(n, 0, 2);
        _ui.TextSize = n;
        double size = TextScale.FontSize * (1 + 0.2 * n);
        Grid.FontSize = size;
        CategoryTree.FontSize = size;
        Grid.RowHeight = Math.Max(17, Math.Round(size * 1.35) + 2);
        Grid.ColumnHeaderHeight = Math.Max(25, Math.Round(size * 2.2));
        TextSize0.IsChecked = n == 0;
        TextSize1.IsChecked = n == 1;
        TextSize2.IsChecked = n == 2;
    }

    private void ShowProgress(long id, DownloadInfo? fallback = null)
    {
        if (_progressWindows.TryGetValue(id, out var existing))
        {
            existing.LeaveTray();
            if (existing.WindowState == WindowState.Minimized) existing.WindowState = WindowState.Normal;
            existing.Activate();
            return;
        }
        var info = _byId.TryGetValue(id, out var item) ? item.Info : fallback;
        if (info is null) return;
        // No owner: the window has its own taskbar button and minimizes on its own,
        // instead of hiding with (and staying above) the main window.
        var w = NewProgressWindow(info);
        if (fallback is not null && App.Settings.ProgressMinimized) w.WindowState = WindowState.Minimized;
        w.Show();
    }

    private ProgressWindow NewProgressWindow(DownloadInfo info)
    {
        long id = info.Id;
        var w = new ProgressWindow(info);
        _progressWindows[id] = w;
        w.Closed += (_, _) =>
        {
            _progressWindows.Remove(id);
            if (_byId.TryGetValue(id, out var d) && d.IsRunning) _windowClosed.Add(id);
            CloseWhenUnused();
        };
        return w;
    }

    /// <summary>
    /// A download that started by itself (a queue, several at once) is listed near the clock.
    /// One that the user started gets its window in the meantime, a small one is finished.
    /// </summary>
    private async void ListInTray(long id)
    {
        if (!App.Settings.ShowProgressWindow) return;
        _trayWaits++;
        await Task.Delay(1500);
        _trayWaits--;
        if (!_closingForShutdown && !_progressWindows.ContainsKey(id) && !_windowClosed.Contains(id)
            && _byId.TryGetValue(id, out var d) && d.IsRunning)
        {
            var w = NewProgressWindow(d.Info);
            if (!w.StartInTray()) w.Close();
        }
        CloseWhenUnused();
    }

    private void OnOptions(object s, ExecutedRoutedEventArgs e) => new OptionsWindow { Owner = this }.ShowDialog();
    private void OnCheckUpdates(object s, ExecutedRoutedEventArgs e) => new OptionsWindow("updates", checkNow: true) { Owner = this }.ShowDialog();

    private void OnCloseWindow(object s, ExecutedRoutedEventArgs e) => Close();

    private async void OnExitAll(object s, ExecutedRoutedEventArgs e)
    {
        int active = _items.Count(i => i.IsRunning || i.Status == DownloadStatus.Queued);
        string msg = active > 0
            ? Loc.F("Main_ExitWithActive", active)
            : Loc.T("Main_ExitQuestion");
        if (MessageBox.Show(this, msg, Loc.T("Main_ExitTitle"), MessageBoxButton.YesNo, MessageBoxImage.Question) != MessageBoxResult.Yes) return;
        _closingForShutdown = true;
        await Run(App.Client.ShutdownAsync);
        Close();
    }

    private void OnAbout(object s, ExecutedRoutedEventArgs e)
    {
        string ui = typeof(App).Assembly.GetName().Version?.ToString(3) ?? "?";
        MessageBox.Show(this,
            Loc.F("Main_AboutText", ui, App.Client.ServerVersion ?? "?"),
            Loc.T("Main_AboutTitle"), MessageBoxButton.OK, MessageBoxImage.Information);
    }

    // -- theme --------------------------------------------------------------

    private async void OnThemeMenu(object sender, RoutedEventArgs e)
    {
        if (sender is not MenuItem { Tag: string theme }) return;
        var s = App.Settings.Clone();
        s.Theme = theme;
        Theme.Apply(theme);
        await Run(async () => App.Settings = await App.Client.SetSettingsAsync(s));
        UpdateThemeChecks();
    }

    private void UpdateThemeChecks()
    {
        ThemeSystem.IsChecked = App.Settings.Theme == "system";
        ThemeLight.IsChecked = App.Settings.Theme == "light";
        ThemeDark.IsChecked = App.Settings.Theme == "dark";
    }

    // -- drag and drop ------------------------------------------------------

    /// <summary>Links in dropped text (also used by the drop target window).</summary>
    internal static List<string> UrlsFrom(IDataObject data)
    {
        string? text = data.GetDataPresent(DataFormats.UnicodeText) ? data.GetData(DataFormats.UnicodeText) as string
            : data.GetDataPresent(DataFormats.Text) ? data.GetData(DataFormats.Text) as string : null;
        List<string> urls;
        try { urls = AddUrlWindow.ParseUrls(text ?? "").Take(Velocity.Core.BatchPattern.MaxAddresses).ToList(); }
        catch (ArgumentException) { return []; }
        // A link dragged from Word or a mail: the text is its label, the address is in the HTML.
        if (urls.Count == 0 && data.GetDataPresent(DataFormats.Html) && data.GetData(DataFormats.Html) is string html)
            urls = Velocity.Core.ListFiles.LinksInHtml(html);
        return urls;
    }

    private void OnDragOver(object sender, DragEventArgs e)
    {
        e.Effects = UrlsFrom(e.Data).Count > 0 ? DragDropEffects.Copy : DragDropEffects.None;
        e.Handled = true;
    }

    private void OnDrop(object sender, DragEventArgs e)
    {
        var urls = UrlsFrom(e.Data);
        if (urls.Count > 0) ShowAddDialog(urls);
    }

    // -- layout persistence -------------------------------------------------

    private void RestoreLayout()
    {
        if (!double.IsNaN(_ui.Left) && !double.IsNaN(_ui.Top)
            && _ui.Left > SystemParameters.VirtualScreenLeft - 50 && _ui.Top > SystemParameters.VirtualScreenTop - 50
            && _ui.Left < SystemParameters.VirtualScreenWidth + SystemParameters.VirtualScreenLeft - 100)
        {
            WindowStartupLocation = WindowStartupLocation.Manual;
            Left = _ui.Left;
            Top = _ui.Top;
        }
        else WindowStartupLocation = WindowStartupLocation.CenterScreen;
        Width = Math.Max(MinWidth, _ui.Width);
        Height = Math.Max(MinHeight, _ui.Height);
        if (_ui.Maximized) WindowState = WindowState.Maximized;
        SetSidebar(!_ui.HideSidebar);
        StatusStrip.Visibility = _ui.ShowStatusBar ? Visibility.Visible : Visibility.Collapsed;
        StatusBarMenu.IsChecked = _ui.ShowStatusBar;
        foreach (var col in Grid.Columns)
        {
            var st = _ui.Columns.FirstOrDefault(c => c.Key == ColumnKey(col));
            if (st is null) continue;
            col.Visibility = st.Visible ? Visibility.Visible : Visibility.Collapsed;
            if (st.Width > 20) col.Width = st.Width;
        }
        // Columns without a saved place (new in this version) keep their own position.
        var ordered = Grid.Columns
            .Select((c, i) => (col: c, idx: _ui.Columns.FirstOrDefault(s => s.Key == ColumnKey(c))?.DisplayIndex ?? i, own: i))
            .OrderBy(t => t.idx).ThenBy(t => t.own).ToList();
        try { for (int i = 0; i < ordered.Count; i++) ordered[i].col.DisplayIndex = i; } catch (ArgumentOutOfRangeException) { }
    }

    // -- import / export, settings backup --------------------------------------

    private void OnImportList(object sender, RoutedEventArgs e)
    {
        var dlg = new Microsoft.Win32.OpenFileDialog { Filter = Loc.T("Main_ListFilter") };
        if (dlg.ShowDialog(this) != true) return;
        List<Velocity.Core.ListEntry> entries;
        try
        {
            if (new System.IO.FileInfo(dlg.FileName).Length > 64 * 1024 * 1024) throw new System.IO.IOException("file too large");
            entries = Velocity.Core.ListFiles.Parse(dlg.FileName, System.IO.File.ReadAllText(dlg.FileName));
        }
        catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException)
        {
            MessageBox.Show(this, ex.Message, Title, MessageBoxButton.OK, MessageBoxImage.Error);
            return;
        }
        if (entries.Count == 0)
        {
            MessageBox.Show(this, Loc.T("Main_ImportEmpty"), Title, MessageBoxButton.OK, MessageBoxImage.Information);
            return;
        }
        var requests = entries.Select(x => new AddRequest
        {
            Url = x.Url,
            Referer = x.Referer,
            UserAgent = x.UserAgent,
            Cookie = x.Cookie,
            FileName = entries.Count == 1 ? x.FileName : null,
        }).ToList();
        var add = new AddUrlWindow(requests, Loc.F("Main_ImportTitle", requests.Count)) { Owner = this };
        add.ShowAndFollow();
        ShowStarted(add.Started);
    }

    private void OnExportList(object sender, RoutedEventArgs e)
    {
        var items = Selected.Any() ? Selected.ToList() : _items.ToList();
        var dlg = new Microsoft.Win32.SaveFileDialog { Filter = Loc.T("Main_ExportFilter"), FileName = "downloads.txt" };
        if (dlg.ShowDialog(this) != true) return;
        string text = dlg.FilterIndex == 2 || dlg.FileName.EndsWith(".ef2", StringComparison.OrdinalIgnoreCase)
            ? Velocity.Core.ListFiles.WriteEf2(items.Select(d => new Velocity.Core.ListEntry(d.Url, FileName: d.Info.FileName)))
            : Velocity.Core.ListFiles.WriteText(items.Select(d => d.Url));
        try
        {
            System.IO.File.WriteAllText(dlg.FileName, text);
            MessageBox.Show(this, Loc.F("Main_ExportDone", items.Count, dlg.FileName), Title, MessageBoxButton.OK, MessageBoxImage.Information);
        }
        catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException)
        {
            MessageBox.Show(this, ex.Message, Title, MessageBoxButton.OK, MessageBoxImage.Error);
        }
    }

    private async void OnBackupSettings(object sender, RoutedEventArgs e)
    {
        var dlg = new Microsoft.Win32.SaveFileDialog { Filter = Loc.T("Main_SettingsFilter"), FileName = "velocity-settings.json" };
        if (dlg.ShowDialog(this) != true) return;
        try
        {
            var s = await App.Client.GetSettingsAsync();
            string version = typeof(App).Assembly.GetName().Version?.ToString(3) ?? "";
            System.IO.File.WriteAllText(dlg.FileName, Velocity.Core.SettingsBackup.Write(s, version));
        }
        catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException or CoreException)
        {
            MessageBox.Show(this, ex.Message, Title, MessageBoxButton.OK, MessageBoxImage.Error);
        }
    }

    private async void OnRestoreSettings(object sender, RoutedEventArgs e)
    {
        var dlg = new Microsoft.Win32.OpenFileDialog { Filter = Loc.T("Main_SettingsFilter") };
        if (dlg.ShowDialog(this) != true) return;
        Settings s;
        try { s = Velocity.Core.SettingsBackup.Read(System.IO.File.ReadAllText(dlg.FileName)); }
        catch (FormatException) { MessageBox.Show(this, Loc.T("Main_NotABackup"), Title, MessageBoxButton.OK, MessageBoxImage.Error); return; }
        catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException)
        { MessageBox.Show(this, ex.Message, Title, MessageBoxButton.OK, MessageBoxImage.Error); return; }
        if (MessageBox.Show(this, Loc.T("Main_RestoreQuestion"), Title, MessageBoxButton.YesNo, MessageBoxImage.Question, MessageBoxResult.No) != MessageBoxResult.Yes) return;
        try
        {
            App.Settings = await App.Client.SetSettingsAsync(s);
            Theme.Apply(App.Settings.Theme);
            MessageBox.Show(this, Loc.T("Main_RestoreDone"), Title, MessageBoxButton.OK, MessageBoxImage.Information);
        }
        catch (CoreException ex) { MessageBox.Show(this, ex.Message, Title, MessageBoxButton.OK, MessageBoxImage.Error); }
    }

    // -- toolbar customization ---------------------------------------------------

    private static readonly (RoutedUICommand Command, string Glyph, string Label, string Tip)[] Tools =
    [
        (Commands.AddUrl, "\uE710", "Main_AddURL", "Main_AddADownloadCtrlN"),
        (Commands.Resume, "\uE768", "Common_Resume", "Main_ResumeSelectedCtrlR"),
        (Commands.Pause, "\uE71A", "Main_Pause", "Main_PauseSelectedCtrlP"),
        (Commands.PauseAll, "\uE71A", "Main_PauseAll", "Main_PauseAllCtrlShiftP"),
        (Commands.ResumeAll, "\uE8EE", "Main_ResumeAll", "Main_ResumeAllCtrlShiftR"),
        (Commands.Delete, "\uE74D", "Main_Delete", "Main_DeleteSelectedDel"),
        (Commands.DeleteCompleted, "\uE8E6", "Tool_DeleteCompleted", "Tool_DeleteCompleted"),
        (Commands.Options, "\uE713", "Common_Options", "Main_OptionsCtrl"),
        (Commands.ManageQueues, "\uE787", "Tool_Scheduler", "Main_QueuesAndSchedulerCtrlQ"),
        (Commands.StartQueue, "\uE8FD", "Main_StartQueue", "Main_StartTheSelectedQueueMainIf"),
        (Commands.StopQueue, "\uE71A", "Main_StopQueue", "Main_StopTheSelectedQueue"),
        (Commands.Grabber, "\uE774", "Main_Grabber", "Main_SiteGrabberCtrlG"),
        (Commands.TellFriend, "\uE8E1", "Tool_TellFriend", "Tool_TellFriend"),
    ];

    private readonly Dictionary<string, Button> _queueArrows = [];

    private void BuildToolbar()
    {
        var icon = (Style)FindResource("Icon");
        var tool = (Style)FindResource("ToolButton");
        foreach (var (command, glyph, label, tip) in Tools)
        {
            var content = new StackPanel { Orientation = Orientation.Horizontal };
            content.Children.Add(new TextBlock { Style = icon, Text = glyph });
            content.Children.Add(new TextBlock { Text = Loc.T(label), TextTrimming = TextTrimming.CharacterEllipsis });
            var b = new Button { Style = tool, Command = command, Content = content, ToolTip = Loc.T(tip) };
            AutomationPropertiesHelper.SetName(b, Loc.T(label));
            System.Windows.Automation.AutomationProperties.SetAutomationId(b, "Tool" + command.Name);
            ToolbarPanel.Children.Add(b);
            if (command != Commands.StartQueue && command != Commands.StopQueue) continue;
            // The arrow beside the button: any queue, not only the selected one.
            bool start = command == Commands.StartQueue;
            var menu = new ContextMenu();
            var arrow = new Button
            {
                Style = tool, Padding = new Thickness(2, 0, 2, 0), ToolTip = Loc.T("Tool_ChooseQueue"),
                Content = new System.Windows.Shapes.Path { Data = Geometry.Parse("M0,0 H7 L3.5,4 Z") },
            };
            ((System.Windows.Shapes.Path)arrow.Content).SetBinding(System.Windows.Shapes.Shape.FillProperty, new Binding("Foreground") { Source = arrow });
            AutomationPropertiesHelper.SetName(arrow, Loc.T(label) + ": " + Loc.T("Tool_ChooseQueue"));
            arrow.Click += (_, _) =>
            {
                menu.Items.Clear();
                foreach (var q in App.Settings.Queues)
                {
                    string id = q.Id;
                    var mi = new MenuItem { Header = q.DisplayName };
                    mi.Click += async (_, _) => await Run(() => start ? App.Client.StartQueueAsync(id) : App.Client.StopQueueAsync(id));
                    menu.Items.Add(mi);
                }
                menu.PlacementTarget = b;
                menu.Placement = System.Windows.Controls.Primitives.PlacementMode.Bottom;
                menu.IsOpen = true;
            };
            ToolbarPanel.Children.Add(arrow);
            _queueArrows[command.Name] = arrow;
        }
    }

    private IEnumerable<(Button Button, string Key)> ToolbarButtons() =>
        ToolbarPanel.Children.OfType<Button>()
            .Select(b => (b, (b.Command as RoutedUICommand)?.Name ?? ""))
            .Where(t => t.Item2.Length > 0);

    /// <summary>View → Toolbar (also the toolbar's right-click menu): buttons and style.</summary>
    private void BuildToolbarMenu()
    {
        MenuItem Make()
        {
            var root = new MenuItem { Header = Loc.T("Main_Toolbar") };
            var buttons = new MenuItem { Header = Loc.T("Main_ToolbarButtons") };
            foreach (var (b, key) in ToolbarButtons())
            {
                var mi = new MenuItem { Header = System.Windows.Automation.AutomationProperties.GetName(b), IsCheckable = true, Tag = key };
                mi.Click += (_, _) =>
                {
                    _ui.HiddenButtons.Remove(key);
                    if (!mi.IsChecked) _ui.HiddenButtons.Add(key);
                    ApplyToolbar();
                    _ui.Save();
                };
                buttons.Items.Add(mi);
            }
            buttons.SubmenuOpened += (_, _) =>
            {
                foreach (MenuItem mi in buttons.Items) mi.IsChecked = !_ui.HiddenButtons.Contains((string)mi.Tag);
            };
            root.Items.Add(buttons);
            root.Items.Add(new Separator());
            string[] styles = ["Main_ToolbarIconsText", "Main_ToolbarIcons", "Main_ToolbarText", "Main_ToolbarLarge"];
            var styleItems = new List<MenuItem>();
            for (int i = 0; i < styles.Length; i++)
            {
                int n = i;
                var mi = new MenuItem { Header = Loc.T(styles[i]), IsCheckable = true };
                mi.Click += (_, _) => { _ui.ToolbarStyle = n; ApplyToolbar(); _ui.Save(); };
                styleItems.Add(mi);
                root.Items.Add(mi);
            }
            root.SubmenuOpened += (_, _) => { for (int i = 0; i < styleItems.Count; i++) styleItems[i].IsChecked = _ui.ToolbarStyle == i; };
            root.Items.Add(new Separator());
            var skin = new MenuItem { Header = Loc.T("Main_Skin") };
            skin.Items.Add(new MenuItem()); // filled when opened
            skin.SubmenuOpened += (_, e) => { if (e.OriginalSource == skin) FillSkinMenu(skin); };
            root.Items.Add(skin);
            return root;
        }
        // The View menu keeps its own item; the toolbar gets a copy as its right-click menu.
        var view = Make();
        ToolbarMenu.Items.Clear();
        foreach (var item in view.Items.Cast<object>().ToList()) { view.Items.Remove(item); ToolbarMenu.Items.Add(item); }
        var context = new ContextMenu();
        context.Items.Add(Make());
        ToolbarPanel.ContextMenu = context;
    }

    private void FillSkinMenu(MenuItem menu)
    {
        menu.Items.Clear();
        var all = SkinStore.All();
        foreach (var (skin, dir) in all)
        {
            var mi = new MenuItem
            {
                Header = skin.Author is { Length: > 0 } a && dir is not null ? $"{skin.Name} ({a})" : skin.Name,
                IsCheckable = true,
                IsChecked = skin.Id == _ui.Skin,
            };
            string id = skin.Id;
            mi.Click += (_, _) => { _ui.Skin = id; ApplyToolbar(); _ui.Save(); };
            menu.Items.Add(mi);
        }
        menu.Items.Add(new Separator());
        var install = new MenuItem { Header = Loc.T("Main_InstallSkin") };
        install.Click += (_, _) => InstallSkin();
        menu.Items.Add(install);
        var current = all.FirstOrDefault(s => s.Skin.Id == _ui.Skin);
        var remove = new MenuItem { Header = Loc.T("Main_RemoveSkin"), IsEnabled = current.Dir is not null };
        remove.Click += (_, _) =>
        {
            if (MessageBox.Show(this, Loc.F("Main_SkinRemoveQuestion", current.Skin.Name), Title, MessageBoxButton.YesNo,
                    MessageBoxImage.Question, MessageBoxResult.No) != MessageBoxResult.Yes) return;
            _ui.Skin = Velocity.Core.Skins.Classic;
            ApplyToolbar();
            try { SkinStore.Remove(current.Skin.Id); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { ShowError(ex.Message); }
            _ui.Save();
        };
        menu.Items.Add(remove);
    }

    private void InstallSkin()
    {
        var dlg = new Microsoft.Win32.OpenFileDialog { Filter = Loc.T("Main_SkinFilter") };
        if (dlg.ShowDialog(this) != true) return;
        try
        {
            var m = SkinStore.Install(dlg.FileName);
            _ui.Skin = m.Id;
            ApplyToolbar();
            _ui.Save();
        }
        catch (FormatException ex) { ShowError(Loc.F("Main_SkinInvalid", ex.Message)); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or System.IO.InvalidDataException)
        { ShowError(Loc.F("Main_SkinInvalid", ex.Message)); }
    }

    private void ApplyToolbar()
    {
        int style = Math.Clamp(_ui.ToolbarStyle, 0, 3);
        var skins = SkinStore.All();
        var (skin, skinDir) = skins.FirstOrDefault(s => s.Skin.Id == _ui.Skin);
        skin ??= skins[0].Skin;
        foreach (var (b, key) in ToolbarButtons())
        {
            b.Visibility = _ui.HiddenButtons.Contains(key) ? Visibility.Collapsed : Visibility.Visible;
            if (_queueArrows.TryGetValue(key, out var arrow)) arrow.Visibility = b.Visibility;
            if (b.Content is not StackPanel sp) continue;
            foreach (var old in sp.Children.OfType<FrameworkElement>().Where(c => c is System.Windows.Controls.Image or ToolIcon).ToList()) sp.Children.Remove(old);
            var texts = sp.Children.OfType<TextBlock>().ToList();
            if (texts.Count < 2) continue;
            var icon = texts[0];
            var label = texts[1];
            // The skin: glyph, colour or picture (the standard glyph is kept in Tag).
            icon.Tag ??= icon.Text;
            icon.Text = (string)icon.Tag;
            icon.ClearValue(TextBlock.ForegroundProperty);
            FrameworkElement? picture = null;
            double px = style == 3 ? 34 : 16;
            if (skin.Id == Velocity.Core.Skins.Classic && ToolIcon.Has(key))
                sp.Children.Insert(0, picture = new ToolIcon(key) { Width = px, Height = px });
            if (skin.Buttons.TryGetValue(key, out var look))
            {
                if (look.Glyph is { } g) icon.Text = ((char)Convert.ToInt32(g, 16)).ToString();
                if (look.Color is { } c && ColorConverter.ConvertFromString(c) is Color col) icon.Foreground = new SolidColorBrush(col);
                if (look.Image is { } img && skinDir is not null && SkinStore.LoadImage(skinDir, img) is { } src)
                {
                    picture = new System.Windows.Controls.Image { Source = src, Width = px, Height = px };
                    RenderOptions.SetBitmapScalingMode(picture, BitmapScalingMode.HighQuality);
                    sp.Children.Insert(0, picture);
                }
            }
            icon.Visibility = style == 2 || picture is not null ? Visibility.Collapsed : Visibility.Visible;
            if (picture is not null)
            {
                picture.Visibility = style == 2 ? Visibility.Collapsed : Visibility.Visible;
                picture.HorizontalAlignment = HorizontalAlignment.Center;
                picture.Margin = style == 3 ? new Thickness(0, 0, 0, 5) : style == 1 ? new Thickness(0) : new Thickness(0, 0, 6, 0);
            }
            label.Visibility = style == 1 ? Visibility.Collapsed : Visibility.Visible;
            sp.Orientation = style == 3 ? Orientation.Vertical : Orientation.Horizontal;
            icon.FontSize = style == 3 ? 24 : 15;
            icon.HorizontalAlignment = HorizontalAlignment.Center;
            icon.Margin = style == 3 ? new Thickness(0, 0, 0, 2) : style == 1 ? new Thickness(0) : new Thickness(0, 0, 6, 0);
            label.HorizontalAlignment = HorizontalAlignment.Center;
            // Large buttons: fixed width, long names cut with "…" (the tooltip has the full text).
            double wide = Math.Round(62 * TextScale.Factor);
            label.MaxWidth = style == 3 ? wide : double.PositiveInfinity;
            b.Width = style == 3 ? wide + 4 : double.NaN;
            b.Height = style == 3 ? double.NaN : 26;
            b.Padding = style == 3 ? new Thickness(0, 6, 0, 6) : new Thickness(6, 2, 6, 2);
        }
    }

    // -- floating drop target ----------------------------------------------------

    private DropTargetWindow? _dropTarget;

    private void OnDropTargetMenu(object sender, RoutedEventArgs e) => SetDropTarget(DropTargetMenu.IsChecked);

    /// <summary>Show or hide the floating drop target (remembered in ui.json).</summary>
    public void SetDropTarget(bool show)
    {
        DropTargetMenu.IsChecked = show;
        _ui.DropTarget = show;
        if (show && _dropTarget is null)
        {
            var w = new DropTargetWindow(this);
            var area = SystemParameters.WorkArea;
            bool saved = !double.IsNaN(_ui.DropLeft) && !double.IsNaN(_ui.DropTop)
                && _ui.DropLeft >= SystemParameters.VirtualScreenLeft && _ui.DropTop >= SystemParameters.VirtualScreenTop
                && _ui.DropLeft < SystemParameters.VirtualScreenLeft + SystemParameters.VirtualScreenWidth - 20
                && _ui.DropTop < SystemParameters.VirtualScreenTop + SystemParameters.VirtualScreenHeight - 20;
            w.WindowStartupLocation = WindowStartupLocation.Manual;
            w.Left = saved ? _ui.DropLeft : area.Right - 100;
            w.Top = saved ? _ui.DropTop : area.Bottom - 100;
            w.Closed += (_, _) => _dropTarget = null;
            _dropTarget = w;
            w.Show();
        }
        else if (!show && _dropTarget is { } dt)
        {
            _ui.DropLeft = dt.Left;
            _ui.DropTop = dt.Top;
            dt.Close();
        }
        _ui.Save();
    }

    /// <summary>Links dropped on the drop target: the add dialog, once the drop has finished.</summary>
    public void AddFromDropTarget(List<string> urls) =>
        Dispatcher.BeginInvoke(() => ShowAddDialog(urls));

    private void SaveLayout()
    {
        if (!_shown) return;
        var bounds = WindowState == WindowState.Normal ? new Rect(Left, Top, Width, Height) : RestoreBounds;
        _ui.Left = bounds.Left;
        _ui.Top = bounds.Top;
        _ui.Width = bounds.Width;
        _ui.Height = bounds.Height;
        _ui.Maximized = WindowState == WindowState.Maximized;
        if (!_ui.HideSidebar) _ui.SidebarWidth = SidebarColumn.ActualWidth;
        if (_dropTarget is { } dt) { _ui.DropLeft = dt.Left; _ui.DropTop = dt.Top; }
        _ui.Columns = Grid.Columns.Select(c => new UiState.ColumnState
        {
            Key = ColumnKey(c),
            Visible = c.Visibility == Visibility.Visible,
            Width = c.ActualWidth,
            DisplayIndex = c.DisplayIndex,
        }).ToList();
        _ui.Save();
    }

    /// <summary>Stable name of a column for the saved layout (headers are translated).</summary>
    private static string ColumnKey(DataGridColumn c) => c.SortMemberPath is { Length: > 0 } p ? p : c.Header?.ToString() ?? "";

    private void BuildColumnsMenu()
    {
        ColumnsMenu.Items.Clear();
        foreach (var col in Grid.Columns)
        {
            if (ColumnKey(col) == nameof(DownloadItem.Name)) continue; // always shown
            var mi = new MenuItem { Header = col.Header, IsCheckable = true, IsChecked = col.Visibility == Visibility.Visible };
            var c = col;
            mi.Click += (_, _) => c.Visibility = mi.IsChecked ? Visibility.Visible : Visibility.Collapsed;
            ColumnsMenu.Items.Add(mi);
        }
    }

    /// <summary>
    /// Something needs Velocity without its main window: a download or complete window, a question,
    /// a download the user started (its "Download complete" follows), or a queue that goes on.
    /// </summary>
    private bool InUse =>
        _showingPending || _trayWaits > 0 || _progressWindows.Count > 0
        || Application.Current.Windows.OfType<Window>().Any(w => w is CompleteWindow or DownloadInfoWindow)
        || App.Settings.ShowCompleteDialog && _interactive.Any(id => _byId.TryGetValue(id, out var d) && (d.IsRunning || d.Status == DownloadStatus.Queued))
        || App.Settings.ShowProgressWindow && _queueStatus.Values.Any(q => q is { Running: true, Waiting: > 0, QuotaReached: false });

    private bool _closeCheck;

    /// <summary>Ends Velocity a moment after the last use when its main window is not open.</summary>
    private async void CloseWhenUnused()
    {
        if (_closeCheck || IsVisible || _closingForShutdown || InUse) return;
        _closeCheck = true;
        await Task.Delay(3000);
        _closeCheck = false;
        if (IsVisible || _closingForShutdown || InUse) return;
        _closingForShutdown = true;
        Close();
    }

    private void OnClosing(object? sender, CancelEventArgs e)
    {
        SaveLayout();
        if (!_closingForShutdown && InUse)
        {
            // Download windows and the tray stay as they are: this window only goes out of sight.
            e.Cancel = true;
            Dispatcher.BeginInvoke(() =>
            {
                foreach (Window w in OwnedWindows) w.Close();
                _dropTarget?.Close();
                Hide();
            });
            return;
        }
        foreach (var w in _progressWindows.Values.ToList()) w.Close();
        _dropTarget?.Close();
    }
}

internal static class AutomationPropertiesHelper
{
    public static void SetName(DependencyObject o, string name) => System.Windows.Automation.AutomationProperties.SetName(o, name);
}

/// <summary>Icon and text of a node in the category tree.</summary>
public sealed class TreeNodeLabel(ImageSource icon, string text) : INotifyPropertyChanged
{
    public ImageSource Icon { get; } = icon;
    private string _text = text;
    public string Text
    {
        get => _text;
        set { if (_text == value) return; _text = value; PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(Text))); }
    }
    public event PropertyChangedEventHandler? PropertyChanged;
    public override string ToString() => _text;
}

/// <summary>Default order of the download list: newest first.</summary>
internal sealed class NewestFirst : System.Collections.IComparer
{
    public static readonly NewestFirst Instance = new();
    public int Compare(object? x, object? y) =>
        x is DownloadItem a && y is DownloadItem b ? b.CreatedAt.CompareTo(a.CreatedAt) is var c && c != 0 ? c : b.Id.CompareTo(a.Id) : 0;
}
