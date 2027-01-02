using Velocity.Core.Ipc;

namespace Velocity.Core;

/// <summary>
/// The command line of <c>Velocity.exe</c>, with the switches users know from
/// Internet Download Manager:
/// <c>/d address  /p folder  /f file name  /n</c> (no questions) <c>/a</c>
/// (add to the queue without starting) <c>/s</c> (start the main queue)
/// <c>/h</c> (hang up when done) <c>/q</c> (exit when done).
/// A <c>vdm:address</c> link opened by another program always asks the user,
/// and nothing after it is looked at: the text of a link is not to be trusted.
/// </summary>
public sealed class CommandLine
{
    public string? Url { get; private set; }
    public string? Folder { get; private set; }
    public string? FileName { get; private set; }
    public bool Silent { get; private set; }
    public bool AddOnly { get; private set; }
    public bool StartQueue { get; private set; }
    public bool HangUp { get; private set; }
    public bool Quit { get; private set; }
    /// <summary>Started by vdmcore for a waiting question or a queue: the main window stays hidden.</summary>
    public bool Background { get; private set; }
    /// <summary>The argument that is wrong, or null.</summary>
    public string? Error { get; private set; }

    public bool IsEmpty => Url is null && !StartQueue;
    /// <summary>The user confirms the download in the main window.</summary>
    public bool NeedsWindow => Url is not null && !Silent && !AddOnly;

    public const string LinkScheme = "vdm:";

    public static CommandLine Parse(IReadOnlyList<string> args, string currentDirectory)
    {
        var c = new CommandLine();
        if (args is ["/background"]) { c.Background = true; return c; }
        if (args.Count > 0 && args[0].StartsWith(LinkScheme, StringComparison.OrdinalIgnoreCase))
        {
            string link = args[0][LinkScheme.Length..];
            // Also "vdm://https://…", which some programs make of it.
            if (link.StartsWith("//", StringComparison.Ordinal)) link = link[2..].TrimEnd('/');
            // Browsers drop the second colon of "vdm://https://host".
            foreach (var s in new[] { "http", "https", "ftp" })
                if (link.StartsWith(s + "//", StringComparison.OrdinalIgnoreCase)) link = s + ":" + link[s.Length..];
            if (ListFiles.IsWebAddress(link) && !link.Any(char.IsWhiteSpace)) c.Url = link;
            else c.Error = args[0].Length > 200 ? args[0][..200] : args[0];
            return c;
        }
        bool silent = args.Any(a => a.Length == 2 && a[0] is '/' or '-' && char.ToLowerInvariant(a[1]) == 'n');
        c.Silent = silent;
        for (int i = 0; i < args.Count && c.Error is null; i++)
        {
            string a = args[i];
            string? Next() => i + 1 < args.Count ? args[++i] : null;
            char sw = a.Length == 2 && a[0] is '/' or '-' ? char.ToLowerInvariant(a[1]) : '\0';
            switch (sw)
            {
                case 'd' when Next() is { } url && ListFiles.IsWebAddress(url.Trim()): c.Url = url.Trim(); break;
                case 'p' when Next() is { Length: > 0 } dir && FullPath(dir, currentDirectory) is { } full: c.Folder = full; break;
                case 'f' when Next() is { Length: > 0 } name && name.IndexOfAny(Path.GetInvalidFileNameChars()) < 0: c.FileName = name; break;
                case 'n': break;
                case 'a': c.AddOnly = true; break;
                case 's': c.StartQueue = true; break;
                case 'h': c.HangUp = true; break;
                case 'q': c.Quit = true; break;
                case '\0' when c.Url is null && ListFiles.IsWebAddress(a.Trim()): c.Url = a.Trim(); break;
                default: c.Error = args[Math.Min(i, args.Count - 1)]; break;
            }
        }
        // Switches about a download, without one.
        if (c.Error is null && c.Url is null && args.FirstOrDefault(a => a.Length == 2 && "adfhnpq".Contains(char.ToLowerInvariant(a[1]))) is { } alone
            && !(c.StartQueue && char.ToLowerInvariant(alone[1]) == 'n')) c.Error = alone;
        return c;
    }

    private static string? FullPath(string dir, string current)
    {
        // A quoted folder with a backslash at its end ("C:\Files\") arrives with a quotation mark.
        try { return Path.GetFullPath(dir.Trim().TrimEnd('"'), current); }
        catch (Exception ex) when (ex is ArgumentException or NotSupportedException or PathTooLongException) { return null; }
    }

    /// <summary>The download to add, or null when there is none.</summary>
    public AddRequest? ToRequest()
    {
        if (Url is null) return null;
        var actions = new List<AfterAction>();
        if (HangUp) actions.Add(new AfterAction { Kind = "hangup" });
        if (Quit) actions.Add(new AfterAction { Kind = "exit" });
        return new AddRequest
        {
            Url = Url,
            DestDir = Folder,
            FileName = FileName,
            Start = !AddOnly,
            QueueId = QueueConfig.Main,
            // Without questions there is nobody to ask about a second copy.
            AllowDuplicate = Silent,
            After = Silent || actions.Count > 0 ? new AfterDownload { HideDialog = true, Actions = actions } : null,
        };
    }
}
