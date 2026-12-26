using System.Windows;
using System.Windows.Media;
using Microsoft.Win32;

namespace Velocity.App;

/// <summary>
/// The two looks of Velocity: the classic light one (grey dialogs, small
/// Tahoma text, <c>Themes/Classic.xaml</c>) and WPF's dark Fluent theme with
/// the same layouts. In high contrast the classic look uses plain Windows
/// controls and system colours only.
/// </summary>
public static class Theme
{
    private static string _setting = "system";
    private static ResourceDictionary? _look;

    /// <summary>The classic (light) look is active.</summary>
    public static bool IsClassic { get; private set; }

    /// <summary>Base size of text before Windows' text scaling.</summary>
    public static double BaseFontSize => UiState.Current.FontSize is >= 6 and <= 24 and var pt ? pt * 96 / 72
        : IsClassic ? 11 : SystemFonts.MessageFontSize;

    /// <summary>Another font was chosen: apply it to all open windows.</summary>
    public static void FontChanged()
    {
        foreach (Window w in Application.Current.Windows) if (w.IsLoaded) Style(w);
        Changed?.Invoke();
    }

    public static void Init()
    {
        EventManager.RegisterClassHandler(typeof(Window), FrameworkElement.LoadedEvent,
            new RoutedEventHandler((s, _) => Style((Window)s)));
        // "System" follows Windows while Velocity runs; so does high contrast.
        SystemEvents.UserPreferenceChanged += (_, e) =>
        {
            if (e.Category is UserPreferenceCategory.General or UserPreferenceCategory.Color or UserPreferenceCategory.Accessibility)
                Application.Current?.Dispatcher.BeginInvoke(() => Apply(_setting));
        };
    }

    private static bool WindowsIsDark()
    {
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
            return key?.GetValue("AppsUseLightTheme") is 0;
        }
        catch (Exception ex) when (ex is System.Security.SecurityException or UnauthorizedAccessException) { return false; }
    }

    private static bool _applied, _contrast;

    public static void Apply(string setting)
    {
        _setting = setting;
        bool contrast = SystemParameters.HighContrast;
        bool classic = contrast || setting == "light" || (setting != "dark" && !WindowsIsDark());
        if (_applied && classic == IsClassic && contrast == _contrast) return;
        (_applied, IsClassic, _contrast) = (true, classic, contrast);
        var app = Application.Current;
        var merged = app.Resources.MergedDictionaries;
        if (_look is not null) { merged.Remove(_look); _look = null; }
        app.ThemeMode = classic ? ThemeMode.None : ThemeMode.Dark;
        // Brushes the layouts name directly, in every look.
        SetBrushes(app.Resources, classic, contrast);
        if (!contrast)
        {
            _look = new ResourceDictionary { Source = new Uri($"pack://application:,,,/Themes/{(classic ? "Classic" : "Dark")}.xaml") };
            merged.Add(_look);
        }
        foreach (Window w in app.Windows) if (w.IsLoaded) Style(w);
        Changed?.Invoke();
    }

    public static event Action? Changed;

    private static void SetBrushes(ResourceDictionary r, bool classic, bool contrast)
    {
        string[] names = ["Surface", "Page", "Edge", "GridLine", "Sunken", "Link", "Rows", "RowsText", "Accent", "Caption", "CaptionText", "CaptionHover"];
        foreach (var n in names) r.Remove("Vdm." + n);
        // The layouts also use Windows' own colours, which stay light in the dark theme.
        (object Key, byte Level)[] system = [(SystemColors.WindowBrushKey, 0x1E), (SystemColors.ControlBrushKey, 0x3A),
            (SystemColors.WindowTextBrushKey, 0xFF), (SystemColors.ControlTextBrushKey, 0xFF), (SystemColors.GrayTextBrushKey, 0x9A)];
        foreach (var (key, _) in system) r.Remove(key);
        // The title bar of the download window, like Windows' own.
        r["Vdm.Caption"] = contrast ? SystemColors.ActiveCaptionBrush : Dark((byte)(classic ? 0xF3 : 0x20));
        r["Vdm.CaptionText"] = contrast ? SystemColors.ActiveCaptionTextBrush : Dark((byte)(classic ? 0x1A : 0xFF));
        r["Vdm.CaptionHover"] = contrast ? SystemColors.InactiveCaptionBrush : Dark((byte)(classic ? 0xE0 : 0x3A));
        if (classic && !contrast) return; // the rest is in Classic.xaml
        if (!contrast) foreach (var (key, level) in system) r[key] = Dark(level);
        static Brush Dark(byte v) => new SolidColorBrush(Color.FromRgb(v, v, v));
        r["Vdm.Surface"] = contrast ? SystemColors.WindowBrush : Dark(0x26);
        r["Vdm.Page"] = contrast ? SystemColors.WindowBrush : Dark(0x2C);
        r["Vdm.Edge"] = r["Vdm.Sunken"] = contrast ? SystemColors.WindowTextBrush : Dark(0x50);
        r["Vdm.GridLine"] = contrast ? SystemColors.WindowTextBrush : Dark(0x38);
        r["Vdm.Link"] = contrast ? SystemColors.HotTrackBrush : new SolidColorBrush(Color.FromRgb(0x6C, 0xB6, 0xFF));
        r["Vdm.Rows"] = contrast ? SystemColors.WindowBrush : Dark(0x30);
        r["Vdm.RowsText"] = contrast ? SystemColors.WindowTextBrush : Brushes.White;
        r["Vdm.Accent"] = contrast ? SystemColors.HighlightBrush : new SolidColorBrush(Color.FromRgb(0x4C, 0xC2, 0xFF));
    }

    private static void Style(Window w)
    {
        if (w is DropTargetWindow) return; // draws itself
        w.SetResourceReference(System.Windows.Controls.Control.BackgroundProperty, "Vdm.Surface");
        if (IsClassic)
        {
            w.FontFamily = new FontFamily("Tahoma, Segoe UI");
            TextOptions.SetTextFormattingMode(w, TextFormattingMode.Display);
        }
        else
        {
            w.ClearValue(System.Windows.Controls.Control.FontFamilyProperty);
            w.ClearValue(TextOptions.TextFormattingModeProperty);
        }
        if (UiState.Current.FontName is { Length: > 0 } font) w.FontFamily = new FontFamily(font + ", Tahoma, Segoe UI");
        w.UseLayoutRounding = true;
        TextScale.Apply(w);
    }
}
