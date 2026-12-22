namespace Velocity.Core;

/// <summary>
/// The numbers shown for a running download. vdmcore reports twice a second;
/// these glide to each report instead of jumping, and never show more bytes
/// than were reported.
/// </summary>
public sealed class LiveValues
{
    // Time constants: after this many seconds about two thirds of a change is shown.
    private const double SpeedSeconds = 1.0, BytesSeconds = 0.4;

    private double _speed, _bytes, _speedTarget, _bytesTarget;
    private bool _started, _running;

    public ulong Speed => (ulong)Math.Round(_speed);
    public ulong Downloaded => (ulong)Math.Round(_bytes);

    /// <summary>A new report. Stopped downloads and restarts are shown at once.</summary>
    public void Set(bool running, ulong speed, ulong downloaded)
    {
        bool first = !_started, begins = running && !_running;
        _started = true;
        _running = running;
        _speedTarget = running ? speed : 0;
        _bytesTarget = downloaded;
        if (!running || first) (_speed, _bytes) = (_speedTarget, _bytesTarget);
        else if (begins || _bytesTarget < _bytes) _bytes = _bytesTarget;
    }

    /// <summary>Moves on by the time passed; true when a shown number changed.</summary>
    public bool Advance(TimeSpan passed)
    {
        ulong speed = Speed, bytes = Downloaded;
        double t = Math.Max(0, passed.TotalSeconds);
        _speed = Glide(_speed, _speedTarget, t / SpeedSeconds);
        _bytes = Glide(_bytes, _bytesTarget, t / BytesSeconds);
        return speed != Speed || bytes != Downloaded;
    }

    private static double Glide(double from, double to, double t)
    {
        double next = to + (from - to) * Math.Exp(-t);
        return Math.Abs(next - to) < Math.Max(1024, to * 0.001) ? to : next;
    }
}
