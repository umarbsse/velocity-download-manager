using System.Buffers.Binary;

namespace Velocity.Core.Ipc;

/// <summary>
/// Wire format shared with <c>vdm-proto</c> (Rust): a 4-byte little-endian payload
/// length followed by that many bytes of UTF-8 JSON.
/// </summary>
public static class FrameCodec
{
    /// <summary>Largest accepted payload. Matches <c>vdm_proto::MAX_FRAME_LEN</c>.</summary>
    public const int MaxFrameLength = 16 * 1024 * 1024;

    public static async Task WriteFrameAsync(Stream stream, ReadOnlyMemory<byte> payload, CancellationToken ct = default)
    {
        if (payload.Length > MaxFrameLength)
            throw new ArgumentException($"Frame of {payload.Length} bytes exceeds {MaxFrameLength}.", nameof(payload));
        var header = new byte[4];
        BinaryPrimitives.WriteInt32LittleEndian(header, payload.Length);
        await stream.WriteAsync(header, ct).ConfigureAwait(false);
        await stream.WriteAsync(payload, ct).ConfigureAwait(false);
        await stream.FlushAsync(ct).ConfigureAwait(false);
    }

    /// <summary>
    /// Reads one frame. Returns <c>null</c> on a clean end of stream before a header.
    /// Throws <see cref="InvalidDataException"/> on an oversized or truncated frame.
    /// </summary>
    public static async Task<byte[]?> ReadFrameAsync(Stream stream, CancellationToken ct = default)
    {
        var header = new byte[4];
        int got = await ReadFullyAsync(stream, header, ct).ConfigureAwait(false);
        if (got == 0) return null;
        if (got < 4) throw new InvalidDataException("Stream ended inside a frame header.");

        uint len = BinaryPrimitives.ReadUInt32LittleEndian(header);
        if (len > MaxFrameLength)
            throw new InvalidDataException($"Frame length {len} exceeds {MaxFrameLength}.");

        var payload = new byte[len];
        got = await ReadFullyAsync(stream, payload, ct).ConfigureAwait(false);
        if (got < len) throw new InvalidDataException("Stream ended inside a frame payload.");
        return payload;
    }

    private static async Task<int> ReadFullyAsync(Stream stream, Memory<byte> buffer, CancellationToken ct)
    {
        int total = 0;
        while (total < buffer.Length)
        {
            int n = await stream.ReadAsync(buffer[total..], ct).ConfigureAwait(false);
            if (n == 0) break;
            total += n;
        }
        return total;
    }
}
