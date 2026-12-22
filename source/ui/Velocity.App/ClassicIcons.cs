using System.Windows;
using System.Windows.Media;

namespace Velocity.App;

/// <summary>
/// Velocity's own line icons for the "Classic" toolbar skin: thin outlines
/// with a two-colour gradient, drawn on a 32×32 grid; grey when disabled.
/// </summary>
public sealed class ToolIcon : FrameworkElement
{
    private readonly string _key;

    public ToolIcon(string key)
    {
        _key = key;
        IsEnabledChanged += (_, _) => InvalidateVisual();
    }

    public static bool Has(string key) => Shapes.ContainsKey(key);

    private static string Gear()
    {
        var b = new System.Text.StringBuilder("M");
        for (int i = 0; i < 240; i++)
        {
            double a = i * Math.PI / 120, r = 13.6 + 1.7 * Math.Tanh(2.2 * Math.Sin(a * 12)) ;
            b.Append(FormattableString.Invariant($"{(i == 0 ? "" : " L")}{16 + r * Math.Cos(a):0.##},{16 + r * Math.Sin(a):0.##}"));
        }
        return b.Append(" Z M23,16 A7,7 0 1 1 9,16 A7,7 0 1 1 23,16").ToString();
    }

    private const string Circle = "M31,16 A15,15 0 1 1 1,16 A15,15 0 1 1 31,16 ";
    private const string Bin = "M3.5,6 H28.5 L28,10 H4 Z M12.5,5.5 V5 A3.5,3.5 0 0 1 19.5,5 V5.5 M5.5,10.5 L7.5,28.5 Q7.7,30.5 9.7,30.5 H22.3 Q24.3,30.5 24.5,28.5 L26.5,10.5 ";
    private const string Pages = "M7,26.5 H5 Q2.5,26.5 2.5,24 V4 Q2.5,1.5 5,1.5 H22 Q24.5,1.5 24.5,4 V6.5 M17,31 H10 Q7.5,31 7.5,28.5 V9 Q7.5,6.5 10,6.5 H27.5 Q30,6.5 30,9 V14 ";

    private static readonly Dictionary<string, (string Path, string From, string To)> Shapes = new()
    {
        ["AddUrl"] = ("M13.5,2 H18.5 Q21,2 21,4.5 V11 H27.5 Q30,11 30,13.5 V18.5 Q30,21 27.5,21 H21 V27.5 Q21,30 18.5,30 H13.5 Q11,30 11,27.5 V21 H4.5 Q2,21 2,18.5 V13.5 Q2,11 4.5,11 H11 V4.5 Q11,2 13.5,2 Z", "#58B368", "#3E86B8"),
        ["Resume"] = (Circle + "M16,9 V23 M10,17 L16,23 L22,17", "#2F9E6E", "#2A7DD1"),
        ["Pause"] = (Circle + "M12.5,11 H19.5 Q21,11 21,12.5 V19.5 Q21,21 19.5,21 H12.5 Q11,21 11,19.5 V12.5 Q11,11 12.5,11 Z", "#C2407A", "#7A4FC9"),
        ["ResumeAll"] = (Circle + "M11,9 V22 M6.5,17.5 L11,22 L15.5,17.5 M21,9 V22 M16.5,17.5 L21,22 L25.5,17.5", "#2F9E6E", "#2A7DD1"),
        ["PauseAll"] = ("M8,15.5 V20 M8,17 V6 A2.4,2.4 0 0 0 3.5,6 V21 Q4,31 15,31 H17 Q28,31 28.5,20 V13 A2.4,2.4 0 0 0 23.5,13 V17 M8,15 V3.5 A2.4,2.4 0 0 1 13,3.5 V14.5 M13,3 A2.4,2.4 0 0 1 18,3 V14.5 M18,4.5 A2.4,2.4 0 0 1 23.2,4.5 V17", "#D0503F", "#B0399A"),
        ["Delete"] = (Bin + "M13,15.5 V25 M19,15.5 V25", "#D8447A", "#5A58C8"),
        ["DeleteCompleted"] = (Bin + "M10.5,19.5 L15,24 L22,16", "#D8447A", "#5A58C8"),
        ["Options"] = (Gear(), "#4F74D2", "#9A55CF"),
        ["ManageQueues"] = ("M29.5,17.5 A13.5,13.5 0 1 1 2.5,17.5 A13.5,13.5 0 1 1 29.5,17.5 M3,10 A3.8,3.8 0 1 1 8.8,5.6 M29,10 A3.8,3.8 0 1 0 23.2,5.6 M12,16.5 L15.5,20 L22,13 M16,7.5 V8.3 M16,26.7 V27.5 M6,17.5 H6.8 M25.2,17.5 H26", "#9A62DC", "#C98A52"),
        ["StartQueue"] = (Pages + "M23.5,17 V30.5 M17.5,24.5 L23.5,30.5 L29.5,24.5", "#5B8DE0", "#6DB08C"),
        ["StopQueue"] = (Pages + "M18,18 H30 V30 H18 Z", "#6FA5DE", "#C23A62"),
        ["Grabber"] = (Circle + "M22.5,16 A6.5,15 0 1 1 9.5,16 A6.5,15 0 1 1 22.5,16 M1,16 H31 M3.5,8.5 H28.5 M3.5,23.5 H28.5", "#3FA0C8", "#4F6AD2"),
        ["TellFriend"] = ("M24,13 H18.5 C20.5,8 19.5,1.5 16.8,1.5 C13.8,1.5 15,5.5 12.5,8.2 C11,10 10.5,10.5 8.5,10.8 H4.3 A2.5,2.5 0 0 0 3.6,15.6 A2.5,2.5 0 0 0 3.2,20.4 A2.5,2.5 0 0 0 3.8,25.2 A2.4,2.4 0 0 0 5.3,29.8 H19 L24,27.5 M24,11.5 H30 V30 H24 Z", "#A070DC", "#5F8AD8"),
    };

    private static readonly Dictionary<string, Geometry> Cache = [];

    private static Geometry Geo(string key)
    {
        if (Cache.TryGetValue(key, out var g)) return g;
        g = Geometry.Parse(Shapes[key].Path);
        g.Freeze();
        return Cache[key] = g;
    }

    protected override void OnRender(DrawingContext dc)
    {
        if (!Shapes.TryGetValue(_key, out var s)) return;
        double scale = Math.Min(ActualWidth, ActualHeight) / 32;
        if (scale <= 0) return;
        Brush brush = SystemParameters.HighContrast
            ? (IsEnabled ? SystemColors.ControlTextBrush : SystemColors.GrayTextBrush)
            : IsEnabled
                ? new LinearGradientBrush((Color)ColorConverter.ConvertFromString(s.From), (Color)ColorConverter.ConvertFromString(s.To), new Point(0.1, 0), new Point(0.9, 1))
                : new SolidColorBrush(Theme.IsClassic ? Color.FromRgb(0xAC, 0xAC, 0xAC) : Color.FromRgb(0x70, 0x70, 0x70));
        var pen = new Pen(brush, 1.45) { LineJoin = PenLineJoin.Round, StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round };
        dc.PushTransform(new ScaleTransform(scale, scale));
        dc.DrawGeometry(null, pen, Geo(_key));
        dc.Pop();
    }

    protected override Size MeasureOverride(Size availableSize) => new(double.IsNaN(Width) ? 34 : Width, double.IsNaN(Height) ? 34 : Height);
}

/// <summary>Small 16×16 pictures of the category tree and the dialogs (Velocity's own drawings).</summary>
public static class SmallIcons
{
    private static readonly Dictionary<string, ImageSource> Cache = [];

    public static ImageSource Get(string name)
    {
        if (Cache.TryGetValue(name, out var img)) return img;
        var g = new DrawingGroup();
        using (var dc = g.Open())
        {
            dc.DrawRectangle(Brushes.Transparent, null, new Rect(0, 0, 16, 16));
            Draw(dc, name);
        }
        var d = new DrawingImage(g);
        d.Freeze();
        return Cache[name] = d;
    }

    private static Color C(string hex) => (Color)ColorConverter.ConvertFromString(hex);
    private static Brush B(string hex) => new SolidColorBrush(C(hex));
    private static Brush V(string top, string bottom) => new LinearGradientBrush(C(top), C(bottom), 90);
    private static Pen P(string hex, double w = 1) => new(B(hex), w) { LineJoin = PenLineJoin.Round, StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round };
    private static void Path(DrawingContext dc, string data, Brush? fill, Pen? pen = null) => dc.DrawGeometry(fill, pen, Geometry.Parse(data));

    private static void Folder(DrawingContext dc) =>
        Path(dc, "M0.5,3.5 Q0.5,2.5 1.5,2.5 H5.5 L7,4 H13 Q14,4 14,5 V13.5 H0.5 Z", V("#FFFBE0", "#F5E39A"), P("#C3A44A"));

    private static void Draw(DrawingContext dc, string name)
    {
        switch (name)
        {
            case "all":
                Path(dc, "M0.5,3.5 Q0.5,2.5 1.5,2.5 H5 L6.5,4 H12 Q13,4 13,5 V13.5 H0.5 Z", B("#EBCB62"), P("#B08F2E"));
                Path(dc, "M3,7 H15.5 L13,13.5 H0.7 Z", V("#FFF6BE", "#F6DC78"), P("#B08F2E"));
                break;
            case "unfinished":
                Folder(dc);
                Path(dc, "M9.3,6.5 H12.7 V10.2 H15 L11,14.8 L7,10.2 H9.3 Z", V("#5CC43C", "#1D8A14"), P("#126B0C", 0.8));
                break;
            case "finished":
                Folder(dc);
                Path(dc, "M4,9 L7.5,12.8 L14.8,5.2", null, P("#1B3F9C", 3.4));
                Path(dc, "M4,9 L7.5,12.8 L14.8,5.2", null, P("#3C74E8", 2));
                break;
            case "grabber":
                Folder(dc);
                dc.DrawEllipse(V("#8FD6FF", "#1C78D0"), P("#1560A8", 0.8), new Point(10.5, 10), 4.8, 4.8);
                Path(dc, "M5.8,10 H15.2 M10.5,5.2 V14.8 M10.5,5.2 Q7,10 10.5,14.8 M10.5,5.2 Q14,10 10.5,14.8", null, P("#E6F6FF", 0.7));
                break;
            case "queues":
                Path(dc, "M0.5,2.5 H4 L5,3.5 H9.5 V9.5 H0.5 Z", V("#FFFBE0", "#F5E39A"), P("#C3A44A", 0.9));
                Path(dc, "M3,5 H6.5 L7.5,6 H12.5 V11.8 H3 Z", V("#FFFBE0", "#F5E39A"), P("#C3A44A", 0.9));
                Path(dc, "M5.5,7.5 H9 L10,8.5 H15.5 V14.5 H5.5 Z", V("#FFFBE0", "#F5E39A"), P("#C3A44A", 0.9));
                break;
            case "queue":
                Path(dc, "M0.5,3.5 Q0.5,2.5 1.5,2.5 H5.5 L7,4 H13 Q14,4 14,5 V13.5 H0.5 Z", V("#FFFBE0", "#F5E39A"), P("#C3A44A"));
                dc.DrawEllipse(B("#FFFFFF"), P("#5A6FB8", 1), new Point(11, 10.5), 4.3, 4.3);
                Path(dc, "M11,8 V10.5 H13", null, P("#5A6FB8", 1));
                break;
            case "Compressed":
                Page(dc, "#FDF3CF", "#D9B45C");
                Path(dc, "M7.5,1 V11", null, new Pen(B("#A8741A"), 2.4) { DashStyle = new DashStyle([0.5, 0.5], 0), DashCap = PenLineCap.Flat });
                Path(dc, "M6,10.5 H9 V13.5 H6 Z", B("#E7BE4E"), P("#A8741A", 0.8));
                break;
            case "Documents": Page(dc, "#FFFFFF", "#8FA6CF"); break;
            case "Music":
                Path(dc, "M5.5,12.5 V3.5 L14,1.8 V10.8 M5.5,5.5 L14,3.8", null, P("#1F74C4", 1.7));
                dc.DrawEllipse(B("#2F8FE0"), P("#1F74C4", 0.6), new Point(3.6, 12.8), 2.4, 1.9);
                dc.DrawEllipse(B("#2F8FE0"), P("#1F74C4", 0.6), new Point(12.1, 11.1), 2.4, 1.9);
                break;
            case "Programs":
                dc.DrawRoundedRectangle(B("#FFFFFF"), P("#5560A0"), new Rect(0.5, 2.5, 14.5, 11), 1, 1);
                dc.DrawRectangle(V("#8A93D8", "#5A64B0"), null, new Rect(1, 3, 13.5, 3));
                break;
            case "Video":
                dc.DrawRectangle(B("#454B66"), null, new Rect(1, 1.5, 14, 13));
                dc.DrawRectangle(V("#9BE3EA", "#2FA9BC"), null, new Rect(4, 3, 8, 10));
                for (int i = 0; i < 4; i++) foreach (double x in new[] { 1.8, 12.9 }) dc.DrawRectangle(Brushes.White, null, new Rect(x, 2.8 + i * 3, 1.3, 1.6));
                break;
            case "Images":
                dc.DrawRectangle(V("#CFE8FF", "#FFFFFF"), P("#6C87B5"), new Rect(0.5, 2.5, 15, 11));
                Path(dc, "M1,13 L6,7 L9,10.5 L11,8.5 L15,13 Z", B("#5AA84F"));
                dc.DrawEllipse(B("#F6C33B"), null, new Point(12, 5.5), 1.5, 1.5);
                break;
            case "failed":
                Folder(dc);
                Path(dc, "M8.5,8 L14,13.5 M14,8 L8.5,13.5", null, P("#C62828", 2));
                break;
            default: Page(dc, "#F3F5F9", "#98A2B8"); break;
        }
    }

    private static void Page(DrawingContext dc, string fill, string edge)
    {
        Path(dc, "M2.5,0.5 H10 L13.5,4 V15.5 H2.5 Z", V("#FFFFFF", fill), P(edge));
        Path(dc, "M10,0.5 V4 H13.5", null, P(edge, 0.8));
    }

    /// <summary>The application's icon at the wanted size.</summary>
    public static ImageSource App { get; } = new System.Windows.Media.Imaging.BitmapImage(new Uri("pack://application:,,,/velocity.ico"));
}
