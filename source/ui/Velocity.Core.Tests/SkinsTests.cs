using System.IO.Compression;
using System.Text;
using Velocity.Core;

namespace Velocity.Core.Tests;

public class SkinsTests
{
    private static readonly byte[] Png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];

    private static MemoryStream Zip(params (string Name, byte[] Data)[] files)
    {
        var ms = new MemoryStream();
        using (var z = new ZipArchive(ms, ZipArchiveMode.Create, leaveOpen: true))
            foreach (var (name, data) in files)
            {
                using var s = z.CreateEntry(name).Open();
                s.Write(data);
            }
        ms.Position = 0;
        return ms;
    }

    private static byte[] Utf8(string s) => Encoding.UTF8.GetBytes(s);

    private const string Manifest = """
        {"id": "neon", "name": "Neon", "author": "Someone", "buttons": {
          "AddUrl": {"image": "add.png"}, "Delete": {"glyph": "E74D", "color": "#FF00AA"}}}
        """;

    [Fact]
    public void ReadsAGoodPackage()
    {
        var (m, files) = Skins.ReadPackage(Zip(("skin.json", Utf8(Manifest)), ("add.png", Png)));
        Assert.Equal("neon", m.Id);
        Assert.Equal("add.png", m.Buttons["AddUrl"].Image);
        Assert.Equal(2, files.Count);
    }

    [Fact]
    public void AcceptsAByteOrderMark()
    {
        var (m, _) = Skins.ReadPackage(Zip(("skin.json", [0xEF, 0xBB, 0xBF, .. Utf8(Manifest)]), ("add.png", Png)));
        Assert.Equal("Neon", m.Name);
    }

    [Theory]
    [InlineData("..\\evil.png")]
    [InlineData("sub/add.png")]
    [InlineData("run.exe")]
    [InlineData("/abs.png")]
    public void RefusesUnexpectedFiles(string name) =>
        Assert.Throws<FormatException>(() => Skins.ReadPackage(Zip(("skin.json", Utf8(Manifest)), ("add.png", Png), (name, Png))));

    [Fact]
    public void RefusesBadContent()
    {
        // A "picture" that is not a PNG.
        Assert.Throws<FormatException>(() => Skins.ReadPackage(Zip(("skin.json", Utf8(Manifest)), ("add.png", Utf8("MZ not a png")))));
        // The manifest names a picture the package lacks.
        Assert.Throws<FormatException>(() => Skins.ReadPackage(Zip(("skin.json", Utf8(Manifest)))));
        // No manifest.
        Assert.Throws<FormatException>(() => Skins.ReadPackage(Zip(("add.png", Png))));
        // Too large.
        Assert.Throws<FormatException>(() => Skins.ReadPackage(Zip(("skin.json", Utf8(Manifest)), ("add.png", [.. Png, .. new byte[Skins.MaxEntryBytes]]))));
        // Bad id, colour, glyph, button.
        foreach (var bad in new[]
        {
            Manifest.Replace("\"neon\"", "\"../x\""),
            Manifest.Replace("#FF00AA", "red"),
            Manifest.Replace("E74D", "E74"),
            Manifest.Replace("\"Delete\"", "\"FormatDisk\""),
            "not json",
        })
            Assert.Throws<FormatException>(() => Skins.ReadPackage(Zip(("skin.json", Utf8(bad)), ("add.png", Png))));
    }

    [Fact]
    public void BuiltInSkinsAreValid()
    {
        foreach (var s in Skins.BuiltIn) Skins.Validate(s);
        Assert.Equal("classic", Skins.BuiltIn[0].Id);
    }
}
