using System.ComponentModel;
using System.IO;
using System.Runtime.CompilerServices;
using Velocity.Core;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>One row of the download list.</summary>
public sealed class DownloadItem : INotifyPropertyChanged
{
    private DownloadInfo _info;
    // What is shown while running: glides between vdmcore's reports.
    private readonly LiveValues _live;
    // Average speed over the current running session.
    private DateTime? _sessionStart;
    private ulong _sessionStartBytes;

    public DownloadItem(DownloadInfo info, LiveValues? live = null)
    {
        _info = info;
        _live = live ?? new LiveValues();
        if (live is null) SetLive();
        TrackSession();
    }

    private void SetLive() => _live.Set(IsRunning, _info.Speed, _info.Downloaded);

    public event PropertyChangedEventHandler? PropertyChanged;
    private void Raise([CallerMemberName] string? n = null) => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(n));
    private void RaiseAll() => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));

    public DownloadInfo Info => _info;
    public long Id => _info.Id;
    public string Status => _info.Status;
    public bool IsRunning => _info.Status == DownloadStatus.Downloading;
    public bool IsComplete => _info.Status == DownloadStatus.Completed;
    public bool CanResume => _info.Status is DownloadStatus.Paused or DownloadStatus.Failed;
    public bool CanPause => _info.Status is DownloadStatus.Downloading or DownloadStatus.Queued;
    public bool IsUnfinished => !IsComplete;

    public string Name => _info.FileName ?? FileNameFromUrl(_info.Url);
    /// <summary>What screen readers announce for the row.</summary>
    public override string ToString() => $"{Name}, {StatusText}";
    public string Type
    {
        get
        {
            string ext = Path.GetExtension(Name);
            return ext.Length > 1 ? ext[1..].ToUpperInvariant() : "";
        }
    }
    public ulong SizeBytes => _info.Total ?? 0;
    public string SizeText => _info.Total is { } t ? Fmt.Bytes(t) : IsRunning ? Loc.T("Common_Unknown") : "";
    /// <summary>Status column: how much is there, else the state in words.</summary>
    public string ListStatus => IsUnfinished && _info.Status != DownloadStatus.Failed && Progress > 0 ? Progress.ToString("0.00") + "%" : StatusText;
    public System.Windows.Media.ImageSource? Icon => FileIcons.For(Name);
    public System.Windows.Media.ImageSource? QueueIcon => IsUnfinished && QueueId != QueueConfig.Main ? SmallIcons.Get("queue") : null;
    public string Description => _info.Description;
    public long LastTryAt => _info.LastTryAt ?? _info.CreatedAt;
    public string LastTryText => System.Globalization.CultureInfo.CurrentUICulture.TextInfo.IsRightToLeft ? Fmt.Date(LastTryAt) : DateTimeOffset.FromUnixTimeSeconds(LastTryAt).LocalDateTime.ToString("MMM dd HH:mm:ss yyyy", System.Globalization.CultureInfo.CurrentCulture);
    public string StatusText => Fmt.Status(_info.Status, _info.Error) + (_info.Note is { Length: > 0 } n && _info.Status == DownloadStatus.Completed ? $" ({n})" : "");
    public double Progress => _info.Total is { } t && t > 0 ? Math.Min(100.0, Downloaded * 100.0 / t) : IsComplete ? 100 : 0;
    public string ProgressText => _info.Total is { } t && t > 0 ? $"{Progress:0.0}%" : IsComplete ? "100%" : "";
    public ulong Downloaded => IsRunning ? _live.Downloaded : _info.Downloaded;
    public string DownloadedText => Fmt.Bytes(Downloaded);
    public ulong Speed => IsRunning ? _live.Speed : 0;
    public string SpeedText => Fmt.Speed(Speed);
    public ulong AverageSpeed
    {
        get
        {
            if (!IsRunning || _sessionStart is not { } s) return 0;
            double secs = (DateTime.UtcNow - s).TotalSeconds;
            return secs < 1 ? 0 : (ulong)((_info.Downloaded - Math.Min(_info.Downloaded, _sessionStartBytes)) / secs);
        }
    }
    public string AverageSpeedText => Fmt.Speed(AverageSpeed);
    public double EtaSeconds => IsRunning && _info.Total is { } t && Speed > 0 ? (t - Math.Min(t, Downloaded)) / (double)Speed : double.NaN;
    public string EtaText => Fmt.Duration(EtaSeconds);
    public string ConnectionsText => IsRunning ? $"{_info.Connections}/{_info.MaxConnections}" : "";
    public uint Connections => IsRunning ? _info.Connections : 0;
    public string Url => _info.Url;
    /// <summary>Web page the download came from (IDM's "parent web page").</summary>
    public string Referer => _info.Referer ?? "";
    public long CreatedAt => _info.CreatedAt;
    public string DateText => Fmt.Date(_info.CreatedAt);
    public string Folder => _info.FinalPath is { } p ? Path.GetDirectoryName(p) ?? _info.DestDir : _info.DestDir;
    public string Category => string.IsNullOrEmpty(_info.Category) ? GeneralCategory : _info.Category;
    /// <summary>vdmcore's name for files that match no category (data, not display text).</summary>
    public const string GeneralCategory = "General";
    public string CategoryText => CategoryLabel(Category);
    public static string CategoryLabel(string category) => Loc.DataName(category);
    public string QueueId => string.IsNullOrEmpty(_info.QueueId) ? QueueConfig.Main : _info.QueueId;
    public string Queue => App.Settings.Queues.FirstOrDefault(q => q.Id == QueueId)?.DisplayName ?? Loc.T("Main_MainQueue");
    public long Position => _info.Position;

    public void Update(DownloadInfo info)
    {
        _info = info;
        SetLive();
        TrackSession();
        RaiseAll();
    }

    public void ApplyProgress(ProgressItem p)
    {
        _info.Status = DownloadStatus.Downloading;
        if (p.FileName is { Length: > 0 } name) _info.FileName = name;
        _info.Downloaded = p.Downloaded;
        if (p.Total is not null) _info.Total = p.Total;
        _info.Speed = p.Speed;
        _info.Connections = p.Connections;
        SetLive();
        TrackSession();
        RaiseAll();
    }

    /// <summary>Moves the shown numbers on between two reports.</summary>
    public void Advance(TimeSpan passed)
    {
        if (!IsRunning || !_live.Advance(passed)) return;
        foreach (var n in LiveProperties) Raise(n);
    }

    private static readonly string[] LiveProperties =
        [nameof(Speed), nameof(SpeedText), nameof(Downloaded), nameof(DownloadedText), nameof(Progress), nameof(ProgressText), nameof(ListStatus), nameof(EtaSeconds), nameof(EtaText)];

    private void TrackSession()
    {
        if (IsRunning && _sessionStart is null)
        {
            _sessionStart = DateTime.UtcNow;
            _sessionStartBytes = _info.Downloaded;
        }
        else if (!IsRunning)
        {
            _sessionStart = null;
        }
    }

    private static string FileNameFromUrl(string url)
    {
        if (Uri.TryCreate(url, UriKind.Absolute, out var u))
        {
            string last = Uri.UnescapeDataString(u.Segments.LastOrDefault() ?? "").Trim('/');
            if (last.Length > 0) return last;
            return u.Host;
        }
        return url;
    }

    public bool Matches(string search) =>
        string.IsNullOrWhiteSpace(search)
        || Name.Contains(search, StringComparison.CurrentCultureIgnoreCase)
        || Url.Contains(search, StringComparison.OrdinalIgnoreCase);
}
