using Velocity.Core;

namespace Velocity.Core.Tests;

public class LiveValuesTests
{
    private const ulong MB = 1024 * 1024;
    private static readonly TimeSpan Tick = TimeSpan.FromMilliseconds(150);

    [Fact]
    public void Speed_climbs_in_small_steps_and_arrives()
    {
        var v = new LiveValues();
        v.Set(true, 1 * MB, 0);
        v.Set(true, 5 * MB, 0);
        Assert.Equal(1 * MB, v.Speed);
        ulong last = v.Speed;
        int steps = 0;
        while (v.Speed < 5 * MB)
        {
            v.Advance(Tick);
            Assert.True(v.Speed >= last && v.Speed - last < MB * 7 / 10, $"jumped from {last} to {v.Speed}");
            last = v.Speed;
            Assert.True(++steps < 100);
        }
        Assert.True(steps > 10);
    }

    [Fact]
    public void Bytes_never_run_ahead_of_the_report()
    {
        var v = new LiveValues();
        v.Set(true, 0, 0);
        for (ulong r = 1; r < 10; r++)
        {
            v.Set(true, MB, r * MB);
            for (int i = 0; i < 4; i++) { v.Advance(Tick); Assert.InRange(v.Downloaded, (r - 1) * MB / 2, r * MB); }
        }
    }

    [Fact]
    public void Stop_and_restart_show_at_once()
    {
        var v = new LiveValues();
        v.Set(true, 5 * MB, 100 * MB);
        v.Set(false, 5 * MB, 120 * MB);
        Assert.Equal((0ul, 120 * MB), (v.Speed, v.Downloaded));
        v.Set(true, 5 * MB, 0);
        Assert.Equal((0ul, 0ul), (v.Speed, v.Downloaded));
        Assert.True(v.Advance(Tick));
        Assert.InRange(v.Speed, 1ul, MB);
    }

    [Fact]
    public void Nothing_changes_once_arrived()
    {
        var v = new LiveValues();
        v.Set(true, MB, MB);
        Assert.False(v.Advance(Tick));
    }
}
