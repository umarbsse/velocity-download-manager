using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace Velocity.Core;

/// <summary>A language the user added: texts that differ from English, by key.</summary>
public sealed record LanguageFile(string Code, string Name, IReadOnlyDictionary<string, string> Texts);

/// <summary>
/// Language files: <c>{"code": "it", "name": "Italiano", "texts": {"Common_Cancel": "Annulla", …}}</c>.
/// Texts that Velocity does not know, or that would not work in it (other
/// placeholders than the English text), are left out: English is shown instead.
/// </summary>
public static partial class LanguageFiles
{
    public const int MaxBytes = 4 * 1024 * 1024;

    [GeneratedRegex(@"^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8}){0,3}$")]
    private static partial Regex CodePattern();

    [GeneratedRegex(@"\{[^{}]*\}")]
    private static partial Regex Hole();

    public static bool IsCode(string code) => code.Length <= 35 && CodePattern().IsMatch(code);

    /// <summary>Can <paramref name="text"/> stand in for the English one?</summary>
    public static bool Fits(string english, string text)
    {
        static IEnumerable<string> Holes(string s) => Hole().Matches(s).Select(m => m.Value).Order(StringComparer.Ordinal);
        if (string.IsNullOrWhiteSpace(text) || text.Length > 4000 || !Holes(english).SequenceEqual(Holes(text))) return false;
        // File dialogs' filters: "name|pattern|name|pattern".
        if (english.Contains("|*.") && (text.Count(c => c == '|') != english.Count(c => c == '|') || !Patterns(english).SequenceEqual(Patterns(text)))) return false;
        if (!Holes(english).Any(h => h.Length > 1 && char.IsAsciiDigit(h[1]))) return true;
        try { _ = string.Format(text, "", "", "", "", "", "", ""); return true; }
        catch (FormatException) { return false; }
    }

    private static IEnumerable<string> Patterns(string filter) => filter.Split('|').Where((_, i) => i % 2 == 1);

    /// <summary>Throws <see cref="FormatException"/> when this is not a language file.</summary>
    public static LanguageFile Parse(string json, IReadOnlyDictionary<string, string> english)
    {
        try
        {
            using var doc = JsonDocument.Parse(json);
            var root = doc.RootElement;
            string Text(string p) => root.ValueKind == JsonValueKind.Object && root.TryGetProperty(p, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString()!.Trim() : "";
            string code = Text("code"), name = Text("name");
            if (!IsCode(code) || code == "xx") throw new FormatException("\"code\" must be a language code such as \"it\" or \"pt-PT\"");
            if (name.Length is 0 or > 60 || name.Any(char.IsControl)) throw new FormatException("\"name\" must be the language's name");
            if (!root.TryGetProperty("texts", out var t) || t.ValueKind != JsonValueKind.Object) throw new FormatException("\"texts\" is missing");
            var texts = new Dictionary<string, string>();
            foreach (var p in t.EnumerateObject())
                if (p.Value.ValueKind == JsonValueKind.String && english.TryGetValue(p.Name, out var en) && p.Value.GetString() is { } s && s != en && Fits(en, s))
                    texts[p.Name] = s;
            if (texts.Count == 0) throw new FormatException("no text in it is translated");
            return new LanguageFile(code, name, texts);
        }
        catch (Exception ex) when (ex is JsonException or InvalidOperationException) { throw new FormatException(ex.Message); }
    }

    public static string Write(string code, string name, IReadOnlyDictionary<string, string> texts) =>
        JsonSerializer.Serialize(new { code, name, texts = texts.OrderBy(t => t.Key, StringComparer.Ordinal).ToDictionary() },
            new JsonSerializerOptions { WriteIndented = true, Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping });
}
