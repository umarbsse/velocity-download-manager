using System.Text.RegularExpressions;
using System.Xml.Linq;

namespace Velocity.Core.Tests;

/// <summary>
/// The UI text resources (ui/Velocity.App/Strings): every language has every
/// English key with the same placeholders and access keys, and every key the
/// code and XAML use exists (and none is unused).
/// </summary>
public partial class LocalizationTests
{
    private static string StringsDir => Path.Combine(RepoPaths.Root, "ui", "Velocity.App", "Strings");
    private static string AppDir => Path.Combine(RepoPaths.Root, "ui", "Velocity.App");

    private static Dictionary<string, string> Load(string file) =>
        XDocument.Load(Path.Combine(StringsDir, file)).Root!.Elements("data")
            .ToDictionary(d => (string)d.Attribute("name")!, d => (string)d.Element("value")!);

    [GeneratedRegex(@"\{\d+(:[^}]*)?\}")]
    private static partial Regex Placeholder();

    private static List<string> Holes(string s) => [.. Placeholder().Matches(s).Select(m => m.Value).Order()];

    public static TheoryData<string> Languages()
    {
        var d = new TheoryData<string>();
        foreach (var f in Directory.GetFiles(StringsDir, "Strings.*.resx")) d.Add(Path.GetFileName(f));
        return d;
    }

    [Fact]
    public void Six_languages_besides_english()
    {
        var langs = Directory.GetFiles(StringsDir, "Strings.*.resx").Select(f => Path.GetFileName(f).Split('.')[1]).Order().ToList();
        Assert.Equal(["ar", "de", "es", "fr", "pt-BR", "ru", "ur", "zh-Hans"], langs);
    }

    [Theory]
    [MemberData(nameof(Languages))]
    public void Translation_is_complete_and_consistent(string file)
    {
        var en = Load("Strings.resx");
        var tr = Load(file);
        Assert.Empty(en.Keys.Except(tr.Keys));
        Assert.Empty(tr.Keys.Except(en.Keys));
        foreach (var (k, e) in en)
        {
            var t = tr[k];
            Assert.False(string.IsNullOrWhiteSpace(t), $"{file} {k} is empty");
            Assert.True(Holes(e).SequenceEqual(Holes(t)), $"{file} {k}: placeholders differ: {t}");
            Assert.True(e.Count(c => c == '_') == t.Count(c => c == '_'), $"{file} {k}: access key: {t}");
            if (e.Contains("{file}")) Assert.Contains("{file}", t);
            // Format strings must be usable: string.Format throws on a broken pattern.
            if (Holes(e).Count > 0) _ = string.Format(t, "a", "b", "c", "d", "e");
        }
    }

    [GeneratedRegex(@"Loc\.[TF]\(""([A-Za-z0-9_]+)""")]
    private static partial Regex CodeKey();

    [GeneratedRegex(@"\{local:T ([A-Za-z0-9_]+)\}")]
    private static partial Regex XamlKey();

    /// <summary>Any key-shaped string literal in code: keys picked by a condition
    /// (<c>Loc.T(x ? "A_B" : "A_C")</c>), lookup tables, and plural helpers
    /// (<c>N(count, "Media_Qualities")</c> uses Media_QualitiesOne/Many).</summary>
    [GeneratedRegex(@"""([A-Z][A-Za-z]+_[A-Za-z0-9]+)""")]
    private static partial Regex KeyLiteral();

    [Fact]
    public void Every_key_used_exists_and_every_key_is_used()
    {
        var en = Load("Strings.resx");
        var used = new HashSet<string>();
        foreach (var f in Directory.GetFiles(AppDir, "*.cs").Concat(Directory.GetFiles(AppDir, "*.xaml")))
        {
            string text = File.ReadAllText(f);
            foreach (Match m in CodeKey().Matches(text)) used.Add(m.Groups[1].Value);
            foreach (Match m in XamlKey().Matches(text)) used.Add(m.Groups[1].Value);
            if (!f.EndsWith(".cs")) continue;
            foreach (Match m in KeyLiteral().Matches(text))
            {
                string k = m.Groups[1].Value;
                if (en.ContainsKey(k)) used.Add(k);
                else if (en.ContainsKey(k + "One")) { used.Add(k + "One"); used.Add(k + "Many"); }
            }
        }
        Assert.Empty(used.Where(k => !en.ContainsKey(k)).Order());
        Assert.Empty(en.Keys.Where(k => !used.Contains(k)).Order());
    }
}
