using System.Windows;
using Microsoft.Win32;

namespace Velocity.App;

/// <summary>
/// Windows' "Make text bigger" (Settings → Accessibility → Text size): WPF
/// does not apply it by itself, so every window's base font size is scaled
/// by it, also when it changes while Velocity runs.
/// </summary>
public static class TextScale
{
    /// <summary>1.0 – 2.25.</summary>
    public static double Factor { get; private set; } = Read();

    /// <summary>Base font size for windows and the download list.</summary>
    public static double FontSize => Theme.BaseFontSize * Factor;

    private static double Read()
    {
        if (Environment.GetEnvironmentVariable("VDM_TEXT_SCALE") is { Length: > 0 } t && int.TryParse(t, out int forced))
            return Math.Clamp(forced, 100, 225) / 100.0;
        try
        {
            using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Accessibility");
            return key?.GetValue("TextScaleFactor") is int v ? Math.Clamp(v, 100, 225) / 100.0 : 1.0;
        }
        catch (Exception ex) when (ex is System.Security.SecurityException or UnauthorizedAccessException) { return 1.0; }
    }

    public static event Action? Changed;

    public static void Init()
    {
        SystemEvents.UserPreferenceChanged += (_, e) =>
        {
            if (e.Category is not (UserPreferenceCategory.Accessibility or UserPreferenceCategory.General or UserPreferenceCategory.Window)) return;
            double f = Read();
            if (Math.Abs(f - Factor) < 0.001) return;
            Factor = f;
            Application.Current?.Dispatcher.BeginInvoke(() =>
            {
                foreach (Window w in Application.Current.Windows) Apply(w);
                Changed?.Invoke();
            });
        };
    }

    public static void Apply(Window w)
    {
        if (Factor > 1.0 || Theme.IsClassic || UiState.Current.FontSize > 0) w.FontSize = FontSize;
        else w.ClearValue(Window.FontSizeProperty);
    }
}
