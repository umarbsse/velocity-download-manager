using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>"Download File Info": category, file name, folder and note for one address.</summary>
public partial class DownloadInfoWindow : Window
{
    private readonly AddRequest _request;
    private readonly CancellationTokenSource _closed = new();
    private string _name;
    // The user changed the path or category: answers from the server no longer replace it.
    private bool _pathTouched, _categoryTouched, _filling;
    private bool _alone;

    /// <summary>The download the user started (null: later, or cancelled).</summary>
    public DownloadInfo? Started { get; private set; }

    public DownloadInfoWindow(AddRequest request)
    {
        _request = request;
        InitializeComponent();
        UrlBox.Text = request.Url;
        _name = request.FileName is { Length: > 0 } n ? n : request.Media is { } m ? VideoName(request, m) : NameFromUrl(request.Url);
        FillCategories(CategoryFor(_name));
        ShowType();
        PathBox.AddHandler(TextBoxBase.TextChangedEvent, new TextChangedEventHandler((_, _) =>
        {
            if (_filling) return;
            _pathTouched = true;
            RememberPath.Text = FolderPart(PathBox.Text);
        }));
        SizeText.Text = Loc.T("Info_AskingServer");
        Loaded += async (_, _) =>
        {
            // Alone it must not take the keyboard from the program in front.
            if (!_alone) StartButton.Focus();
            await Probe();
        };
        Closed += (_, _) => _closed.Cancel();
    }

    /// <summary>Asks in a window of its own; other windows stay usable. <see cref="Started"/> is set when it closes.</summary>
    public void ShowAlone()
    {
        _alone = true;
        Ui.StandAlone(this);
        int others = Application.Current.Windows.OfType<DownloadInfoWindow>().Count(w => w.IsVisible);
        Show();
        // Not exactly on top of the question before.
        Left += 24 * others;
        Top += 24 * others;
    }

    private void Done() { if (_alone) Close(); else DialogResult = true; }

    private void OnCancel(object sender, RoutedEventArgs e) { if (_alone) Close(); }

    private static string NameFromUrl(string url) =>
        Uri.TryCreate(url, UriKind.Absolute, out var u) && Uri.UnescapeDataString(u.Segments.LastOrDefault() ?? "").Trim('/') is { Length: > 0 } s
            ? string.Concat(s.Split(Path.GetInvalidFileNameChars())) : "";

    /// <summary>A video from the browser, until vdmcore knows its title.</summary>
    private static string VideoName(AddRequest r, MediaSelection m)
    {
        string title = string.Concat((r.PageTitle ?? "").Split(Path.GetInvalidFileNameChars())).Trim();
        string type = m.Container is { Length: > 0 } c ? c : m.AudioOnly ? "m4a" : App.Settings.Media.Container;
        return $"{(title.Length > 0 ? title : "video")}.{type}";
    }

    /// <summary>Category by file type; vdmcore decides the same way when nothing is chosen.</summary>
    private static string CategoryFor(string name)
    {
        string ext = Path.GetExtension(name).TrimStart('.');
        return App.Settings.Categories.FirstOrDefault(c => ext.Length > 0 && c.Extensions.Contains(ext, StringComparer.OrdinalIgnoreCase))?.Name ?? DownloadItem.GeneralCategory;
    }

    private string SelectedCategory => (CategoryBox.SelectedItem as ComboBoxItem)?.Tag as string ?? DownloadItem.GeneralCategory;
    private static string FolderOf(string category) => App.Settings.Categories.FirstOrDefault(c => c.Name == category)?.Folder ?? App.Settings.DefaultDir;

    private void FillCategories(string select)
    {
        _filling = true;
        CategoryBox.Items.Clear();
        foreach (var name in App.Settings.Categories.Select(c => c.Name).Prepend(DownloadItem.GeneralCategory).Distinct())
            CategoryBox.Items.Add(new ComboBoxItem { Content = DownloadItem.CategoryLabel(name), Tag = name });
        CategoryBox.SelectedItem = CategoryBox.Items.Cast<ComboBoxItem>().FirstOrDefault(i => (string)i.Tag == select) ?? CategoryBox.Items[0];
        _filling = false;
        ShowPath(_request.DestDir is { Length: > 0 } given ? given : FolderOf(SelectedCategory));
    }

    private void SelectCategory(string name)
    {
        if (CategoryBox.Items.Cast<ComboBoxItem>().FirstOrDefault(i => (string)i.Tag == name) is not { } item) return;
        _filling = true;
        CategoryBox.SelectedItem = item;
        RememberBox.Content = Loc.F("Info_Remember", DownloadItem.CategoryLabel(name));
        _filling = false;
    }

    private void ShowPath(string folder)
    {
        _filling = true;
        PathBox.Items.Clear();
        foreach (var f in UiState.Current.RecentFolders.Prepend(folder).Distinct(StringComparer.OrdinalIgnoreCase)) PathBox.Items.Add(Path.Combine(f, _name));
        PathBox.Text = Path.Combine(folder, _name);
        RememberPath.Text = folder;
        RememberBox.Content = Loc.F("Info_Remember", DownloadItem.CategoryLabel(SelectedCategory));
        _filling = false;
    }

    private static string FolderPart(string path)
    {
        try { return Path.GetDirectoryName(path.Trim()) ?? ""; } catch (ArgumentException) { return ""; }
    }

    private void ShowType() => TypeIcon.Source = FileIcons.For(_name, large: true) ?? SmallIcons.Get("Documents");

    private async Task Probe()
    {
        try
        {
            var info = await App.Client.ProbeUrlAsync(_request);
            if (_closed.IsCancellationRequested) return;
            SizeText.Text = info.Size is { } n ? Fmt.Bytes(n) : Loc.T("Progress_SizeUnknown");
            // The browser already named the file; otherwise the server knows best.
            if (_request.FileName is { Length: > 0 } || info.FileName.Length == 0) return;
            if (_pathTouched)
            {
                // Keep the user's path; only the category may still follow the file type.
                if (!_categoryTouched) SelectCategory(info.Category);
                return;
            }
            _name = info.FileName;
            ShowType();
            if (!_categoryTouched) FillCategories(info.Category.Length > 0 ? info.Category : CategoryFor(_name));
            else ShowPath(FolderPart(PathBox.Text));
        }
        catch (CoreException ex)
        {
            if (_closed.IsCancellationRequested) return;
            SizeText.Text = Loc.T("Progress_SizeUnknown");
            SizeText.ToolTip = ex.Message;
        }
    }

    private void OnCategoryChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_filling || CategoryBox.SelectedItem is null) return;
        _categoryTouched = true;
        if (PathBox.Text.Trim().Length > 0 && Path.GetFileName(PathBox.Text.Trim()) is { Length: > 0 } typed) _name = typed;
        ShowPath(FolderOf(SelectedCategory));
    }

    private async void OnNewCategory(object sender, RoutedEventArgs e)
    {
        var dlg = new CategoryWindow(null) { Owner = this };
        if (dlg.ShowDialog() != true) return;
        var s = App.Settings.Clone();
        s.Categories.Add(dlg.Result);
        try
        {
            App.Settings = await App.Client.SetSettingsAsync(s);
            _categoryTouched = true;
            FillCategories(dlg.Result.Name);
        }
        catch (CoreException ex) { ShowError(ex.Message); }
    }

    private void OnBrowse(object sender, RoutedEventArgs e)
    {
        var dlg = new Microsoft.Win32.SaveFileDialog { FileName = Path.GetFileName(PathBox.Text), OverwritePrompt = false, Title = Loc.T("Info_SaveAs") };
        if (Directory.Exists(FolderPart(PathBox.Text))) dlg.InitialDirectory = FolderPart(PathBox.Text);
        else if (Directory.Exists(App.Settings.DefaultDir)) dlg.InitialDirectory = App.Settings.DefaultDir;
        if (dlg.ShowDialog(this) == true) PathBox.Text = dlg.FileName;
    }

    private async void OnStart(object sender, RoutedEventArgs e) => await Submit(true);
    private async void OnLater(object sender, RoutedEventArgs e) => await Submit(false);

    private async Task Submit(bool start)
    {
        string path = PathBox.Text.Trim().Trim('"'), folder = FolderPart(path), name = Path.GetFileName(path);
        if (!Path.IsPathFullyQualified(folder)) { ShowError(Loc.T("AddUrl_FolderNotFull")); return; }
        string category = SelectedCategory;
        bool ownName = name.Length > 0 && (_pathTouched || _request.Media is not null || _request.FileName is { Length: > 0 } || name != NameFromUrl(_request.Url));
        var req = _request.CloneWith(r =>
        {
            r.DestDir = folder;
            r.FileName = ownName ? name : null;
            r.Start = start;
            r.Category = category;
            r.Description = DescriptionBox.Text.Trim() is { Length: > 0 } d ? d : null;
            r.Connections ??= App.Settings.DefaultConnections;
            r.AllowDuplicate = App.Settings.DuplicateAction == "add" || (r.Media is not null && r.AllowDuplicate);
        });
        IsEnabled = false;
        // The addresses of a video may still have to be read.
        string size = SizeText.Text;
        if (req.Media is not null) SizeText.Text = Loc.T("Info_AskingServer");
        try
        {
            if (RememberBox.IsChecked == true && !folder.Equals(FolderOf(category), StringComparison.OrdinalIgnoreCase))
            {
                var s = App.Settings.Clone();
                if (s.Categories.FirstOrDefault(c => c.Name == category) is { } c) c.Folder = folder; else s.DefaultDir = folder;
                App.Settings = await App.Client.SetSettingsAsync(s);
            }
            DownloadInfo info;
            try { info = await App.Client.AddAsync(req); }
            catch (CoreException ex) when (ex.Message.StartsWith(AddRequest.DuplicatePrefix, StringComparison.Ordinal))
            {
                if (MessageBox.Show(this, Loc.F("AddUrl_DuplicateQuestion", req.Url), Loc.T("AddUrl_DuplicateTitle"), MessageBoxButton.YesNo,
                        MessageBoxImage.Question, MessageBoxResult.No) != MessageBoxResult.Yes) return;
                info = await App.Client.AddAsync(req.CloneWith(r => r.AllowDuplicate = true));
            }
            var recent = UiState.Current.RecentFolders;
            recent.RemoveAll(f => f.Equals(folder, StringComparison.OrdinalIgnoreCase));
            recent.Insert(0, folder);
            if (recent.Count > 10) recent.RemoveRange(10, recent.Count - 10);
            if (start) Started = info;
            Done();
        }
        catch (CoreException ex) { ShowError(ex.Message); }
        finally { IsEnabled = true; SizeText.Text = size; }
    }

    private void ShowError(string msg)
    {
        ErrorText.Text = msg;
        ErrorText.Visibility = Visibility.Visible;
    }
}
