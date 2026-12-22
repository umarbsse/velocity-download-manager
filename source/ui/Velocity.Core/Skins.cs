using System.IO.Compression;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace Velocity.Core;

/// <summary>
/// Toolbar skins. A skin gives each toolbar button an icon: a PNG picture,
/// or a glyph of the Segoe Fluent Icons font with a colour. A downloadable
/// skin is a <c>.vdmskin</c> file (a ZIP) holding <c>skin.json</c> and PNG
/// files; see docs/SKINS.md.
/// </summary>
public sealed class SkinManifest
{
    /// <summary>Folder-safe identifier, e.g. "ocean".</summary>
    public string Id { get; set; } = "";
    public string Name { get; set; } = "";
    public string? Author { get; set; }
    public string? Version { get; set; }
    /// <summary>Per button (command name, e.g. "AddUrl"): how it looks.</summary>
    public Dictionary<string, SkinIcon> Buttons { get; set; } = [];
}

public sealed class SkinIcon
{
    /// <summary>PNG file in the skin (for downloadable skins).</summary>
    public string? Image { get; set; }
    /// <summary>Segoe Fluent Icons code point in hex, e.g. "E710".</summary>
    public string? Glyph { get; set; }
    /// <summary>Colour as #RRGGBB.</summary>
    public string? Color { get; set; }
}

public static partial class Skins
{
    /// <summary>The toolbar's buttons, by command name.</summary>
    public static readonly IReadOnlyList<string> ButtonKeys =
        ["AddUrl", "Resume", "Pause", "ResumeAll", "PauseAll", "StartQueue", "StopQueue", "ManageQueues", "Grabber", "Delete", "DeleteCompleted", "Options", "TellFriend"];

    /// <summary>Id of the default skin, whose icons are drawn by the application.</summary>
    public const string Classic = "classic";

    public const int MaxEntries = 64;
    public const long MaxEntryBytes = 1024 * 1024;
    public const long MaxTotalBytes = 8 * 1024 * 1024;

    [GeneratedRegex(@"^[a-z0-9][a-z0-9_-]{0,39}$")]
    private static partial Regex IdPattern();

    [GeneratedRegex(@"^[A-Za-z0-9_-]{1,64}\.png$")]
    private static partial Regex ImageName();

    [GeneratedRegex(@"^#[0-9A-Fa-f]{6}$")]
    private static partial Regex ColorPattern();

    [GeneratedRegex(@"^[0-9A-Fa-f]{4}$")]
    private static partial Regex GlyphPattern();

    private static readonly JsonSerializerOptions Json = new() { PropertyNameCaseInsensitive = true };

    /// <summary>Check a manifest; <see cref="FormatException"/> with the reason when it is not usable.</summary>
    public static SkinManifest Validate(SkinManifest m, ISet<string>? images = null)
    {
        if (!IdPattern().IsMatch(m.Id)) throw new FormatException("skin id must be 1–40 lower-case letters, digits, - or _");
        if (string.IsNullOrWhiteSpace(m.Name) || m.Name.Length > 60) throw new FormatException("skin name must be 1–60 characters");
        if (m.Author is { Length: > 80 } || m.Version is { Length: > 20 }) throw new FormatException("author or version too long");
        foreach (var (key, icon) in m.Buttons)
        {
            if (!ButtonKeys.Contains(key)) throw new FormatException($"unknown button {key}");
            if (icon.Image is { } img && (!ImageName().IsMatch(img) || (images is not null && !images.Contains(img))))
                throw new FormatException($"{key}: image {img} is missing or not a plain .png name");
            if (icon.Glyph is { } g && !GlyphPattern().IsMatch(g)) throw new FormatException($"{key}: glyph must be 4 hex digits");
            if (icon.Color is { } c && !ColorPattern().IsMatch(c)) throw new FormatException($"{key}: colour must look like #1E88E5");
            if (icon.Image is null && icon.Glyph is null && icon.Color is null) throw new FormatException($"{key}: no image, glyph or colour");
        }
        return m;
    }

    public static SkinManifest ParseManifest(string json)
    {
        // Editors (and PowerShell) often save with a byte-order mark.
        try { return JsonSerializer.Deserialize<SkinManifest>(json.TrimStart('\uFEFF'), Json) ?? throw new FormatException("empty skin.json"); }
        catch (JsonException ex) { throw new FormatException("skin.json is not valid: " + ex.Message, ex); }
    }

    /// <summary>
    /// Read a downloadable skin (ZIP) safely: only <c>skin.json</c> and plain
    /// <c>.png</c> names at the top level, size limits, PNG signatures checked.
    /// Returns the manifest and the files to store.
    /// </summary>
    public static (SkinManifest Manifest, Dictionary<string, byte[]> Files) ReadPackage(Stream zip)
    {
        using var archive = new ZipArchive(zip, ZipArchiveMode.Read, leaveOpen: true);
        if (archive.Entries.Count > MaxEntries) throw new FormatException("too many files in the skin");
        var files = new Dictionary<string, byte[]>(StringComparer.Ordinal);
        long total = 0;
        foreach (var e in archive.Entries)
        {
            if (e.FullName.EndsWith('/')) continue; // folder entry
            string name = e.FullName;
            if (name != "skin.json" && !ImageName().IsMatch(name)) throw new FormatException($"unexpected file in the skin: {name}");
            if (e.Length > MaxEntryBytes) throw new FormatException($"{name} is too large");
            using var s = e.Open();
            using var ms = new MemoryStream();
            var buf = new byte[81920];
            int n;
            while ((n = s.Read(buf, 0, buf.Length)) > 0)
            {
                ms.Write(buf, 0, n);
                if (ms.Length > MaxEntryBytes) throw new FormatException($"{name} is too large");
            }
            total += ms.Length;
            if (total > MaxTotalBytes) throw new FormatException("the skin is too large");
            var bytes = ms.ToArray();
            if (name.EndsWith(".png", StringComparison.Ordinal) && !IsPng(bytes)) throw new FormatException($"{name} is not a PNG picture");
            files[name] = bytes;
        }
        if (!files.TryGetValue("skin.json", out var manifestBytes)) throw new FormatException("skin.json is missing");
        var m = ParseManifest(System.Text.Encoding.UTF8.GetString(manifestBytes));
        Validate(m, files.Keys.Where(k => k != "skin.json").ToHashSet());
        return (m, files);
    }

    private static bool IsPng(byte[] b) =>
        b.Length > 8 && b[0] == 0x89 && b[1] == 0x50 && b[2] == 0x4E && b[3] == 0x47 && b[4] == 0x0D && b[5] == 0x0A && b[6] == 0x1A && b[7] == 0x0A;

    /// <summary>Built-in skins (glyph colours on the standard icons).</summary>
    public static IReadOnlyList<SkinManifest> BuiltIn { get; } =
    [
        // The application draws these icons itself (line icons with gradients).
        new() { Id = Classic, Name = "Classic" },
        new() { Id = "standard", Name = "Standard" },
        Colored("colorful", "Colorful", new()
        {
            ["AddUrl"] = "#2E7D32", ["Resume"] = "#1565C0", ["Pause"] = "#EF6C00", ["ResumeAll"] = "#1565C0",
            ["PauseAll"] = "#EF6C00", ["StartQueue"] = "#6A1B9A", ["StopQueue"] = "#6A1B9A", ["ManageQueues"] = "#00838F",
            ["Grabber"] = "#00695C", ["Delete"] = "#C62828", ["DeleteCompleted"] = "#C62828", ["Options"] = "#455A64", ["TellFriend"] = "#5E35B1",
        }),
        Colored("ocean", "Ocean", ButtonKeys.ToDictionary(k => k, _ => "#0277BD")),
        Colored("sunset", "Sunset", ButtonKeys.ToDictionary(k => k, k => k is "Delete" or "DeleteCompleted" or "Pause" or "PauseAll" ? "#D84315" : "#F9A825")),
    ];

    private static SkinManifest Colored(string id, string name, Dictionary<string, string> colors) => new()
    {
        Id = id,
        Name = name,
        Author = "Velocity",
        Buttons = colors.ToDictionary(kv => kv.Key, kv => new SkinIcon { Color = kv.Value }),
    };
}
