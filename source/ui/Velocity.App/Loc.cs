using System.Globalization;
using System.Resources;
using System.Text;
using System.Windows;
using System.Windows.Markup;

namespace Velocity.App;

/// <summary>
/// User-interface text. English lives in <c>Strings/Strings.resx</c>; each
/// language is <c>Strings/Strings.&lt;culture&gt;.resx</c> (compiled to a satellite
/// assembly). A missing translation falls back to English. The language is
/// chosen once at start-up (Options → General; restart to apply).
/// </summary>
public static class Loc
{
    private static readonly ResourceManager Rm = new("Velocity.App.Strings.Strings", typeof(Loc).Assembly);

    /// <summary>Code of the pseudo-language used by tests: every translated
    /// string is marked, so text that bypasses translation stands out.</summary>
    public const string PseudoCode = "qps-ploc";

    /// <summary>Languages offered in Options (code, name in that language).
    /// "" means the Windows display language.</summary>
    public static readonly IReadOnlyList<(string Code, string Name)> Languages =
    [
        ("", ""),
        ("en", "English"),
        ("de", "Deutsch"),
        ("es", "Español"),
        ("fr", "Français"),
        ("pt-BR", "Português (Brasil)"),
        ("ar", "العربية"),
        ("zh-Hans", "中文（简体）"),
        ("ur", "اردو"),
        ("ru", "Русский"),
    ];

    // -- languages added by the user: <data folder>\languages\<code>.json -------------

    private static string UserFolder => System.IO.Path.Combine(Velocity.Core.Ipc.CoreClientOptions.DefaultDataDir(), "languages");
    private static IReadOnlyDictionary<string, string> _own = new Dictionary<string, string>();
    private static Dictionary<string, string>? _english;

    /// <summary>All texts in English, by key.</summary>
    public static IReadOnlyDictionary<string, string> English() => _english ??=
        Rm.GetResourceSet(CultureInfo.InvariantCulture, true, false)!.Cast<System.Collections.DictionaryEntry>()
            .Where(e => e.Value is string).ToDictionary(e => (string)e.Key, e => (string)e.Value!);

    private static Velocity.Core.LanguageFile ReadUser(string file)
    {
        if (new System.IO.FileInfo(file).Length > Velocity.Core.LanguageFiles.MaxBytes) throw new FormatException("the file is too large");
        return Velocity.Core.LanguageFiles.Parse(System.IO.File.ReadAllText(file), English());
    }

    private static Velocity.Core.LanguageFile? TryReadUser(string file)
    {
        try { return ReadUser(file); }
        catch (Exception ex) when (ex is System.IO.IOException or UnauthorizedAccessException or FormatException) { return null; }
    }

    /// <summary>Languages the user added (broken files are left out).</summary>
    public static List<(string Code, string Name)> UserLanguages() =>
        !System.IO.Directory.Exists(UserFolder) ? [] :
        System.IO.Directory.GetFiles(UserFolder, "*.json").Select(TryReadUser).OfType<Velocity.Core.LanguageFile>()
            .Where(f => Languages.All(l => l.Code != f.Code)).Select(f => (f.Code, f.Name)).DistinctBy(l => l.Code).ToList();

    public static Velocity.Core.LanguageFile AddUserLanguage(string file)
    {
        var f = ReadUser(file);
        if (Languages.Any(l => l.Code.Equals(f.Code, StringComparison.OrdinalIgnoreCase))) throw new FormatException(T("Lang_BuiltIn"));
        System.IO.Directory.CreateDirectory(UserFolder);
        System.IO.File.WriteAllText(System.IO.Path.Combine(UserFolder, f.Code + ".json"), Velocity.Core.LanguageFiles.Write(f.Code, f.Name, f.Texts));
        return f;
    }

    public static CultureInfo Culture { get; private set; } = CultureInfo.CurrentUICulture;
    public static bool Pseudo { get; private set; }

    /// <summary>Choose the language: <c>VDM_LANGUAGE</c> (tests) wins over the setting;
    /// empty = Windows display language.</summary>
    public static void Init(string? setting)
    {
        string code = Environment.GetEnvironmentVariable("VDM_LANGUAGE") is { Length: > 0 } env ? env : setting ?? "";
        Pseudo = code == PseudoCode;
        if (Pseudo) code = "en";
        try { Culture = code.Length == 0 ? CultureInfo.InstalledUICulture : CultureInfo.GetCultureInfo(code); }
        catch (CultureNotFoundException) { Culture = CultureInfo.InstalledUICulture; }
        // The code becomes a file name: only a plain language code is looked up.
        _own = !Pseudo && Velocity.Core.LanguageFiles.IsCode(code) && Languages.All(l => l.Code != code)
            && TryReadUser(System.IO.Path.Combine(UserFolder, code + ".json")) is { } own ? own.Texts : new Dictionary<string, string>();
        CultureInfo.DefaultThreadCurrentUICulture = Culture;
        Thread.CurrentThread.CurrentUICulture = Culture;
        Velocity.Core.Ipc.DataNames.Translate = DataName;
    }

    private static bool _flowApplied;

    /// <summary>Right-to-left layout for Arabic and similar languages; call once,
    /// after the final <see cref="Init"/> and before any window is created.</summary>
    public static void ApplyFlowDirection()
    {
        if (_flowApplied || !Culture.TextInfo.IsRightToLeft) return;
        _flowApplied = true;
        // Every window (and its dialogs) is laid out right to left; the
        // property's default cannot be overridden for Window itself.
        EventManager.RegisterClassHandler(typeof(Window), FrameworkElement.LoadedEvent,
            new RoutedEventHandler((s, _) => ((Window)s).FlowDirection = FlowDirection.RightToLeft));
    }

    /// <summary>The text for <paramref name="key"/> in the current language.</summary>
    public static string T(string key)
    {
        string s = _own.GetValueOrDefault(key) ?? Rm.GetString(key, Culture) ?? $"‹{key}›";
        return Pseudo ? PseudoText(s) : s;
    }

    /// <summary>Formatted text: <c>{0}</c>, <c>{1}</c>… are replaced by <paramref name="args"/>.</summary>
    public static string F(string key, params object?[] args) => string.Format(CultureInfo.CurrentCulture, T(key), args);

    private static readonly Dictionary<string, string> DataKeys = new()
    {
        ["General"] = "Main_GeneralCategory", ["Main"] = "Main_MainQueue", ["Synchronization"] = "Data_Synchronization",
        ["Compressed"] = "Data_Compressed", ["Documents"] = "Data_Documents", ["Music"] = "Data_Music",
        ["Programs"] = "Data_Programs", ["Video"] = "Data_Video", ["Images"] = "Data_Images",
    };

    /// <summary>Names vdmcore creates in English (default categories and queues) as
    /// shown to the user; any other (user-chosen) name is returned unchanged.</summary>
    public static string DataName(string name) => DataKeys.TryGetValue(name, out var k) ? T(k) : name;

    private const string Plain = "abcdeghiklnorstuyABCDEGHIKLNORSTUY";
    private const string Accented = "àƀçđéĝĥíķĺñóŕšţúýÀƁÇĐÉĜĤÍĶĹÑÓŔŠŢÚÝ";

    /// <summary>"[Ŝàvé ţö…·]": letters accented, about 30 % longer (translations
    /// usually are), placeholders and the access-key underscore kept.</summary>
    public static string PseudoText(string s)
    {
        var b = new StringBuilder("[");
        int depth = 0;
        foreach (char c in s)
        {
            if (c == '{') depth++;
            if (depth == 0 && Plain.IndexOf(c) is int i and >= 0) b.Append(Accented[i]); else b.Append(c);
            if (c == '}' && depth > 0) depth--;
        }
        b.Append(' ', 0).Append(new string('·', Math.Max(1, s.Length / 3))).Append(']');
        return b.ToString();
    }
}

/// <summary>XAML: <c>Content="{local:T Common_OK}"</c>.</summary>
[MarkupExtensionReturnType(typeof(string))]
public sealed class TExtension(string key) : MarkupExtension
{
    public string Key { get; set; } = key;
    public override object ProvideValue(IServiceProvider serviceProvider) => Loc.T(Key);
}
