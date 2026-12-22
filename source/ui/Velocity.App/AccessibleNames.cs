using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Media;
using System.Windows.Threading;

namespace Velocity.App;

/// <summary>
/// Names for screen readers that WPF does not derive itself: check boxes whose
/// text is a wrapping AccessText, and the text field inside an editable list.
/// </summary>
internal static class AccessibleNames
{
    public static void Register()
    {
        EventManager.RegisterClassHandler(typeof(Window), FrameworkElement.LoadedEvent, new RoutedEventHandler((s, _) => Later((Window)s)));
        // The contents of a tab exist only once the tab has been shown.
        EventManager.RegisterClassHandler(typeof(TabControl), Selector.SelectionChangedEvent, new SelectionChangedEventHandler((s, e) =>
        {
            if (ReferenceEquals(e.OriginalSource, s)) Later((TabControl)s);
        }));
    }

    private static void Later(FrameworkElement root) => root.Dispatcher.BeginInvoke(DispatcherPriority.Loaded, () => Apply(root));

    private static void Apply(DependencyObject node)
    {
        if (node is ToggleButton { Content: AccessText text } box && AutomationProperties.GetName(box).Length == 0)
            AutomationProperties.SetName(box, text.Text.Replace("_", ""));
        else if (node is TextBox { TemplatedParent: ComboBox list } field && AutomationProperties.GetName(field).Length == 0)
            AutomationProperties.SetName(field, AutomationProperties.GetName(list));
        for (int i = 0; i < VisualTreeHelper.GetChildrenCount(node); i++) Apply(VisualTreeHelper.GetChild(node, i));
    }
}
