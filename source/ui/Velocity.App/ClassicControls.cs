using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Velocity.App;

/// <summary>Dotted lines joining the nodes of the category tree (part of a TreeViewItem's template).</summary>
public sealed class TreeLines : FrameworkElement
{
    public double RowHeight { get; set; } = 16;

    protected override void OnRender(DrawingContext dc)
    {
        if (TemplatedParent is not TreeViewItem item || ItemsControl.ItemsControlFromItemContainer(item) is not { } owner) return;
        int i = owner.ItemContainerGenerator.IndexFromContainer(item);
        double row = item.Template.FindName("PART_Header", item) is FrameworkElement h && h.ActualHeight > 0 ? h.ActualHeight : RowHeight;
        double mid = Math.Floor(row / 2) + 0.5, x = 9.5;
        var pen = new Pen(SystemColors.GrayTextBrush, 1) { DashStyle = new DashStyle([1, 1], 0), DashCap = PenLineCap.Flat };
        double top = i == 0 && owner is TreeView ? mid : 0;
        double bottom = i == owner.Items.Count - 1 ? mid : ActualHeight;
        if (bottom > top) dc.DrawLine(pen, new Point(x, top), new Point(x, bottom));
        dc.DrawLine(pen, new Point(x, mid), new Point(ActualWidth, mid));
    }
}

/// <summary>
/// The grid lines of the download list. They continue below the last row to
/// the bottom of the list, as in classic Windows list views, so they are drawn
/// behind the (transparent) DataGrid instead of by its rows.
/// </summary>
public sealed class ListLines : FrameworkElement
{
    private DataGrid? _grid;
    private ScrollViewer? _scroll;
    private string _state = "";

    public void Attach(DataGrid grid)
    {
        _grid = grid;
        grid.LayoutUpdated += (_, _) =>
        {
            _scroll ??= Find(grid);
            string s = string.Join("|", grid.Columns.Where(c => c.Visibility == Visibility.Visible).OrderBy(c => c.DisplayIndex).Select(c => c.ActualWidth.ToString("0.#")))
                + $"/{_scroll?.HorizontalOffset:0.#}/{grid.RowHeight}/{grid.ActualWidth}x{grid.ActualHeight}";
            if (s == _state) return;
            _state = s;
            InvalidateVisual();
        };
        Theme.Changed += InvalidateVisual;
    }

    private static ScrollViewer? Find(DependencyObject o)
    {
        for (int i = 0; i < VisualTreeHelper.GetChildrenCount(o); i++)
        {
            var c = VisualTreeHelper.GetChild(o, i);
            if (c is ScrollViewer s) return s;
            if (Find(c) is { } r) return r;
        }
        return null;
    }

    protected override void OnRender(DrawingContext dc)
    {
        if (_grid is null || ActualHeight < 1) return;
        if (Theme.IsClassic) dc.DrawRectangle(SystemColors.WindowBrush, null, new Rect(RenderSize));
        double row = _grid.RowHeight, head = double.IsNaN(_grid.ColumnHeaderHeight) ? 25 : _grid.ColumnHeaderHeight;
        if (!(row > 4)) return;
        var pen = new Pen(TryFindResource("Vdm.GridLine") as Brush ?? Brushes.LightGray, 1);
        dc.PushClip(new RectangleGeometry(new Rect(RenderSize)));
        for (double y = head + row + 0.5; y < ActualHeight; y += row) dc.DrawLine(pen, new Point(0, y), new Point(ActualWidth, y));
        double x = 0.5 - (_scroll?.HorizontalOffset ?? 0);
        foreach (var c in _grid.Columns.Where(c => c.Visibility == Visibility.Visible).OrderBy(c => c.DisplayIndex))
        {
            x += c.ActualWidth;
            if (x >= 0 && x < ActualWidth) dc.DrawLine(pen, new Point(Math.Round(x) + 0.5, head), new Point(Math.Round(x) + 0.5, ActualHeight));
        }
        dc.Pop();
    }
}
