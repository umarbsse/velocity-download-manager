using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace Velocity.App;

/// <summary>
/// Small always-on-top window that accepts links dragged from any program
/// (browsers, mail, documents) and opens the add dialog with them. Drag it to
/// move it; double-click to open Velocity; right-click to hide it.
/// </summary>
public sealed class DropTargetWindow : Window
{
    private readonly MainWindow _main;
    private readonly Border _box;

    public DropTargetWindow(MainWindow main)
    {
        _main = main;
        WindowStyle = WindowStyle.None;
        ResizeMode = ResizeMode.NoResize;
        ShowInTaskbar = false;
        Topmost = true;
        AllowDrop = true;
        Width = Height = 64;
        Title = Loc.T("DropTarget_Name");
        AutomationProperties.SetAutomationId(this, "DropTarget");
        Background = Brushes.Transparent;
        ToolTip = Loc.T("DropTarget_Name");

        _box = new Border
        {
            CornerRadius = new CornerRadius(10),
            BorderThickness = new Thickness(2),
            Child = new TextBlock
            {
                Text = "⬇",
                FontSize = 30,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
            },
        };
        _box.SetResourceReference(Border.BackgroundProperty, SystemColors.WindowBrushKey);
        _box.SetResourceReference(Border.BorderBrushProperty, SystemColors.HighlightBrushKey);
        ((TextBlock)_box.Child).SetResourceReference(TextBlock.ForegroundProperty, SystemColors.HighlightBrushKey);
        Content = _box;

        var menu = new ContextMenu();
        var open = new MenuItem { Header = Loc.T("DropTarget_Open") };
        open.Click += (_, _) => _main.BringToFront();
        var hide = new MenuItem { Header = Loc.T("DropTarget_Hide") };
        hide.Click += (_, _) => _main.SetDropTarget(false);
        menu.Items.Add(open);
        menu.Items.Add(hide);
        ContextMenu = menu;

        MouseLeftButtonDown += (_, e) =>
        {
            if (e.ClickCount == 2) _main.BringToFront();
            else DragMove();
        };
        DragEnter += OnDragOver;
        DragOver += OnDragOver;
        DragLeave += (_, _) => _box.BorderThickness = new Thickness(2);
        Drop += OnDrop;
    }

    private void OnDragOver(object sender, DragEventArgs e)
    {
        bool links = MainWindow.UrlsFrom(e.Data).Count > 0;
        e.Effects = links ? DragDropEffects.Copy | DragDropEffects.Link : DragDropEffects.None;
        _box.BorderThickness = new Thickness(links ? 4 : 2);
        e.Handled = true;
    }

    private void OnDrop(object sender, DragEventArgs e)
    {
        _box.BorderThickness = new Thickness(2);
        var urls = MainWindow.UrlsFrom(e.Data);
        e.Handled = true;
        if (urls.Count > 0) _main.AddFromDropTarget(urls);
    }
}
