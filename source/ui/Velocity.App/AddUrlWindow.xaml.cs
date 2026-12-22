using System.IO;
using System.Windows;
using Microsoft.Win32;
using Velocity.Core.Ipc;

namespace Velocity.App;

public partial class AddUrlWindow : Window
{
    /// <summary>Hidden request data (cookies, referrer, …) for downloads handed over by the browser.</summary>
    private readonly Dictionary<string, AddRequest> _templates = new(StringComparer.Ordinal);

    /// <summary>Confirm downloads caught in the browser.</summary>
    public AddUrlWindow(IReadOnlyList<AddRequest> fromBrowser, string? title = null) : this(fromBrowser.Select(a => a.Url))
    {
        foreach (var a in fromBrowser) _templates[a.Url] = a;
        Title = title ?? (fromBrowser.Count == 1 ? Loc.T("AddUrl_FromBrowserOne") : Loc.F("AddUrl_FromBrowserMany", fromBrowser.Count));
        var first = fromBrowser.FirstOrDefault();
        if (fromBrowser.Count == 1 && first?.FileName is { Length: > 0 } name) NameBox.Text = name;
        if (first?.Referer is { Length: > 0 } r) RefererBox.Text = r;
        if (first?.PageTitle is { Length: > 0 } t) UrlCount.Text = Loc.F("AddUrl_FromPage", t);
    }

    public AddUrlWindow(IEnumerable<string>? urls)
    {
        InitializeComponent();
        foreach (var n in new uint[] { 1, 2, 4, 8, 12, 16, 24, 32 }) ConnBox.Items.Add(n);
        ConnBox.SelectedItem = ConnBox.Items.Cast<uint>().Contains(App.Settings.DefaultConnections)
            ? App.Settings.DefaultConnections : 8u;

        QueueBox.ItemsSource = App.Settings.Queues;
        QueueBox.SelectedItem = App.Settings.Queues.FirstOrDefault(q => q.Id == QueueConfig.Main) ?? App.Settings.Queues.FirstOrDefault();
        QueueBox.SelectionChanged += (_, _) => QueueHint.Text =
            QueueBox.SelectedItem is QueueConfig { Id: not QueueConfig.Main } ? Loc.T("AddUrl_QueueHint") : "";
        var initial = urls?.ToList() ?? [];
        if (initial.Count == 0 && urls is null)
        {
            // Offer a link the user just copied (read only when the dialog opens at their request).
            try
            {
                if (Clipboard.ContainsText()) initial = ParseUrls(Clipboard.GetText());
            }
            catch (System.Runtime.InteropServices.COMException) { }
            catch (ArgumentException) { } // a clipboard pattern standing for too many addresses
        }
        UrlBox.Text = string.Join(Environment.NewLine, initial);
        UrlBox.SelectAll();
        UpdateCount();
    }

    /// <summary>
    /// Extract http/https/ftp URLs, one per line or separated by whitespace;
    /// ranges such as <c>[001-120]</c> expand into a series (batch download).
    /// Throws <see cref="ArgumentException"/> when a pattern stands for too many.
    /// </summary>
    public static List<string> ParseUrls(string text) =>
        text.Split(['\r', '\n', ' ', '\t'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .SelectMany(Velocity.Core.BatchPattern.Expand)
            .Where(s => Uri.TryCreate(s, UriKind.Absolute, out var u) && u.Scheme is "http" or "https" or "ftp" && u.Host.Length > 0)
            .Distinct(StringComparer.Ordinal)
            .Take(Velocity.Core.BatchPattern.MaxAddresses + 1)
            .ToList();

    /// <summary><see cref="ParseUrls"/>, or null (and an error shown) when a pattern is too large.</summary>
    private List<string>? TryParseUrls()
    {
        try
        {
            var list = ParseUrls(UrlBox.Text);
            if (list.Count <= Velocity.Core.BatchPattern.MaxAddresses) return list;
        }
        catch (ArgumentException) { }
        ShowError(Loc.F("AddUrl_TooMany", Velocity.Core.BatchPattern.MaxAddresses));
        return null;
    }

    private void OnUrlChanged(object sender, System.Windows.Controls.TextChangedEventArgs e) => UpdateCount();

    private void UpdateCount()
    {
        int n;
        try { n = ParseUrls(UrlBox.Text).Count; }
        catch (ArgumentException) { UrlCount.Text = Loc.F("AddUrl_TooMany", Velocity.Core.BatchPattern.MaxAddresses); return; }
        UrlCount.Text = n switch { 0 => "", 1 => Loc.T("AddUrl_OneAddress"), _ => Loc.F("AddUrl_ManyAddresses", n) };
        NameBox.IsEnabled = n <= 1;
        StartButton.Content = n > 1 ? Loc.F("AddUrl_StartMany", n) : Loc.T("AddUrl_StartOne");
    }

    private void OnBrowse(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFolderDialog { Title = Loc.T("AddUrl_PickFolder") };
        if (Directory.Exists(FolderBox.Text)) dlg.InitialDirectory = FolderBox.Text;
        else if (Directory.Exists(App.Settings.DefaultDir)) dlg.InitialDirectory = App.Settings.DefaultDir;
        if (dlg.ShowDialog(this) == true) FolderBox.Text = dlg.FolderName;
    }

    private async void OnStart(object sender, RoutedEventArgs e) => await Submit(true);
    private async void OnAddPaused(object sender, RoutedEventArgs e) => await Submit(false);

    private async Task Submit(bool start)
    {
        if (TryParseUrls() is not { } urls) return;
        if (urls.Count == 0) { ShowError(Loc.T("AddUrl_NeedAddress")); return; }
        if (urls.Count == 1 && (IsStreamManifest(urls[0]) || IsVideoPage(urls[0])))
        {
            // A stream address: choose quality and format in the media dialog instead.
            var template = (_templates.GetValueOrDefault(urls[0]) ?? new AddRequest()).CloneWith(r =>
            {
                r.Url = urls[0];
                r.Referer = RefererBox.Text.Trim().Length > 0 ? RefererBox.Text.Trim() : r.Referer;
                if (NameBox.Text.Trim().Length > 0) r.PageTitle = NameBox.Text.Trim();
            });
            StreamRequest = template;
            DialogResult = false; // the owner opens the stream dialog (ShowAndFollow)
            return;
        }
        string folder = FolderBox.Text.Trim();
        if (folder.Length > 0 && !Path.IsPathFullyQualified(folder)) { ShowError(Loc.T("AddUrl_FolderNotFull")); return; }
        IsEnabled = false;
        var failures = new List<string>();
        foreach (var url in urls)
        {
            var template = _templates.GetValueOrDefault(url) ?? new AddRequest();
            string? Text(string t) => t.Trim().Length > 0 ? t.Trim() : null;
            var req = template.CloneWith(r =>
            {
                r.Url = url;
                r.DestDir = folder.Length > 0 ? folder : null;
                r.FileName = urls.Count == 1 ? Text(NameBox.Text) : template.FileName;
                r.Connections = ConnBox.SelectedItem as uint?;
                r.Checksum = Text(ChecksumBox.Text);
                r.Start = start;
                r.Referer = Text(RefererBox.Text) ?? template.Referer;
                r.Username = Text(UserBox.Text);
                r.Password = PassBox.Password.Length > 0 ? PassBox.Password : null;
                r.AllowDuplicate = false;
                r.QueueId = (QueueBox.SelectedItem as QueueConfig)?.Id;
            });
            try
            {
                var info = await App.Client.AddAsync(req);
                if (start) Started.Add(info);
            }
            catch (CoreException ex) when (ex.Message.StartsWith(AddRequest.DuplicatePrefix, StringComparison.Ordinal))
            {
                var answer = MessageBox.Show(this,
                    Loc.F("AddUrl_DuplicateQuestion", url),
                    Loc.T("AddUrl_DuplicateTitle"), MessageBoxButton.YesNo, MessageBoxImage.Question, MessageBoxResult.No);
                if (answer != MessageBoxResult.Yes) continue;
                try
                {
                    var info = await App.Client.AddAsync(req.CloneWith(r => r.AllowDuplicate = true));
                    if (start) Started.Add(info);
                }
                catch (CoreException ex2) { failures.Add($"{url}: {ex2.Message}"); }
            }
            catch (CoreException ex) { failures.Add($"{url}: {ex.Message}"); }
        }
        IsEnabled = true;
        if (failures.Count == 0) { DialogResult = true; return; }
        ShowError(string.Join(Environment.NewLine, failures));
    }

    /// <summary>Set when the address was a stream: continue in <see cref="MediaWindow"/>.</summary>
    public AddRequest? StreamRequest { get; private set; }

    /// <summary>Show the dialog; a stream address continues in the stream dialog.</summary>
    public void ShowAndFollow()
    {
        ShowDialog();
        if (StreamRequest is { } t)
        {
            var media = new MediaWindow(t) { Owner = Owner };
            media.ShowDialog();
            if (media.Started is { } info) Started.Add(info);
        }
    }

    /// <summary>Downloads the user started (not just queued or added) with this dialog.</summary>
    public List<DownloadInfo> Started { get; } = [];

    /// <summary>Pages of well-known video sites: their video is read with yt-dlp in the stream dialog.</summary>
    public static bool IsVideoPage(string url)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var u) || u.Scheme is not ("http" or "https")) return false;
        string h = u.Host.ToLowerInvariant();
        bool On(string d) => h == d || h.EndsWith("." + d, StringComparison.Ordinal);
        string p = u.AbsolutePath.ToLowerInvariant();
        return (On("youtube.com") && (p.StartsWith("/watch") || p.StartsWith("/shorts/") || p.StartsWith("/live/") || p.StartsWith("/embed/")))
            || On("youtu.be") || On("vimeo.com") || On("dailymotion.com") || On("dai.ly") || On("twitch.tv")
            || On("tiktok.com") || On("soundcloud.com") || On("bilibili.com") || On("rumble.com")
            || ((On("x.com") || On("twitter.com")) && p.Contains("/status/"))
            || (On("facebook.com") && (p.Contains("/videos/") || p.StartsWith("/watch") || p.StartsWith("/reel")))
            || (On("instagram.com") && (p.StartsWith("/reel") || p.StartsWith("/p/")));
    }

    public static bool IsStreamManifest(string url) =>
        Uri.TryCreate(url, UriKind.Absolute, out var u) &&
        (u.AbsolutePath.EndsWith(".m3u8", StringComparison.OrdinalIgnoreCase) || u.AbsolutePath.EndsWith(".mpd", StringComparison.OrdinalIgnoreCase));

    private void ShowError(string msg)
    {
        ErrorText.Text = msg;
        ErrorText.Visibility = Visibility.Visible;
    }
}
