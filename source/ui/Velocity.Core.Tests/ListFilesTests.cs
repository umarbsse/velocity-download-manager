using Velocity.Core;
using Velocity.Core.Ipc;

namespace Velocity.Core.Tests;

public class ListFilesTests
{
    private const string Ef2 =
        "<\r\nhttps://a.test/one.zip\r\nreferer: https://a.test/page\r\nUser-Agent: UA/1\r\ncookie: s=1\r\nfilename: ..\\..\\evil.zip\r\nusername: u\r\npassword: secret\r\n>\r\n" +
        "<\r\nfile:///C:/Windows/win.ini\r\n>\r\n" +
        "<\r\nhttps://b.test/two.iso\r\nreferer: javascript:alert(1)\r\n>\r\n" +
        "<\r\nhttps://c.test/unclosed.bin\r\n";

    [Fact]
    public void ReadsIdmListsSafely()
    {
        var list = ListFiles.ParseEf2(Ef2);
        Assert.Equal(2, list.Count);
        Assert.Equal(new ListEntry("https://a.test/one.zip", "https://a.test/page", "UA/1", "s=1", "evil.zip"), list[0]);
        Assert.Equal(new ListEntry("https://b.test/two.iso"), list[1]); // bad referer dropped
    }

    [Fact]
    public void WritesAndReadsBack()
    {
        var entries = new[] { new ListEntry("https://a.test/x.zip", "https://a.test/", null, null, "x.zip"), new ListEntry("ftp://f.test/y") };
        Assert.Equal(entries, ListFiles.ParseEf2(ListFiles.WriteEf2(entries)));
        var text = ListFiles.WriteText(["https://a.test/1", "https://a.test/2"]);
        Assert.Equal(["https://a.test/1", "https://a.test/2"], ListFiles.Parse("list.txt", text).Select(e => e.Url));
        Assert.Equal(2, ListFiles.Parse("list.txt", ListFiles.WriteEf2(entries)).Count); // .ef2 content in a .txt
        Assert.Equal(["https://a.test/1"], ListFiles.ParseText("junk https://a.test/1 mailto:x https://a.test/1").Select(e => e.Url));
    }

    [Fact]
    public void LinksBehindTheLabelOfADraggedLink()
    {
        const string html = "Version:0.9\r\n<a href=\"https://out.test/\"><!--StartFragment--><a class=x href=\"https://a.test/x.zip?a=1&amp;b=2\">Get it</a>"
            + "<A HREF='https://a.test/y.zip'>y</A><a href=https://a.test/z.zip>z</a><a href=\"/relative\">r</a><a href=\"https://a.test/y.zip\">y</a><!--EndFragment--><a href=\"https://out.test/2\">";
        Assert.Equal(["https://a.test/x.zip?a=1&b=2", "https://a.test/y.zip", "https://a.test/z.zip"], ListFiles.LinksInHtml(html));
        foreach (var bad in new[] { "", "href=", "href=\"", "<a href=\"https://a.test/", "<!--EndFragment--><!--StartFragment-->" })
            Assert.Empty(ListFiles.LinksInHtml(bad));
    }

    [Fact]
    public void SettingsBackupRoundTripAndRejection()
    {
        var s = new Settings { MaxParallel = 7, DefaultDir = @"D:\Downloads", Theme = "dark" };
        var back = SettingsBackup.Read(SettingsBackup.Write(s, "0.2.0"));
        Assert.Equal(7u, back.MaxParallel);
        Assert.Equal(@"D:\Downloads", back.DefaultDir);
        Assert.Equal("dark", back.Theme);
        Assert.Throws<FormatException>(() => SettingsBackup.Read("{\"format\":\"other\",\"settings\":{}}"));
        Assert.Throws<FormatException>(() => SettingsBackup.Read("not json"));
    }
}
