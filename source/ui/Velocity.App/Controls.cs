using System.Globalization;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Media;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>Draws the file as a bar: downloaded parts filled, active connections highlighted.</summary>
public sealed class SegmentBar : FrameworkElement
{
    private IReadOnlyList<SegmentInfo> _segments = [];
    private ulong _total;

    public SegmentBar()
    {
        Height = 16;
        SnapsToDevicePixels = true;
    }

    public void Update(IReadOnlyList<SegmentInfo> segments, ulong? total)
    {
        _segments = segments;
        _total = total ?? 0;
        ulong done = segments.Aggregate(0UL, (a, s) => a + (s.Pos - s.Start));
        int active = segments.Count(s => s.Active);
        AutomationProperties.SetName(this,
            _total > 0 ? Loc.F("Progress_SegmentsSummary", (done * 100.0 / _total).ToString("0", CultureInfo.CurrentCulture), segments.Count, active) : Loc.T("Progress_SizeUnknown"));
        InvalidateVisual();
    }

    private static Brush Gradient(bool active, bool track)
    {
        if (SystemParameters.HighContrast) return track ? SystemColors.WindowBrush : active ? SystemColors.HotTrackBrush : SystemColors.HighlightBrush;
        string[] c = track ? ["#EAF1FC", "#C3D5F1", "#E3ECFA"] : active ? ["#5B9BF0", "#1D55C8", "#4A8BEA"] : ["#4C86E0", "#0C3FA8", "#3A74D4"];
        if (track && !Theme.IsClassic) c = ["#3A4048", "#2A2F36", "#3A4048"];
        var stops = new GradientStopCollection(c.Select((x, i) => new GradientStop((Color)ColorConverter.ConvertFromString(x), i / 2.0)));
        return new LinearGradientBrush(stops, 90);
    }

    protected override void OnRender(DrawingContext dc)
    {
        var edge = new Pen(new SolidColorBrush(Color.FromRgb(0x8A, 0x9C, 0xBC)), 1);
        dc.DrawRectangle(Gradient(false, true), edge, new Rect(0.5, 0.5, Math.Max(0, ActualWidth - 1), ActualHeight - 1));
        if (_total == 0 || ActualWidth <= 2) return;
        Brush done = Gradient(false, false), active = Gradient(true, false);
        double scale = (ActualWidth - 2) / _total;
        foreach (var s in _segments)
        {
            double w = Math.Max(s.Pos > s.Start ? 1 : 0, (s.Pos - s.Start) * scale);
            if (w > 0) dc.DrawRectangle(s.Active ? active : done, null, new Rect(1 + s.Start * scale, 1, w, ActualHeight - 2));
        }
    }
}

/// <summary>Rolling speed chart (last two minutes).</summary>
public sealed class SpeedGraph : FrameworkElement
{
    private const int MaxSamples = 240; // 2 minutes at 2 samples/s
    private readonly Queue<ulong> _samples = new();

    public SpeedGraph()
    {
        Height = 90;
        SnapsToDevicePixels = true;
    }

    public void Add(ulong bytesPerSec)
    {
        _samples.Enqueue(bytesPerSec);
        while (_samples.Count > MaxSamples) _samples.Dequeue();
        AutomationProperties.SetName(this, Loc.F("Progress_SpeedGraphName", Fmt.Speed(bytesPerSec), Fmt.Speed(_samples.Max())));
        InvalidateVisual();
    }

    protected override void OnRender(DrawingContext dc)
    {
        var border = new Pen(new SolidColorBrush(Color.FromArgb(120, 128, 128, 128)), 1);
        dc.DrawRectangle(new SolidColorBrush(Color.FromArgb(20, 128, 128, 128)), border, new Rect(0, 0, ActualWidth, ActualHeight));
        if (_samples.Count < 2 || ActualWidth <= 0) return;
        double max = Math.Max(1, _samples.Max());
        double step = ActualWidth / (MaxSamples - 1);
        double x0 = ActualWidth - (_samples.Count - 1) * step;
        var geo = new StreamGeometry();
        using (var ctx = geo.Open())
        {
            ctx.BeginFigure(new Point(x0, ActualHeight), true, true);
            int i = 0;
            foreach (var v in _samples)
                ctx.LineTo(new Point(x0 + i++ * step, ActualHeight - v / max * (ActualHeight - 14)), true, true);
            ctx.LineTo(new Point(ActualWidth, ActualHeight), true, true);
        }
        geo.Freeze();
        var fill = SystemColors.AccentColorBrush.Clone();
        fill.Opacity = 0.35;
        dc.DrawGeometry(fill, new Pen(SystemColors.AccentColorBrush, 1.5), geo);
        var label = new FormattedText(Loc.F("Progress_Peak", Fmt.Speed((ulong)max)), CultureInfo.CurrentCulture, FlowDirection.LeftToRight,
            new Typeface("Segoe UI"), 11, SystemColors.ControlTextBrush, VisualTreeHelper.GetDpi(this).PixelsPerDip);
        dc.DrawText(label, new Point(4, 1));
    }
}
