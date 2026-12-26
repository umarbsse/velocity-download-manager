using System.Text.Json;
using System.Text.Json.Serialization;

namespace Velocity.Core.Ipc;

// C# mirror of core/crates/vdm-proto/src/messages.rs. Property names map to
// snake_case via Json.Options. Shared fixtures in docs/ipc-fixtures are checked
// by FixtureTests.

public static class Json
{
    public static readonly JsonSerializerOptions Options = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.SnakeCaseLower,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
    };
}

public static class DownloadStatus
{
    public const string Queued = "queued";
    public const string Downloading = "downloading";
    public const string Paused = "paused";
    public const string Completed = "completed";
    public const string Failed = "failed";
}

public sealed class DownloadInfo
{
    public long Id { get; set; }
    public string Url { get; set; } = "";
    public string? FileName { get; set; }
    public string DestDir { get; set; } = "";
    public string? FinalPath { get; set; }
    public string Category { get; set; } = "";
    public string Status { get; set; } = DownloadStatus.Queued;
    public string? Error { get; set; }
    public ulong? Total { get; set; }
    public ulong Downloaded { get; set; }
    public ulong Speed { get; set; }
    public uint Connections { get; set; }
    public uint MaxConnections { get; set; }
    public bool Resumable { get; set; }
    public long CreatedAt { get; set; }
    public long? CompletedAt { get; set; }
    public ulong? SpeedLimit { get; set; }
    public string QueueId { get; set; } = "main";
    public long Position { get; set; }
    /// <summary>A streaming-media (HLS/DASH) download.</summary>
    public bool Media { get; set; }
    public string? Note { get; set; }
    public string? Referer { get; set; }
    /// <summary>The user's own note.</summary>
    public string Description { get; set; } = "";
    /// <summary>Unix seconds of the last start.</summary>
    public long? LastTryAt { get; set; }
    public AfterDownload After { get; set; } = new();
}

/// <summary>"Options on completion" of one download.</summary>
public sealed class AfterDownload
{
    /// <summary>Do not show the "download complete" window; run <see cref="Actions"/> instead.</summary>
    public bool HideDialog { get; set; }
    public List<AfterAction> Actions { get; set; } = [];
}

/// <summary>What the server says about an address (probe_url).</summary>
public sealed class UrlInfo
{
    public string FileName { get; set; } = "";
    public ulong? Size { get; set; }
    public string? ContentType { get; set; }
    public string Category { get; set; } = "";
}

public sealed class ProgressItem
{
    public long Id { get; set; }
    public string Status { get; set; } = "";
    public string? FileName { get; set; }
    public ulong Downloaded { get; set; }
    public ulong? Total { get; set; }
    public ulong Speed { get; set; }
    public uint Connections { get; set; }
}

public sealed class SegmentInfo
{
    public ulong Start { get; set; }
    public ulong? End { get; set; }
    public ulong Pos { get; set; }
    public bool Active { get; set; }
}

public sealed class DownloadDetail
{
    public DownloadInfo Info { get; set; } = new();
    public List<SegmentInfo> Segments { get; set; } = [];
    public string? FinalUrl { get; set; }
    public string? ContentType { get; set; }
    public string? Etag { get; set; }
    public string? LastModified { get; set; }
    public string? Checksum { get; set; }
    public string? Referer { get; set; }
}

public sealed class Category
{
    public string Name { get; set; } = "";
    public List<string> Extensions { get; set; } = [];
    public string Folder { get; set; } = "";
    /// <summary>Sites whose downloads go to this category whatever their type.</summary>
    public List<string> Sites { get; set; } = [];
}

public sealed class Settings
{
    public uint MaxParallel { get; set; } = 4;
    public uint DefaultConnections { get; set; } = 8;
    public string DefaultDir { get; set; } = "";
    public string? TempDir { get; set; }
    public List<Category> Categories { get; set; } = [];
    public bool NotifyOnComplete { get; set; } = true;
    /// <summary>Open the download window when the user starts a download.</summary>
    public bool ShowProgressWindow { get; set; } = true;
    public bool ProgressMinimized { get; set; }
    public bool ShowCompleteDialog { get; set; } = true;
    /// <summary>An address already in the list: "ask" or "add" again.</summary>
    public string DuplicateAction { get; set; } = "ask";
    /// <summary>User-Agent for downloads added by hand; empty = Velocity's own.</summary>
    public string UserAgent { get; set; } = "";
    /// <summary>Double-click on a download: "open", "properties" or "folder".</summary>
    public string DoubleClick { get; set; } = "open";
    /// <summary>Remove finished downloads from the list after this many days (0 = keep).</summary>
    public uint HistoryDays { get; set; }
    public bool MarkOfTheWeb { get; set; } = true;
    public uint ConnectTimeoutSecs { get; set; } = 30;
    public uint MaxRetries { get; set; } = 20;
    public string Theme { get; set; } = "system";
    /// <summary>Display language code; empty = Windows language.</summary>
    public string Language { get; set; } = "";
    public bool StartWithWindows { get; set; }
    public BrowserSettings Browser { get; set; } = new();
    public NetworkSettings Network { get; set; } = new();
    public List<QueueConfig> Queues { get; set; } = [];
    public QuotaSettings Quota { get; set; } = new();
    public bool ClipboardMonitor { get; set; }
    public bool PreventSleep { get; set; } = true;
    public MediaSettings Media { get; set; } = new();
    public UpdateSettings Updates { get; set; } = new();
    public ScanSettings Scan { get; set; } = new();
    public SoundSettings Sounds { get; set; } = new();
    public DialupSettings Dialup { get; set; } = new();

    public Settings Clone() => JsonSerializer.Deserialize<Settings>(JsonSerializer.Serialize(this, Json.Options), Json.Options)!;
}

public sealed class SoundEvent
{
    public bool Enabled { get; set; }
    public string File { get; set; } = "";
}

public sealed class SoundSettings
{
    public SoundEvent Complete { get; set; } = new();
    public SoundEvent Failed { get; set; } = new();
    public SoundEvent QueueStarted { get; set; } = new();
    public SoundEvent QueueFinished { get; set; } = new();
}

public sealed class DialupSettings
{
    public bool Enabled { get; set; }
    public string Entry { get; set; } = "";
    public string Username { get; set; } = "";
    /// <summary>0 = keep trying.</summary>
    public uint Attempts { get; set; } = 3;
    public uint IntervalSecs { get; set; } = 30;
}

public sealed class UpdateSettings
{
    public bool AutoCheck { get; set; }
    public string Url { get; set; } = "";
    public string Channel { get; set; } = "stable";
}

public sealed class ScanSettings
{
    public bool Enabled { get; set; }
    /// <summary>Full path of the scanner; empty = Microsoft Defender.</summary>
    public string Program { get; set; } = "";
    /// <summary>Arguments; <c>{file}</c> is replaced by the file's path.</summary>
    public List<string> Args { get; set; } = [];
}

public sealed class UpdateOffer
{
    public string Version { get; set; } = "";
    public long PublishedAt { get; set; }
    public string Notes { get; set; } = "";
    public string? NotesUrl { get; set; }
    public ulong Size { get; set; }
}

public sealed class UpdateStatus
{
    public string CurrentVersion { get; set; } = "";
    public bool KeyConfigured { get; set; }
    /// <summary>idle | checking | available | up_to_date | downloading | ready | failed</summary>
    public string State { get; set; } = "idle";
    public long CheckedAt { get; set; }
    public UpdateOffer? Latest { get; set; }
    public string? Error { get; set; }
    public ulong Downloaded { get; set; }
}

public sealed class MediaSettings
{
    public string FfmpegPath { get; set; } = "";
    public string Container { get; set; } = "mp4";
    public bool ShowPanel { get; set; } = true;
    public string YtdlpPath { get; set; } = "";
    public bool UseYtdlp { get; set; } = true;
    public ulong PanelMinKb { get; set; } = 512;
    public bool PanelAudio { get; set; } = true;
    /// <summary>File types the browser panel offers for a stream; empty = <see cref="Container"/>.</summary>
    public List<string> PanelTypes { get; set; } = [];
    /// <summary>Types of direct media files the panel does not offer.</summary>
    public List<string> PanelHidden { get; set; } = [];
}

/// <summary>yt-dlp helper state (mirror of vdm_proto::YtdlpStatus).</summary>
public sealed class YtdlpStatus
{
    public string? Path { get; set; }
    public string? Version { get; set; }
    public string? JsRuntime { get; set; }
}

public sealed class VariantInfo
{
    public string Id { get; set; } = "";
    public string Label { get; set; } = "";
    public uint? Width { get; set; }
    public uint? Height { get; set; }
    public ulong Bandwidth { get; set; }
    public string? Codecs { get; set; }
    public ulong? Size { get; set; }
}

public sealed class RenditionInfo
{
    public string Id { get; set; } = "";
    public string Label { get; set; } = "";
    public string? Language { get; set; }
}

public sealed class MediaInfo
{
    public string Kind { get; set; } = "";
    public string? Title { get; set; }
    public string? Site { get; set; }
    public bool Drm { get; set; }
    public bool Live { get; set; }
    public double? Duration { get; set; }
    public List<VariantInfo> Variants { get; set; } = [];
    public List<RenditionInfo> Audio { get; set; } = [];
    public List<RenditionInfo> Subtitles { get; set; } = [];
    public bool FfmpegAvailable { get; set; }
}

/// <summary>Site grabber project (mirror of vdm_proto::GrabberProject).</summary>
public sealed class GrabberProject
{
    public long Id { get; set; }
    public string Name { get; set; } = "";
    public string StartUrl { get; set; } = "";
    public string Template { get; set; } = "images";
    public List<string> FileTypes { get; set; } = [];
    public List<string> Include { get; set; } = [];
    public List<string> Exclude { get; set; } = [];
    public ulong? MinSize { get; set; }
    public ulong? MaxSize { get; set; }
    public uint MaxDepth { get; set; } = 2;
    public uint MaxPages { get; set; } = 200;
    public uint MaxFiles { get; set; } = 1000;
    public uint DelayMs { get; set; } = 500;
    public bool RespectRobots { get; set; } = true;
    public string Scope { get; set; } = "site";
    public List<string> Domains { get; set; } = [];
    public bool FilesFromOtherSites { get; set; } = true;
    public bool SavePages { get; set; }
    public bool RewriteLinks { get; set; }
    public bool PreserveStructure { get; set; } = true;
    public string DestDir { get; set; } = "";
    public bool OnlyNew { get; set; } = true;
    public uint RerunHours { get; set; }
    public string QueueId { get; set; } = "main";
    /// <summary>When to explore and download, and when to stop.</summary>
    public Schedule Schedule { get; set; } = new();
    /// <summary>Done after the last file of a run.</summary>
    public List<AfterAction> After { get; set; } = [];
}

/// <summary>A cookie of the user's sign-in on a site (kept in memory by vdmcore).</summary>
public sealed class SiteCookie
{
    public string Name { get; set; } = "";
    public string Value { get; set; } = "";
    public string Domain { get; set; } = "";
    public string Path { get; set; } = "/";
    public bool Secure { get; set; }
    /// <summary>Unix time; null = until the browser closes.</summary>
    public long? Expires { get; set; }
}

public sealed class GrabbedFile
{
    public string Url { get; set; } = "";
    public string Referer { get; set; } = "";
    public string Kind { get; set; } = "file";
    public string? ContentType { get; set; }
    public ulong? Size { get; set; }
    public string LocalPath { get; set; } = "";
    public string Status { get; set; } = "found";
    public long? DownloadId { get; set; }
}

public sealed class GrabberRun
{
    public long ProjectId { get; set; }
    public string State { get; set; } = "idle";
    public uint Pages { get; set; }
    public uint Files { get; set; }
    public uint Errors { get; set; }
    public uint PagesWaiting { get; set; }
    public uint Depth { get; set; }
    public ulong Bytes { get; set; }
    public string? Current { get; set; }
    public string? Message { get; set; }
    public long? StartedAt { get; set; }
    public long? FinishedAt { get; set; }
}

public sealed class GrabberProjectInfo
{
    public GrabberProject Project { get; set; } = new();
    public GrabberRun Run { get; set; } = new();
    public bool SignedIn { get; set; }
}

public sealed class GrabberResults
{
    public GrabberRun Run { get; set; } = new();
    public List<GrabbedFile> Files { get; set; } = [];
}

public sealed class MediaSelection
{
    public string? Video { get; set; }
    public string? Audio { get; set; }
    public List<string> Subtitles { get; set; } = [];
    public string Container { get; set; } = "";
    public bool AudioOnly { get; set; }
    /// <summary>"site": a video page read by yt-dlp; empty: an HLS/DASH manifest.</summary>
    public string Source { get; set; } = "";
}

public sealed class BrowserSettings
{
    public bool Enabled { get; set; } = true;
    public List<string> Extensions { get; set; } = [];
    public List<string> ExcludedSites { get; set; } = [];
    public List<string> IncludedSites { get; set; } = [];
    public ulong MinSizeKb { get; set; }
    public bool ConfirmDialog { get; set; } = true;
    public bool SendCookies { get; set; }
    /// <summary>"alt", "ctrl", "shift" or empty.</summary>
    public string BypassKey { get; set; } = "alt";
    public string ForceKey { get; set; } = "";
    /// <summary>Of "link", "media", "selection", "all".</summary>
    public List<string> HiddenMenus { get; set; } = [];
    public bool SelectionButton { get; set; } = true;
    public bool UseBrowserProxy { get; set; }
}

public sealed class QueueConfig
{
    public override string ToString() => DisplayName;
    /// <summary>Name as shown: the built-in queues are translated by the UI.</summary>
    [System.Text.Json.Serialization.JsonIgnore]
    public string DisplayName => DataNames.Translate(Name);
    public const string Main = "main";
    public const string Sync = "sync";
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    public uint MaxParallel { get; set; }
    public Schedule Schedule { get; set; } = new();
    public AfterAction After { get; set; } = new();
    public List<AfterAction> AfterMore { get; set; } = [];
    public bool StartAtLaunch { get; set; }
    public uint SyncMinutes { get; set; }
    /// <summary>Retries after errors in this queue; null = the general setting.</summary>
    public uint? MaxRetries { get; set; }
}

public sealed class Schedule
{
    public bool Enabled { get; set; }
    public string StartTime { get; set; } = "";
    public string StopTime { get; set; } = "";
    /// <summary>0 = Sunday … 6 = Saturday; empty = every day.</summary>
    public List<int> Days { get; set; } = [];
    /// <summary>yyyy-MM-dd for a one-time schedule; empty = repeat.</summary>
    public string Date { get; set; } = "";
}

public sealed class AfterAction
{
    public string Kind { get; set; } = "none";
    public string Program { get; set; } = "";
    public List<string> Args { get; set; } = [];
}

public sealed class QuotaSettings
{
    public bool Enabled { get; set; }
    public ulong Megabytes { get; set; } = 1024;
    public uint Hours { get; set; } = 1;
}

public sealed class QueueStatus
{
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    public bool Running { get; set; }
    public uint Downloading { get; set; }
    public uint Waiting { get; set; }
    public bool QuotaReached { get; set; }
}

public sealed class NetworkSettings
{
    public ulong GlobalSpeedLimitKbps { get; set; }
    public uint MaxConnectionsPerHost { get; set; } = 16;
    public string ProxyMode { get; set; } = "system";
    public string ProxyUrl { get; set; } = "";
    public string ProxyUsername { get; set; } = "";
    public List<string> ProxyBypass { get; set; } = ["<local>"];
    public List<SiteLogin> SiteLogins { get; set; } = [];
    public List<HostLimit> HostLimits { get; set; } = [];
}

public sealed class HostLimit
{
    public string Host { get; set; } = "";
    public uint Connections { get; set; }
}

public sealed class SiteLogin
{
    public string Host { get; set; } = "";
    public string Username { get; set; } = "";
}

public sealed class PendingAdd
{
    public ulong PendingId { get; set; }
    public AddRequest Add { get; set; } = new();
}

public sealed class AddRequest
{
    public string Url { get; set; } = "";
    public string? DestDir { get; set; }
    public string? FileName { get; set; }
    public uint? Connections { get; set; }
    public string? Checksum { get; set; }
    public bool Start { get; set; } = true;
    public string? Referer { get; set; }
    public string? Cookie { get; set; }
    public string? UserAgent { get; set; }
    /// <summary>Pairs of [name, value].</summary>
    public List<string[]> Headers { get; set; } = [];
    public string? Username { get; set; }
    public string? Password { get; set; }
    public bool AllowDuplicate { get; set; }
    public string? PageTitle { get; set; }
    public string? QueueId { get; set; }
    /// <summary>Set when <see cref="Url"/> is an HLS/DASH manifest.</summary>
    public MediaSelection? Media { get; set; }
    /// <summary>Category the user picked; null = by type and site.</summary>
    public string? Category { get; set; }
    /// <summary>What the browser extension read from the video page; handed back unchanged.</summary>
    public string? PageMedia { get; set; }
    public string? Description { get; set; }
    /// <summary>The browser's proxy, "scheme://host:port".</summary>
    public string? Proxy { get; set; }
    public AfterDownload? After { get; set; }

    /// <summary>Error prefix vdmcore uses for an address already in the list.</summary>
    public const string DuplicatePrefix = "duplicate:";

    public AddRequest CloneWith(Action<AddRequest> change)
    {
        var c = (AddRequest)MemberwiseClone();
        c.Headers = [.. Headers];
        change(c);
        return c;
    }
}

/// <summary>Display names for names vdmcore creates in English (default categories and
/// queues). Set by the UI; the stored names never change.</summary>
public static class DataNames
{
    public static Func<string, string> Translate { get; set; } = s => s;
}

/// <summary>Events pushed by vdmcore.</summary>
public abstract record CoreEvent;
public sealed record ProgressEvent(IReadOnlyList<ProgressItem> Items) : CoreEvent;
public sealed record ChangedEvent(DownloadInfo Download) : CoreEvent;
public sealed record RemovedEvent(IReadOnlyList<long> Ids) : CoreEvent;
public sealed record SettingsChangedEvent(Settings Settings) : CoreEvent;
public sealed record ShowUiEvent : CoreEvent;
public sealed record PendingAddEvent : CoreEvent;
public sealed record QueuesEvent(IReadOnlyList<QueueStatus> Queues) : CoreEvent;
public sealed record GrabberEvent(GrabberRun Run) : CoreEvent;
public sealed record UpdateEvent(UpdateStatus Status) : CoreEvent;
public sealed record ShutdownEvent : CoreEvent;

public static class ServerMessages
{
    /// <summary>Parse an event payload; returns null for unknown event kinds (forward compatible).</summary>
    public static CoreEvent? ParseEvent(JsonElement root)
    {
        string? kind = root.TryGetProperty("event", out var e) ? e.GetString() : null;
        return kind switch
        {
            "progress" => new ProgressEvent(root.GetProperty("items").Deserialize<List<ProgressItem>>(Json.Options) ?? []),
            "changed" => new ChangedEvent(root.GetProperty("download").Deserialize<DownloadInfo>(Json.Options)!),
            "removed" => new RemovedEvent(root.GetProperty("ids").Deserialize<List<long>>(Json.Options) ?? []),
            "settings_changed" => new SettingsChangedEvent(root.GetProperty("settings").Deserialize<Settings>(Json.Options)!),
            "show_ui" => new ShowUiEvent(),
            "pending_add" => new PendingAddEvent(),
            "queues" => new QueuesEvent(root.GetProperty("queues").Deserialize<List<QueueStatus>>(Json.Options) ?? []),
            "grabber" => new GrabberEvent(root.GetProperty("run").Deserialize<GrabberRun>(Json.Options)!),
            "update" => new UpdateEvent(root.GetProperty("status").Deserialize<UpdateStatus>(Json.Options)!),
            "shutdown" => new ShutdownEvent(),
            _ => null,
        };
    }
}
