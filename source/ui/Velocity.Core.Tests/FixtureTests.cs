using System.Text.Json;
using System.Text.Json.Nodes;
using Velocity.Core.Ipc;

namespace Velocity.Core.Tests;

/// <summary>
/// Contract tests: the fixtures are written by the Rust test
/// `vdm-core::service::write_ipc_fixtures` from the real Rust types.
/// </summary>
public class FixtureTests
{
    private static JsonElement Load(string name) => JsonDocument.Parse(File.ReadAllText(RepoPaths.Fixture(name))).RootElement;

    [Fact]
    public void Progress_event()
    {
        var ev = Assert.IsType<ProgressEvent>(ServerMessages.ParseEvent(Load("event_progress")));
        var item = Assert.Single(ev.Items);
        Assert.Equal(12, item.Id);
        Assert.Equal("file.zip", item.FileName);
        Assert.Equal(4_000_000_000UL, item.Downloaded);
        Assert.Equal(10_000_000_000UL, item.Total);
        Assert.Equal(1_234_567UL, item.Speed);
        Assert.Equal(8u, item.Connections);
    }

    [Fact]
    public void Changed_event_has_full_download_info()
    {
        var ev = Assert.IsType<ChangedEvent>(ServerMessages.ParseEvent(Load("event_changed")));
        var d = ev.Download;
        Assert.Equal("file.zip", d.FileName);
        Assert.Equal("Compressed", d.Category);
        Assert.Equal(DownloadStatus.Downloading, d.Status);
        Assert.True(d.Resumable);
        Assert.Null(d.FinalPath);
        Assert.Null(d.CompletedAt);
        Assert.Equal(1_796_966_866, d.CreatedAt);
        Assert.Equal(512_000UL, d.SpeedLimit);
        Assert.Equal("main", d.QueueId);
        Assert.Equal(3000, d.Position);
        Assert.Equal("Holiday pictures", d.Description);
        Assert.Equal(1_796_966_900, d.LastTryAt);
        Assert.True(d.After.HideDialog);
        Assert.Equal("exit", Assert.Single(d.After.Actions).Kind);
    }

    [Fact]
    public void Removed_event() =>
        Assert.Equal([3L, 4L], Assert.IsType<RemovedEvent>(ServerMessages.ParseEvent(Load("event_removed"))).Ids);

    [Fact]
    public void Responses_deserialize()
    {
        var list = Load("response_list").GetProperty("result").Deserialize<List<DownloadInfo>>(Json.Options)!;
        Assert.Equal(12, Assert.Single(list).Id);

        var err = Load("response_error");
        Assert.False(err.GetProperty("ok").GetBoolean());
        Assert.Equal("no such download", err.GetProperty("error").GetString());

        var detail = Load("response_detail").GetProperty("result").Deserialize<DownloadDetail>(Json.Options)!;
        Assert.Equal(2, detail.Segments.Count);
        Assert.True(detail.Segments[0].Active);
        Assert.Equal(5_000_000_000UL, detail.Segments[0].End);
        Assert.Equal("\"abc\"", detail.Etag);

        var s = Load("response_settings").GetProperty("result").Deserialize<Settings>(Json.Options)!;
        Assert.Equal(4u, s.MaxParallel);
        Assert.Equal(["mp4", "mkv"], Assert.Single(s.Categories).Extensions);
        Assert.Null(s.TempDir);
    }

    [Fact]
    public void Requests_we_send_match_the_rust_wire_format()
    {
        // Serialize the C# request the way CoreClient does and compare with the
        // fixture produced by Rust (ignoring null/absent optional fields).
        var add = JsonSerializer.SerializeToNode(new AddRequest { Url = "https://example.test/a.iso", Connections = 16 }, Json.Options)!.AsObject();
        add["id"] = 9;
        add["type"] = "add";
        var expected = JsonNode.Parse(File.ReadAllText(RepoPaths.Fixture("request_add")))!.AsObject();
        foreach (var (k, v) in expected)
        {
            if (v is null) continue;
            Assert.True(add.ContainsKey(k), $"missing {k}");
            Assert.Equal(v.ToJsonString(), add[k]!.ToJsonString());
        }
    }

    [Fact]
    public void Browser_settings_and_pending_adds()
    {
        var s = Load("response_settings").GetProperty("result").Deserialize<Settings>(Json.Options)!;
        Assert.True(s.Browser.Enabled);
        Assert.True(s.Browser.ConfirmDialog);
        Assert.False(s.Browser.SendCookies);
        Assert.Contains("zip", s.Browser.Extensions);
        Assert.Equal("system", s.Network.ProxyMode);
        Assert.Equal("alt", s.Browser.BypassKey);
        Assert.True(s.ShowCompleteDialog);
        Assert.Equal("ask", s.DuplicateAction);
        Assert.False(s.Dialup.Enabled);
        Assert.Equal(3u, s.Dialup.Attempts);
        Assert.False(s.Sounds.Complete.Enabled);
        Assert.Empty(s.Network.HostLimits);
        Assert.False(s.Updates.AutoCheck);
        Assert.Equal("", s.Updates.Url);
        Assert.Equal("stable", s.Updates.Channel);
        Assert.False(s.Scan.Enabled);
        Assert.Equal(16u, s.Network.MaxConnectionsPerHost);
        Assert.Equal(["<local>"], s.Network.ProxyBypass);
        Assert.Equal(["main", "sync"], s.Queues.Select(q => q.Id));
        Assert.Equal(60u, s.Queues[1].SyncMinutes);
        Assert.Equal("none", s.Queues[0].After.Kind);
        Assert.True(s.PreventSleep);
        Assert.False(s.ClipboardMonitor);
        Assert.Equal(1024UL, s.Quota.Megabytes);
        Assert.True(s.Browser.SelectionButton);
        Assert.False(s.Browser.UseBrowserProxy);
        Assert.Null(s.Queues[0].MaxRetries);
        Assert.Empty(s.Media.PanelTypes);
        Assert.Empty(s.Media.PanelHidden);
        // Everything Rust sends in the settings has a place in the C# classes,
        // or saving Options would lose it.
        AssertCovers(Load("response_settings").GetProperty("result"), JsonSerializer.SerializeToElement(s, Json.Options), "settings");

        var p = Assert.Single(Load("response_pending").GetProperty("result").Deserialize<List<PendingAdd>>(Json.Options)!);
        Assert.Equal(3UL, p.PendingId);
        Assert.Equal("sid=abc", p.Add.Cookie);
        Assert.Equal("Downloads page", p.Add.PageTitle);
        Assert.IsType<PendingAddEvent>(ServerMessages.ParseEvent(Load("event_pending_add")));
    }

    private static void AssertCovers(JsonElement rust, JsonElement cs, string path)
    {
        if (rust.ValueKind == JsonValueKind.Object)
            foreach (var p in rust.EnumerateObject())
            {
                if (p.Value.ValueKind == JsonValueKind.Null) continue;
                Assert.True(cs.TryGetProperty(p.Name, out var v), $"{path}.{p.Name} is missing in C#");
                AssertCovers(p.Value, v, $"{path}.{p.Name}");
            }
        else if (rust.ValueKind == JsonValueKind.Array)
            foreach (var (a, b) in rust.EnumerateArray().Zip(cs.EnumerateArray())) AssertCovers(a, b, path + "[]");
    }

    [Fact]
    public void Update_event()
    {
        var ev = Assert.IsType<UpdateEvent>(ServerMessages.ParseEvent(Load("event_update")));
        Assert.True(ev.Status.KeyConfigured);
        Assert.Equal("available", ev.Status.State);
        Assert.Equal(1_796_966_000, ev.Status.CheckedAt);
        Assert.Equal("0.2.0", ev.Status.Latest!.Version);
        Assert.Equal(98_765_432UL, ev.Status.Latest.Size);
        Assert.Equal("https://example.test/notes", ev.Status.Latest.NotesUrl);
        Assert.Null(ev.Status.Error);
    }

    [Fact]
    public void Grabber_messages()
    {
        var ev = Assert.IsType<GrabberEvent>(ServerMessages.ParseEvent(Load("event_grabber")));
        Assert.Equal(4, ev.Run.ProjectId);
        Assert.Equal("crawling", ev.Run.State);
        Assert.Equal(40u, ev.Run.Files);
        Assert.Equal(9u, ev.Run.PagesWaiting);
        Assert.Equal(2u, ev.Run.Depth);
        Assert.Equal(345_678UL, ev.Run.Bytes);
        Assert.Equal("https://site.example.test/gallery/", ev.Run.Current);

        var r = Load("response_grabber_results").GetProperty("result").Deserialize<GrabberResults>(Json.Options)!;
        Assert.Equal("ready", r.Run.State);
        Assert.Equal(1_796_966_900, r.Run.FinishedAt);
        var f = Assert.Single(r.Files);
        Assert.Equal(123_456UL, f.Size);
        Assert.Equal("site.example.test/img/a.jpg", f.LocalPath);
        Assert.Equal("unchanged", f.Status);
        Assert.Equal(77, f.DownloadId);

        // The project the UI sends has the Rust field names and defaults.
        var p = new GrabberProject
        {
            Name = "Gallery",
            StartUrl = "https://site.example.test/",
            FileTypes = ["jpg", "png"],
            Exclude = ["re:thumb_\\d+"],
            MinSize = 10_000,
        };
        var sent = JsonSerializer.SerializeToNode(p, Json.Options)!.AsObject();
        var expected = JsonNode.Parse(File.ReadAllText(RepoPaths.Fixture("request_grabber_save")))!["project"]!.AsObject();
        foreach (var (k, v) in expected)
        {
            // Nulls are left out by the UI, which Rust reads as None.
            if (v is null) { Assert.False(sent.ContainsKey(k) && sent[k] is not null, k); continue; }
            Assert.True(sent.ContainsKey(k), $"missing {k}");
            Assert.True(JsonNode.DeepEquals(v, sent[k]), $"{k}: {sent[k]}");
        }
        Assert.All(sent, kv => Assert.True(expected.ContainsKey(kv.Key), $"unknown field {kv.Key}"));
    }

    [Fact]
    public void Unknown_events_are_ignored() =>
        Assert.Null(ServerMessages.ParseEvent(JsonDocument.Parse("""{"type":"event","event":"from_the_future"}""").RootElement));
}
