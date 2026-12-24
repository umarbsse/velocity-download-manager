using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.Wpf;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>
/// Shows a site in a browser view of its own, so the user can sign in on the
/// site's page. "Use this sign-in" hands the site's cookies to the grabber.
/// The view has an empty profile that is deleted afterwards: it knows nothing
/// of the user's browser, and nothing of the sign-in stays on the disk.
/// </summary>
public sealed class SignInWindow : Window
{
    private const string Prefix = "velocity-signin-";
    private readonly string _profile = Path.Combine(Path.GetTempPath(), Prefix + Guid.NewGuid().ToString("N"));
    private readonly WebView2 _web = new();
    private readonly TextBox _address = new() { IsReadOnly = true };
    private readonly Button _use;

    /// <summary>The cookies after "Use this sign-in".</summary>
    public List<SiteCookie> Cookies { get; private set; } = [];

    /// <summary>The Edge WebView2 Runtime (part of Windows 11) is there.</summary>
    public static bool Available
    {
        get
        {
            try { return CoreWebView2Environment.GetAvailableBrowserVersionString() is { Length: > 0 }; }
            catch (WebView2RuntimeNotFoundException) { return false; }
        }
    }

    public SignInWindow(Uri start)
    {
        Title = Loc.T("SignIn_Title");
        AutomationProperties.SetAutomationId(this, "SignInWindow");
        (Width, Height, MinWidth, MinHeight) = (900, 700, 500, 400);
        WindowStartupLocation = WindowStartupLocation.CenterOwner;
        ShowInTaskbar = false;
        _use = Ui.Button(Loc.T("SignIn_Use"), Use);
        _use.IsEnabled = false;
        var top = new StackPanel();
        top.Children.Add(Ui.Text(Loc.T("SignIn_Text"), 6));
        top.Children.Add(_address.Named("Common_Address"));
        top.Margin = new Thickness(0, 0, 0, 6);
        var buttons = Ui.Buttons(_use, Ui.Button(Loc.T("Common_Cancel"), isCancel: true));
        var d = new DockPanel { Margin = new Thickness(12) };
        DockPanel.SetDock(top, Dock.Top);
        DockPanel.SetDock(buttons, Dock.Bottom);
        d.Children.Add(top);
        d.Children.Add(buttons);
        d.Children.Add(_web);
        Content = d;
        Loaded += async (_, _) => await Open(start);
        Closed += (_, _) => { _web.Dispose(); _ = DeleteProfiles(); };
    }

    private async Task Open(Uri start)
    {
        try
        {
            var env = await CoreWebView2Environment.CreateAsync(null, _profile);
            await _web.EnsureCoreWebView2Async(env);
        }
        catch (Exception ex) when (ex is WebView2RuntimeNotFoundException or System.Runtime.InteropServices.COMException or IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            if (IsLoaded) MessageBox.Show(this, ex.Message, Title, MessageBoxButton.OK, MessageBoxImage.Error);
            return;
        }
        var core = _web.CoreWebView2;
        core.Settings.IsPasswordAutosaveEnabled = core.Settings.IsGeneralAutofillEnabled = false;
        core.Settings.AreDevToolsEnabled = core.Settings.AreHostObjectsAllowed = core.Settings.IsWebMessageEnabled = false;
        core.SourceChanged += (_, _) => _address.Text = core.Source;
        core.NavigationStarting += (_, e) => e.Cancel = !(Uri.TryCreate(e.Uri, UriKind.Absolute, out var u) && u.Scheme is "http" or "https" or "about");
        core.NewWindowRequested += (_, e) => { e.Handled = true; core.Navigate(e.Uri); };
        core.DownloadStarting += (_, e) => e.Cancel = true;
        core.PermissionRequested += (_, e) => e.State = CoreWebView2PermissionState.Deny;
        core.NavigationCompleted += (_, _) => _use.IsEnabled = true;
        core.Navigate(start.AbsoluteUri);
    }

    private async void Use()
    {
        var all = await _web.CoreWebView2.CookieManager.GetCookiesAsync(null);
        Cookies = all.Select(c => new SiteCookie
        {
            Name = c.Name, Value = c.Value, Domain = c.Domain, Path = c.Path, Secure = c.IsSecure,
            Expires = c.IsSession ? null : new DateTimeOffset(c.Expires.ToUniversalTime()).ToUnixTimeSeconds(),
        }).ToList();
        DialogResult = true;
    }

    /// <summary>The view's processes end a moment after it is closed. Also removes what a crash left behind.</summary>
    private static async Task DeleteProfiles()
    {
        for (int i = 0; i < 20; i++)
        {
            await Task.Delay(500);
            bool left = false;
            foreach (var dir in Directory.GetDirectories(Path.GetTempPath(), Prefix + "*"))
                try { Directory.Delete(dir, true); }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { left = true; }
            if (!left) return;
        }
    }
}
