using System.Text;
using Velocity.Core.Ipc;

namespace Velocity.Core.Tests;

public class FrameCodecTests
{
    // Shared test vector: must stay byte-identical with vdm-proto's
    // `shared_test_vector` test in core/crates/vdm-proto/src/lib.rs.
    private const string VectorJson = "{\"id\":1,\"type\":\"ping\"}";
    private static readonly byte[] VectorBytes =
        [0x16, 0x00, 0x00, 0x00, .. Encoding.UTF8.GetBytes(VectorJson)];

    [Fact]
    public async Task Encodes_shared_test_vector()
    {
        var ms = new MemoryStream();
        await FrameCodec.WriteFrameAsync(ms, Encoding.UTF8.GetBytes(VectorJson));
        Assert.Equal(VectorBytes, ms.ToArray());
    }

    [Fact]
    public async Task Decodes_shared_test_vector()
    {
        var frame = await FrameCodec.ReadFrameAsync(new MemoryStream(VectorBytes));
        Assert.Equal(VectorJson, Encoding.UTF8.GetString(frame!));
    }

    [Fact]
    public async Task Round_trips_multiple_frames_including_empty_and_unicode()
    {
        var ms = new MemoryStream();
        string[] payloads = ["", "{}", "{\"name\":\"résumé 日本語 😀\"}"];
        foreach (var p in payloads) await FrameCodec.WriteFrameAsync(ms, Encoding.UTF8.GetBytes(p));
        ms.Position = 0;
        foreach (var p in payloads)
            Assert.Equal(p, Encoding.UTF8.GetString((await FrameCodec.ReadFrameAsync(ms))!));
        Assert.Null(await FrameCodec.ReadFrameAsync(ms));
    }

    [Fact]
    public async Task Rejects_oversized_length_header()
    {
        var bytes = new byte[] { 0x01, 0x00, 0x00, 0x01 }; // 16 MiB + 1
        await Assert.ThrowsAsync<InvalidDataException>(() => FrameCodec.ReadFrameAsync(new MemoryStream(bytes)));
        var huge = new byte[] { 0xFF, 0xFF, 0xFF, 0xFF };
        await Assert.ThrowsAsync<InvalidDataException>(() => FrameCodec.ReadFrameAsync(new MemoryStream(huge)));
    }

    [Fact]
    public async Task Rejects_truncated_header_and_payload()
    {
        await Assert.ThrowsAsync<InvalidDataException>(() => FrameCodec.ReadFrameAsync(new MemoryStream([0x05, 0x00])));
        await Assert.ThrowsAsync<InvalidDataException>(
            () => FrameCodec.ReadFrameAsync(new MemoryStream([0x05, 0x00, 0x00, 0x00, 0x41])));
    }

    [Fact]
    public async Task Refuses_to_write_oversized_payload()
    {
        var big = new byte[FrameCodec.MaxFrameLength + 1];
        await Assert.ThrowsAsync<ArgumentException>(() => FrameCodec.WriteFrameAsync(new MemoryStream(), big));
    }
}
