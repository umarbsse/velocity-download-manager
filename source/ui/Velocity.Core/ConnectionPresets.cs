namespace Velocity.Core;

/// <summary>
/// "Connection type" presets (Options → Connection): typical connection
/// counts for a line speed. Choosing one fills in the numbers; any other
/// combination is "Custom".
/// </summary>
public static class ConnectionPresets
{
    public sealed record Preset(string Key, uint ConnectionsPerDownload, uint ConnectionsPerServer, uint DownloadsAtOnce);

    public static readonly IReadOnlyList<Preset> All =
    [
        new("slow", 2, 4, 2),        // mobile, satellite, under 10 Mbit/s
        new("medium", 4, 8, 3),      // DSL, 10–50 Mbit/s
        new("high", 8, 16, 4),       // cable, fibre, 50–500 Mbit/s
        new("veryhigh", 16, 32, 6),  // fibre above 500 Mbit/s
    ];

    /// <summary>The preset these numbers match, or null (custom).</summary>
    public static Preset? Match(uint perDownload, uint perServer, uint atOnce) =>
        All.FirstOrDefault(p => p.ConnectionsPerDownload == perDownload && p.ConnectionsPerServer == perServer && p.DownloadsAtOnce == atOnce);
}
