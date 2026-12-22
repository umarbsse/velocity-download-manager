using System.ComponentModel;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using Microsoft.Win32;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>Choose quality, audio, subtitles and format for an HLS/DASH stream.</summary>
public partial class MediaWindow : Window
{
    private sealed record Format(string Id, string Label, bool AudioOnly, bool NeedsFfmpeg)
    {
        public override string ToString() => Label; // also the accessible name
    }

    public sealed class SubtitleChoice : INotifyPropertyChanged
    {
        public required string Id { get; init; }
        public required string Label { get; init; }
        private bool _selected;
        public bool Selected { get => _selected; set { _selected = value; PropertyChanged?.Invoke(this, new(nameof(Selected))); } }
        public event PropertyChangedEventHandler? PropertyChanged;
    }

    private static readonly RenditionInfo DefaultAudio = new() { Id = "", Label = Loc.T("Media_DefaultAudio") };

    private readonly AddRequest _template;
    private MediaInfo? _info;
    private string? _checkedUrl;
    /// <summary>The address is a video page read by yt-dlp (not an HLS/DASH manifest).</summary>
    private bool _site;

    public MediaWindow(AddRequest? template)
    {
        InitializeComponent();
        _template = template ?? new AddRequest();
        foreach (var n in new uint[] { 1, 2, 4, 6, 8 }) ConnBox.Items.Add(n);
        ConnBox.SelectedItem = 4u;
        UrlBox.Text = _template.Url;
        if (_template.PageTitle is { Length: > 0 } t) NameBox.Text = t;
        if (_template.Url.Length > 0) Loaded += async (_, _) => await Analyze();
    }

    private static List<Format> FormatsFor(MediaInfo info)
    {
        bool video = info.Variants.Count > 0;
        var list = new List<Format>();
        if (video)
        {
            list.Add(new("mp4", "MP4 video", false, false));
            list.Add(new("mkv", "MKV video (all subtitles)", false, false));
            list.Add(new("webm", "WebM video", false, false));
            list.Add(new("ts", "MPEG-TS video (no conversion)", false, false));
        }
        list.Add(new("m4a", "M4A audio only", true, false));
        list.Add(new("mp3", "MP3 audio only (re-encoded)", true, true));
        return list;
    }

    private void OnUrlChanged(object sender, TextChangedEventArgs e)
    {
        bool same = UrlBox.Text.Trim() == _checkedUrl;
        Choices.IsEnabled = same && _info is { Drm: false, Live: false };
        StartButton.IsEnabled = PausedButton.IsEnabled = Choices.IsEnabled;
    }

    private async void OnAnalyze(object sender, RoutedEventArgs e) => await Analyze();

    private async Task Analyze()
    {
        string url = UrlBox.Text.Trim();
        if (!Uri.TryCreate(url, UriKind.Absolute, out var u) || u.Scheme is not ("http" or "https"))
        {
            ShowError(Loc.T("Media_NeedAddress"));
            return;
        }
        HideError();
        AnalyzeButton.IsEnabled = false;
        bool site = !AddUrlWindow.IsStreamManifest(url);
        StatusText.Text = Loc.T(site ? "Media_ReadingPage" : "Media_Reading");
        try
        {
            var info = await App.Client.MediaProbeAsync(_template.CloneWith(r =>
            {
                r.Url = url;
                r.Media = site ? new MediaSelection { Source = "site" } : null;
            }));
            _site = site;
            _info = info;
            _checkedUrl = url;
            Show(info);
        }
        catch (CoreException ex)
        {
            _info = null;
            StatusText.Text = "";
            ShowError(ex.Message);
        }
        finally
        {
            AnalyzeButton.IsEnabled = true;
            OnUrlChanged(this, null!);
        }
    }

    private void Show(MediaInfo info)
    {
        string dur = info.Duration is double d ? $", {TimeSpan.FromSeconds(Math.Round(d)):g}" : "";
        if (info.Drm) { StatusText.Text = Loc.T("Media_Drm"); return; }
        if (info.Live) { StatusText.Text = Loc.T("Media_Live"); return; }
        static string N(int n, string key) => n == 1 ? Loc.T(key + "One") : Loc.F(key + "Many", n);
        if (info.Title is { Length: > 0 } title && (NameBox.Text.Length == 0 || NameBox.Text == _template.PageTitle)) NameBox.Text = title;
        if (info.Kind == "site")
            foreach (var v in info.Variants.Where(v => v.Size is > 0))
                v.Label = $"{v.Label} · {FormatSize(v.Size!.Value)}";
        StatusText.Text = Loc.F("Media_Summary", info.Kind == "site" ? info.Site ?? "Video" : info.Kind.ToUpperInvariant(), dur, N(info.Variants.Count, "Media_Qualities"),
            N(info.Audio.Count, "Media_AudioTracks"), N(info.Subtitles.Count, "Media_SubtitleTracks"));
        QualityBox.ItemsSource = info.Variants;
        QualityBox.SelectedIndex = info.Variants.Count > 0 ? 0 : -1;
        AudioBox.ItemsSource = new[] { DefaultAudio }.Concat(info.Audio).ToList();
        AudioBox.SelectedIndex = 0;
        SubsList.ItemsSource = info.Subtitles.Select(s => new SubtitleChoice { Id = s.Id, Label = s.Language is { Length: > 0 } l && !s.Label.Contains(l) ? $"{s.Label} ({l})" : s.Label }).ToList();
        var formats = FormatsFor(info);
        FormatBox.ItemsSource = formats;
        FormatBox.DisplayMemberPath = nameof(Format.Label);
        FormatBox.SelectedItem = formats.FirstOrDefault(f => f.Id == App.Settings.Media.Container) ?? formats[0];
    }

    private void OnFormatChanged(object sender, SelectionChangedEventArgs e)
    {
        if (FormatBox.SelectedItem is not Format f || _info is null) return;
        QualityBox.IsEnabled = !f.AudioOnly && _info.Variants.Count > 0;
        SubsList.IsEnabled = !f.AudioOnly;
        // MP4 from TS segments, merging tracks and MP3 all need FFmpeg; a single
        // fragmented-MP4 or TS track in its own format does not.
        FormatHint.Text = _info.FfmpegAvailable ? ""
            : f.Id == "ts" ? Loc.T("Media_NoFfmpegNeeded")
            : Loc.T("Media_NeedsFfmpeg");
    }

    private void OnBrowse(object sender, RoutedEventArgs e)
    {
        var dlg = new OpenFolderDialog { Title = Loc.T("Common_SaveToDialog") };
        if (Directory.Exists(FolderBox.Text)) dlg.InitialDirectory = FolderBox.Text;
        if (dlg.ShowDialog(this) == true) FolderBox.Text = dlg.FolderName;
    }

    private async void OnStart(object sender, RoutedEventArgs e) => await Submit(true);
    private async void OnAddPaused(object sender, RoutedEventArgs e) => await Submit(false);

    private async Task Submit(bool start)
    {
        if (_info is null || FormatBox.SelectedItem is not Format f) return;
        string folder = FolderBox.Text.Trim();
        if (folder.Length > 0 && !Path.IsPathFullyQualified(folder)) { ShowError(Loc.T("Media_FolderNotFull")); return; }
        var sel = new MediaSelection
        {
            Container = f.Id,
            AudioOnly = f.AudioOnly,
            Video = f.AudioOnly ? null : (QualityBox.SelectedItem as VariantInfo)?.Id,
            Audio = AudioBox.SelectedItem is RenditionInfo { Id.Length: > 0 } a ? a.Id : null,
            Subtitles = f.AudioOnly ? [] : (SubsList.ItemsSource as IEnumerable<SubtitleChoice> ?? []).Where(s => s.Selected).Select(s => s.Id).ToList(),
            Source = _site ? "site" : "",
        };
        var req = _template.CloneWith(r =>
        {
            r.Url = _checkedUrl ?? UrlBox.Text.Trim();
            r.DestDir = folder.Length > 0 ? folder : null;
            r.FileName = NameBox.Text.Trim().Length > 0 ? NameBox.Text.Trim() : null;
            r.Connections = ConnBox.SelectedItem as uint?;
            r.Start = start;
            r.AllowDuplicate = true;
            r.Media = sel;
        });
        IsEnabled = false;
        try
        {
            var info = await App.Client.AddAsync(req);
            if (start) Started = info;
            DialogResult = true;
        }
        catch (CoreException ex) { ShowError(ex.Message); }
        finally { IsEnabled = true; }
    }

    /// <summary>The download the user started with this dialog, if any.</summary>
    public DownloadInfo? Started { get; private set; }

    private static string FormatSize(ulong n) =>
        n >= 1 << 30 ? $"{n / (double)(1 << 30):0.0} GB" : n >= 1 << 20 ? $"{n / (double)(1 << 20):0.0} MB" : $"{n / 1024.0:0} KB";

    private void ShowError(string msg) { ErrorText.Text = msg; ErrorText.Visibility = Visibility.Visible; }
    private void HideError() => ErrorText.Visibility = Visibility.Collapsed;
}
