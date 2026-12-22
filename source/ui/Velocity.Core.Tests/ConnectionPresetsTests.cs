using Velocity.Core;

namespace Velocity.Core.Tests;

public class ConnectionPresetsTests
{
    [Fact]
    public void PresetsMatchTheirOwnNumbersOnly()
    {
        foreach (var p in ConnectionPresets.All)
            Assert.Same(p, ConnectionPresets.Match(p.ConnectionsPerDownload, p.ConnectionsPerServer, p.DownloadsAtOnce));
        Assert.Null(ConnectionPresets.Match(8, 0, 4));
        // Faster lines get more connections, never fewer.
        var list = ConnectionPresets.All;
        for (int i = 1; i < list.Count; i++)
            Assert.True(list[i].ConnectionsPerDownload > list[i - 1].ConnectionsPerDownload);
    }
}
