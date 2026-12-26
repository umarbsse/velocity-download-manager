using System.Text;
using System.Text.Json;
using Velocity.Core.Ipc;

namespace Velocity.Core;

/// <summary>One download read from an exported list.</summary>
public sealed record ListEntry(string Url, string? Referer = null, string? UserAgent = null, string? Cookie = null, string? FileName = null);

/// <summary>
/// Download lists: plain text (one address per line) and the <c>.ef2</c>
/// export format of Internet Download Manager, so lists move between the two.
/// An <c>.ef2</c> entry is a block: a line <c>&lt;</c>, the address, optional
/// <c>name: value</c> lines (referer, User-Agent, cookie, filename), then <c>&gt;</c>.
/// Passwords in a list are never read.
/// </summary>
public static class ListFiles
{
    /// <summary>Most entries read from one file.</summary>
    public const int MaxEntries = 50_000;

    /// <summary>An address Velocity can download from (mms: Windows Media streams).</summary>
    public static bool IsWebAddress(string s) =>
        Uri.TryCreate(s, UriKind.Absolute, out var u) && u.Scheme is "http" or "https" or "ftp" or "mms" or "mmsh" or "mmst" && u.Host.Length > 0;

    private static string? Clean(string v)
    {
        v = v.Trim();
        return v.Length == 0 || v.Length > 8192 || v.Any(char.IsControl) ? null : v;
    }

    public static List<ListEntry> ParseEf2(string text)
    {
        var list = new List<ListEntry>();
        ListEntry? cur = null;
        foreach (var raw in text.Split('\n'))
        {
            var line = raw.TrimEnd('\r').Trim();
            if (line == "<") { cur = null; continue; }
            if (line == ">")
            {
                if (cur is not null && list.Count < MaxEntries) list.Add(cur);
                cur = null;
                continue;
            }
            if (cur is null)
            {
                if (IsWebAddress(line)) cur = new ListEntry(line);
                continue;
            }
            int colon = line.IndexOf(':');
            if (colon <= 0) continue;
            string name = line[..colon].Trim().ToLowerInvariant(), value = line[(colon + 1)..];
            cur = name switch
            {
                "referer" => cur with { Referer = Clean(value) is { } r && IsWebAddress(r) ? r : null },
                "user-agent" => cur with { UserAgent = Clean(value) },
                "cookie" => cur with { Cookie = Clean(value) },
                "filename" => cur with { FileName = Clean(value) is { } f ? Path.GetFileName(f) : null },
                _ => cur, // username, password and anything unknown are ignored
            };
        }
        return list;
    }

    /// <summary>Plain text: every web address in it (one per line or separated by spaces).</summary>
    public static List<ListEntry> ParseText(string text) =>
        text.Split(['\r', '\n', ' ', '\t'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries)
            .Where(IsWebAddress)
            .Distinct(StringComparer.Ordinal)
            .Take(MaxEntries)
            .Select(u => new ListEntry(u))
            .ToList();

    /// <summary>Targets of the links in dragged or copied web content (at most 200).</summary>
    public static List<string> LinksInHtml(string html)
    {
        int from = html.IndexOf("<!--StartFragment-->", StringComparison.Ordinal), to = html.IndexOf("<!--EndFragment-->", StringComparison.Ordinal);
        if (from >= 0 && to > from) html = html[from..to];
        var urls = new List<string>();
        for (int i = 0; urls.Count < 200 && (i = html.IndexOf("href=", i, StringComparison.OrdinalIgnoreCase)) >= 0;)
        {
            i += 5;
            if (i >= html.Length) break;
            bool quoted = html[i] is '"' or '\'';
            int start = quoted ? i + 1 : i;
            int end = quoted ? html.IndexOf(html[i], start) : html.IndexOfAny([' ', '>', '\r', '\n', '\t'], start);
            if (end < 0) break;
            string url = System.Net.WebUtility.HtmlDecode(html[start..end]).Trim();
            if (url.Length <= 8192 && IsWebAddress(url) && !urls.Contains(url)) urls.Add(url);
            i = end;
        }
        return urls;
    }

    /// <summary>Read a list file; <c>.ef2</c> by its extension or content.</summary>
    public static List<ListEntry> Parse(string fileName, string text) =>
        fileName.EndsWith(".ef2", StringComparison.OrdinalIgnoreCase) || text.TrimStart().StartsWith('<')
            ? ParseEf2(text)
            : ParseText(text);

    public static string WriteText(IEnumerable<string> urls) =>
        string.Join("\r\n", urls) + "\r\n";

    public static string WriteEf2(IEnumerable<ListEntry> entries)
    {
        var sb = new StringBuilder();
        foreach (var e in entries)
        {
            sb.Append("<\r\n").Append(e.Url).Append("\r\n");
            if (e.Referer is { Length: > 0 } r) sb.Append("referer: ").Append(r).Append("\r\n");
            if (e.UserAgent is { Length: > 0 } ua) sb.Append("User-Agent: ").Append(ua).Append("\r\n");
            if (e.FileName is { Length: > 0 } f) sb.Append("filename: ").Append(f).Append("\r\n");
            sb.Append(">\r\n");
        }
        return sb.ToString();
    }
}

/// <summary>
/// Settings backup file: all of Velocity's settings as JSON. Passwords are not
/// part of the settings (they stay in Windows Credential Manager).
/// </summary>
public static class SettingsBackup
{
    public const string Format = "velocity-settings-1";

    private sealed class Envelope
    {
        public string Format { get; set; } = "";
        public string? App { get; set; }
        public Settings? Settings { get; set; }
    }

    public static string Write(Settings s, string appVersion) =>
        JsonSerializer.Serialize(new Envelope { Format = Format, App = appVersion, Settings = s },
            new JsonSerializerOptions(Json.Options) { WriteIndented = true });

    /// <summary>The settings in a backup; <see cref="FormatException"/> when it is not one.</summary>
    public static Settings Read(string text)
    {
        Envelope? e;
        try { e = JsonSerializer.Deserialize<Envelope>(text, Json.Options); }
        catch (JsonException ex) { throw new FormatException(ex.Message, ex); }
        if (e?.Format != Format || e.Settings is null) throw new FormatException("not a Velocity settings backup");
        return e.Settings;
    }
}
