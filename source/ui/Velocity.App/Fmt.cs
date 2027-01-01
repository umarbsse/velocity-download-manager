using System.Globalization;

namespace Velocity.App;

/// <summary>Human-readable formatting for sizes, speeds, times.</summary>
public static class Fmt
{
    private static readonly string[] Units = ["B", "KB", "MB", "GB", "TB"];

    public static string Bytes(ulong? n, int decimals = 2)
    {
        if (n is not { } v) return "";
        if (v < 1024) return Loc.F("Fmt_Bytes", v);
        double d = v;
        int i = 0;
        while (d >= 1024 && i < Units.Length - 1) { d /= 1024; i++; }
        return d.ToString(decimals == 3 ? "0.000" : "0.00", CultureInfo.CurrentCulture) + "  " + Units[i];
    }

    /// <summary>A long file name with its middle left out: "Pakistan's New Electricity Tariff C...mkv".</summary>
    public static string ShortName(string name)
    {
        if (name.Length <= 46) return name;
        string ext = System.IO.Path.GetExtension(name).TrimStart('.');
        if (ext.Length > 6) ext = "";
        int keep = char.IsHighSurrogate(name[39]) ? 39 : 40;
        return name[..keep].TrimEnd() + "..." + ext;
    }

    /// <summary>"9.90  MB  (10385264 Bytes)".</summary>
    public static string BytesExact(ulong n) => n < 1024 ? Bytes(n) : $"{Bytes(n)}  ({Loc.F("Fmt_Bytes", n)})";

    public static string Speed(ulong bytesPerSec) => bytesPerSec == 0 ? "" : Loc.F("Fmt_PerSecond", Bytes(bytesPerSec, 3));

    public static string Duration(double seconds)
    {
        if (double.IsNaN(seconds) || double.IsInfinity(seconds) || seconds < 0) return "";
        var t = TimeSpan.FromSeconds(Math.Round(seconds));
        if (t.TotalDays >= 1) return Loc.F("Fmt_DaysHours", (int)t.TotalDays, t.Hours);
        if (t.TotalHours >= 1) return Loc.F("Fmt_HoursMinutes", (int)t.TotalHours, t.Minutes);
        if (t.TotalMinutes >= 1) return Loc.F("Fmt_MinutesSeconds", t.Minutes, t.Seconds);
        return Loc.F("Fmt_Seconds", t.Seconds);
    }

    public static string Date(long unix) =>
        unix <= 0 ? "" : DateTimeOffset.FromUnixTimeSeconds(unix).LocalDateTime.ToString("g", CultureInfo.CurrentCulture);

    public static string Status(string status, string? error) => status switch
    {
        "queued" => Loc.T("Status_Queued"),
        "downloading" => Loc.T("Status_Downloading"),
        "paused" => Loc.T("Status_Paused"),
        "completed" => Loc.T("Status_Complete"),
        "failed" => string.IsNullOrEmpty(error) ? Loc.T("Status_Error") : Loc.F("Status_ErrorWith", error),
        _ => status,
    };
}
