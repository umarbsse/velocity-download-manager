namespace Velocity.Core.Tests;

public class CommandLineTests
{
    private const string Url = "https://example.test/a.zip";
    private static CommandLine Parse(params string[] args) => CommandLine.Parse(args, @"C:\work");

    [Fact]
    public void Nothing_opens_the_window() => Assert.True(Parse() is { IsEmpty: true, Error: null });

    [Fact]
    public void Started_in_the_background_by_the_service()
    {
        Assert.True(Parse("/background") is { Background: true, IsEmpty: true, NeedsWindow: false, Error: null });
        Assert.False(Parse().Background);
        Assert.NotNull(Parse("/background", "/n").Error);
    }

    [Fact]
    public void Switches_of_a_download()
    {
        var c = Parse("/d", Url, "/p", @"D:\Files", "/f", "b.zip", "/n", "/q", "/h");
        Assert.Null(c.Error);
        Assert.False(c.NeedsWindow);
        var r = c.ToRequest()!;
        Assert.Equal((Url, @"D:\Files", "b.zip", true, "main", true), (r.Url, r.DestDir, r.FileName, r.Start, r.QueueId, r.AllowDuplicate));
        Assert.Equal(["hangup", "exit"], r.After!.Actions.Select(a => a.Kind));
    }

    [Fact]
    public void Adding_to_the_queue_and_starting_it()
    {
        var add = Parse("/D", Url, "/A");
        Assert.False(add.ToRequest()!.Start);
        Assert.Null(add.ToRequest()!.After);
        Assert.True(Parse("/s") is { StartQueue: true, IsEmpty: false, NeedsWindow: false, Error: null });
        Assert.True(Parse("/s", "/n") is { StartQueue: true, Error: null });
    }

    [Fact]
    public void A_bare_address_is_asked_about() => Assert.True(Parse(Url) is { Url: Url, NeedsWindow: true });

    [Fact]
    public void Folders_are_made_absolute()
    {
        Assert.Equal(@"C:\work\sub", Parse("/d", Url, "/p", "sub").Folder);
        Assert.Equal(@"D:\Files\", Parse("/d", Url, "/p", "D:\\Files\\\"").Folder);
    }

    [Theory]
    [InlineData("/d")]
    [InlineData("/d", "file:///C:/x")]
    [InlineData("/d", Url, "/f", @"..\x")]
    [InlineData("/d", Url, "/f")]
    [InlineData("/x")]
    [InlineData("/n")]
    [InlineData("/p", @"C:\x")]
    [InlineData("whatever")]
    public void Mistakes_are_reported(params string[] args) => Assert.NotNull(Parse(args).Error);

    [Theory]
    [InlineData("vdm:" + Url)]
    [InlineData("VDM://" + Url)]
    [InlineData("vdm://https//example.test/a.zip")]
    public void Links_always_ask_and_carry_nothing_else(string link)
    {
        var c = Parse(link, "/n", "/p", @"C:\Windows", "/q", "/s");
        Assert.Equal(Url, c.Url);
        Assert.True(c is { NeedsWindow: true, Silent: false, Folder: null, Quit: false, StartQueue: false, Error: null });
        Assert.Null(c.ToRequest()!.After);
    }

    [Theory]
    [InlineData("vdm:")]
    [InlineData("vdm:file:///C:/Windows/x.exe")]
    [InlineData("vdm:javascript:alert(1)")]
    [InlineData("vdm:https://example.test/a /n")]
    public void Other_links_are_refused(string link) => Assert.True(Parse(link) is { Url: null, Error: not null });
}

public class LanguageFilesTests
{
    private static readonly Dictionary<string, string> English = new()
    {
        ["Ok"] = "OK", ["Count"] = "{0} of {1} files", ["Filter"] = "All|*.*", ["Name"] = "{file} is ready",
    };

    [Fact]
    public void Good_texts_are_taken_and_unusable_ones_left_out()
    {
        var f = LanguageFiles.Parse("""
            {"code":"it","name":"Italiano","texts":{"Ok":"Va bene","Count":"{1}: {0} file","Filter":"Tutti|*.exe","Name":"pronto","Other":"x"}}
            """, English);
        Assert.Equal(("it", "Italiano"), (f.Code, f.Name));
        Assert.Equal(new Dictionary<string, string> { ["Ok"] = "Va bene", ["Count"] = "{1}: {0} file" }, f.Texts);
        // What is written can be read again.
        Assert.Equal(f.Texts, LanguageFiles.Parse(LanguageFiles.Write(f.Code, f.Name, f.Texts), English).Texts);
    }

    [Theory]
    [InlineData("")]
    [InlineData("[]")]
    [InlineData("""{"code":"../x","name":"X","texts":{"Ok":"a"}}""")]
    [InlineData("""{"code":"it","name":"","texts":{"Ok":"a"}}""")]
    [InlineData("""{"code":"it","name":"X"}""")]
    [InlineData("""{"code":"it","name":"X","texts":{"Ok":"OK","Count":"{0}"}}""")]
    [InlineData("""{"code":"xx","name":"X","texts":{"Ok":"a"}}""")]
    public void Broken_files_are_refused(string json) => Assert.Throws<FormatException>(() => LanguageFiles.Parse(json, English));

    [Theory]
    [InlineData("{0} of {1} files", "{0} di {1", false)]
    [InlineData("{0} of {1} files", "{0} di {1} }", false)]
    [InlineData("Plain", "50 % {", true)]
    [InlineData("Plain", "", false)]
    public void Placeholders_must_match(string en, string tr, bool ok) => Assert.Equal(ok, LanguageFiles.Fits(en, tr));

    [Fact]
    public void Damaged_files_never_crash()
    {
        string good = LanguageFiles.Write("it", "Italiano", new Dictionary<string, string> { ["Ok"] = "Va bene", ["Count"] = "{1}: {0}" });
        var rnd = new Random(7);
        for (int i = 0; i < 5000; i++)
        {
            var c = good.ToCharArray();
            for (int n = rnd.Next(1, 6); n > 0; n--) c[rnd.Next(c.Length)] = (char)rnd.Next(1, 256);
            try { LanguageFiles.Parse(new string(c), English); } catch (FormatException) { }
        }
    }
}
