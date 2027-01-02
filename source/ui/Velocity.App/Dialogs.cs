using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using Microsoft.Win32;
using Velocity.Core.Ipc;

namespace Velocity.App;

/// <summary>Building blocks for the small dialogs made in code.</summary>
internal static class Ui
{
    public static void Dialog(Window w, string title, double width)
    {
        w.Title = title;
        w.Width = width;
        w.SizeToContent = SizeToContent.Height;
        w.ResizeMode = ResizeMode.NoResize;
        w.WindowStartupLocation = WindowStartupLocation.CenterOwner;
        w.ShowInTaskbar = false;
    }

    /// <summary>
    /// A window of its own, whatever the main window does: taskbar button, above other
    /// programs, and the keyboard stays where the user is typing.
    /// </summary>
    public static void StandAlone(Window w)
    {
        w.WindowStartupLocation = WindowStartupLocation.CenterScreen;
        w.ShowInTaskbar = true;
        w.Topmost = true;
        w.ShowActivated = false;
        // A control with the focus would bring the window to the front after all.
        System.Windows.Data.BindingOperations.ClearBinding(w, FocusManager.FocusedElementProperty);
        w.Icon = SmallIcons.App;
    }

    public static Button Button(string text, Action? click = null, bool isDefault = false, bool isCancel = false, double min = 82)
    {
        var b = new Button { Content = text, MinWidth = min, Margin = new Thickness(6, 0, 0, 0), IsDefault = isDefault, IsCancel = isCancel };
        if (click is not null) b.Click += (_, _) => click();
        return b;
    }

    public static StackPanel Buttons(params Button[] buttons)
    {
        var p = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 12, 0, 0) };
        foreach (var b in buttons) p.Children.Add(b);
        return p;
    }

    public static TextBlock Text(string text, double bottom = 4) => new() { Text = text, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, bottom) };

    public static T Named<T>(this T c, string key) where T : DependencyObject
    {
        AutomationProperties.SetName(c, Loc.T(key).Replace("_", ""));
        return c;
    }

    /// <summary>Two columns: labels and fields; a row without label spans both.</summary>
    public static Grid Form(double labelWidth, params (string? Label, FrameworkElement Field)[] rows)
    {
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = labelWidth > 0 ? new GridLength(labelWidth) : GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        for (int i = 0; i < rows.Length; i++)
        {
            g.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            var (label, field) = rows[i];
            field.Margin = new Thickness(0, 3, 0, 3);
            Grid.SetRow(field, i);
            if (label is null) Grid.SetColumnSpan(field, 2);
            else
            {
                Grid.SetColumn(field, 1);
                var l = new Label { Content = Loc.T(label), Target = field, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 0, 8, 0) };
                Grid.SetRow(l, i);
                g.Children.Add(l);
                if (AutomationProperties.GetName(field).Length == 0) field.Named(label);
            }
            g.Children.Add(field);
        }
        return g;
    }

    /// <summary>Field with a button at its right end.</summary>
    public static DockPanel With(FrameworkElement field, Button b)
    {
        var d = new DockPanel();
        DockPanel.SetDock(b, Dock.Right);
        d.Children.Add(b);
        d.Children.Add(field);
        return d;
    }

    public static string? PickFolder(Window owner, string current)
    {
        var dlg = new OpenFolderDialog { Title = Loc.T("AddUrl_PickFolder") };
        if (Directory.Exists(current)) dlg.InitialDirectory = current;
        else if (Directory.Exists(App.Settings.DefaultDir)) dlg.InitialDirectory = App.Settings.DefaultDir;
        return dlg.ShowDialog(owner) == true ? dlg.FolderName : null;
    }
}

/// <summary>"Enter new address to download": the first step of Add URL.</summary>
public sealed class AddressWindow : Window
{
    private readonly ComboBox _url = new() { IsEditable = true };
    private readonly CheckBox _auth = new() { Content = Loc.T("Addr_UseAuthorization") };
    private readonly TextBox _login = new() { Width = 130 };
    private readonly PasswordBox _password = new() { Width = 130 };
    private readonly TextBlock _error = new() { Foreground = Brushes.Firebrick, TextWrapping = TextWrapping.Wrap };

    public AddRequest? Request { get; private set; }
    /// <summary>Set when the text held several addresses (or a batch pattern).</summary>
    public List<string>? Several { get; private set; }

    public AddressWindow()
    {
        Ui.Dialog(this, Loc.T("Addr_Title"), 560);
        AutomationProperties.SetAutomationId(this, "AddressWindow");
        _url.Named("AddUrl_DownloadAddress");
        AutomationProperties.SetAutomationId(_url, "AddressBox");
        try
        {
            // Offer a link the user just copied (read only when they open this dialog).
            if (Clipboard.ContainsText()) foreach (var u in AddUrlWindow.ParseUrls(Clipboard.GetText()).Take(10)) _url.Items.Add(u);
        }
        catch (Exception ex) when (ex is System.Runtime.InteropServices.COMException or ArgumentException) { }
        if (_url.Items.Count == 1) _url.SelectedIndex = 0;

        var login = new StackPanel { Orientation = Orientation.Horizontal, IsEnabled = false, Margin = new Thickness(18, 6, 0, 0) };
        login.Children.Add(new Label { Content = Loc.T("AddUrl_UserName"), Target = _login, Margin = new Thickness(0, 0, 6, 0), VerticalAlignment = VerticalAlignment.Center });
        login.Children.Add(_login.Named("Common_UserName"));
        login.Children.Add(new Label { Content = Loc.T("AddUrl_Password"), Target = _password, Margin = new Thickness(12, 0, 6, 0), VerticalAlignment = VerticalAlignment.Center });
        login.Children.Add(_password.Named("Common_Password"));
        _auth.Click += (_, _) => login.IsEnabled = _auth.IsChecked == true;

        var ok = Ui.Button(Loc.T("Common_OK"), Accept, isDefault: true);
        AutomationProperties.SetAutomationId(ok, "OkButton");
        var cancel = Ui.Button(Loc.T("Common_Cancel"), isCancel: true);
        var left = new StackPanel();
        left.Children.Add(Ui.Form(0, ("Common_Address", _url)));
        left.Children.Add(_auth);
        left.Children.Add(login);
        left.Children.Add(_error);
        var right = new StackPanel { Margin = new Thickness(6, 0, 0, 0) };
        cancel.Margin = new Thickness(6, 6, 0, 0);
        right.Children.Add(ok);
        right.Children.Add(cancel);
        var d = new DockPanel { Margin = new Thickness(12, 10, 12, 12) };
        DockPanel.SetDock(right, Dock.Right);
        d.Children.Add(right);
        d.Children.Add(left);
        Content = d;
        Loaded += (_, _) => _url.Focus();
    }

    private void Accept()
    {
        List<string> urls;
        try { urls = AddUrlWindow.ParseUrls(_url.Text); }
        catch (ArgumentException) { _error.Text = Loc.F("AddUrl_TooMany", Velocity.Core.BatchPattern.MaxAddresses); return; }
        if (urls.Count == 0) { _error.Text = Loc.T("AddUrl_NeedAddress"); return; }
        bool auth = _auth.IsChecked == true && _login.Text.Trim().Length > 0;
        if (urls.Count > 1) Several = urls;
        else Request = new AddRequest { Url = urls[0], Username = auth ? _login.Text.Trim() : null, Password = auth ? _password.Password : null };
        DialogResult = true;
    }
}

/// <summary>New or changed category: name, file types, sites and folder.</summary>
public sealed class CategoryWindow : Window
{
    private readonly TextBox _name = new(), _types = new() { TextWrapping = TextWrapping.Wrap, MinHeight = 48 }, _sites = new(), _folder = new();
    private readonly TextBlock _error = new() { Foreground = Brushes.Firebrick, TextWrapping = TextWrapping.Wrap };
    public Category Result { get; private set; } = new();

    public CategoryWindow(Category? edit)
    {
        Ui.Dialog(this, Loc.T(edit is null ? "Options_NewCategory" : "Cat_Properties"), 440);
        _name.Text = edit?.Name ?? "";
        _types.Text = string.Join(" ", edit?.Extensions ?? []);
        _sites.Text = string.Join(" ", edit?.Sites ?? []);
        _folder.Text = edit?.Folder ?? "";
        if (edit is null) _name.TextChanged += (_, _) => _folder.Text = Path.Combine(App.Settings.DefaultDir, string.Concat(_name.Text.Trim().Split(Path.GetInvalidFileNameChars())));
        var browse = Ui.Button(Loc.T("Common_Browse2"), () => { if (Ui.PickFolder(this, _folder.Text) is { } f) _folder.Text = f; });
        var p = new StackPanel { Margin = new Thickness(12) };
        p.Children.Add(Ui.Form(0, ("Common_Name", _name)));
        p.Children.Add(Ui.Text(Loc.T("Cat_Types"), 2));
        p.Children.Add(_types.Named("Cat_Types"));
        p.Children.Add(Ui.Text(Loc.T("Cat_Sites"), 2));
        p.Children.Add(_sites.Named("Cat_Sites"));
        p.Children.Add(Ui.Text(Loc.T("Cat_Folder"), 2));
        p.Children.Add(Ui.With(_folder.Named("Cat_Folder"), browse));
        p.Children.Add(_error);
        p.Children.Add(Ui.Buttons(Ui.Button(Loc.T("Common_OK"), () => Accept(edit), isDefault: true), Ui.Button(Loc.T("Common_Cancel"), isCancel: true)));
        Content = p;
        Loaded += (_, _) => _name.Focus();
    }

    internal static List<string> Words(string t) =>
        t.Split([' ', ',', ';', '\r', '\n', '\t'], StringSplitOptions.RemoveEmptyEntries).Select(x => x.ToLowerInvariant()).Distinct().ToList();

    private void Accept(Category? edit)
    {
        string name = _name.Text.Trim(), folder = _folder.Text.Trim();
        if (name.Length == 0 || !Path.IsPathFullyQualified(folder)) { _error.Text = Loc.F("Options_ErrCategory", name); return; }
        if (name != edit?.Name && App.Settings.Categories.Any(c => c.Name.Equals(name, StringComparison.CurrentCultureIgnoreCase))) { _error.Text = Loc.T("Cat_Exists"); return; }
        Result = new Category { Name = name, Folder = folder, Extensions = Words(_types.Text).Select(x => x.TrimStart('.')).ToList(), Sites = Words(_sites.Text) };
        DialogResult = true;
    }
}

/// <summary>"Download complete": the file, where it is, and what to do with it.</summary>
public sealed class CompleteWindow : Window
{
    public CompleteWindow(DownloadInfo d)
    {
        Ui.Dialog(this, Loc.T("Done_Title"), 440);
        AutomationProperties.SetAutomationId(this, "CompleteWindow");
        Ui.StandAlone(this);
        string path = d.FinalPath ?? "";
        TextBox Box(string text, string name) => new TextBox { Text = text, IsReadOnly = true, Margin = new Thickness(0, 0, 0, 8) }.Named(name);

        var head = new DockPanel { Margin = new Thickness(0, 0, 0, 8) };
        head.Children.Add(new Image { Source = FileIcons.For(path, large: true), Width = 32, Height = 32, Margin = new Thickness(4, 0, 12, 0) });
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        words.Children.Add(Ui.Text(Loc.T("Done_Title"), 3));
        words.Children.Add(Ui.Text(Loc.F("Done_Downloaded", Fmt.BytesExact(d.Downloaded)), 0));
        if (d.Note is { Length: > 0 } note) words.Children.Add(Ui.Text(note, 0));
        head.Children.Add(words);

        var never = new CheckBox { Content = Loc.T("Done_DontShow"), VerticalAlignment = VerticalAlignment.Center };
        never.Click += async (_, _) =>
        {
            var s = App.Settings.Clone();
            s.ShowCompleteDialog = never.IsChecked != true;
            try { App.Settings = await App.Client.SetSettingsAsync(s); } catch (CoreException) { never.IsChecked = !never.IsChecked; }
        };
        // The file can be dragged from here to a folder or a program.
        var drag = new Image { Source = SmallIcons.Get("Documents"), Width = 16, Height = 16, Cursor = Cursors.Hand, ToolTip = Loc.T("Done_Drag") }.Named("Done_Drag");
        drag.MouseLeftButtonDown += (_, _) =>
        {
            if (File.Exists(path)) DragDrop.DoDragDrop(drag, new DataObject(DataFormats.FileDrop, new[] { path }), DragDropEffects.Copy);
        };
        var foot = new DockPanel { Margin = new Thickness(0, 12, 0, 0) };
        DockPanel.SetDock(drag, Dock.Right);
        foot.Children.Add(drag);
        foot.Children.Add(never);

        var buttons = Ui.Buttons(
            Ui.Button(Loc.T("Progress_Open"), () => { Shell.Open(this, path); Close(); }, isDefault: true),
            Ui.Button(Loc.T("Done_OpenWith"), () => { Shell.OpenWith(this, path); Close(); }),
            Ui.Button(Loc.T("Progress_OpenFolder"), () => { Shell.OpenFolder(this, path, d.DestDir); Close(); }),
            Ui.Button(Loc.T("Common_Close"), Close, isCancel: true));
        buttons.HorizontalAlignment = HorizontalAlignment.Center;
        buttons.Margin = new Thickness(0, 4, 0, 0);
        var p = new StackPanel { Margin = new Thickness(12) };
        p.Children.Add(head);
        p.Children.Add(Ui.Text(Loc.T("Common_Address"), 2));
        p.Children.Add(Box(d.Url, "Common_Address"));
        p.Children.Add(Ui.Text(Loc.T("Done_SavedAs"), 2));
        p.Children.Add(Box(path, "Done_SavedAs"));
        p.Children.Add(buttons);
        p.Children.Add(foot);
        Content = p;
    }
}

/// <summary>"File Properties" of one download.</summary>
public sealed class PropertiesWindow : Window
{
    private readonly TextBox _saveTo = new(), _description = new();
    private readonly DownloadItem _d;

    public PropertiesWindow(DownloadItem d)
    {
        _d = d;
        var i = d.Info;
        Ui.Dialog(this, Loc.T("Prop_Title"), 460);
        AutomationProperties.SetAutomationId(this, "PropertiesWindow");
        TextBox Ro(string text) => new() { Text = text, IsReadOnly = true };
        _saveTo.Text = i.FinalPath ?? Path.Combine(i.DestDir, i.FileName ?? "");
        _saveTo.IsReadOnly = i.FinalPath is null;
        _description.Text = i.Description;
        AutomationProperties.SetAutomationId(_description, "PropertiesDescription");
        var browse = Ui.Button(Loc.T("Common_Browse2"), Browse);
        browse.IsEnabled = i.FinalPath is not null;

        var head = new DockPanel { Margin = new Thickness(0, 0, 0, 6) };
        head.Children.Add(new Image { Source = FileIcons.For(d.Name, large: true), Width = 32, Height = 32, Margin = new Thickness(4, 0, 12, 0) });
        head.Children.Add(new TextBlock { Text = d.Name, TextTrimming = TextTrimming.CharacterEllipsis, VerticalAlignment = VerticalAlignment.Center, ToolTip = d.Name });

        string status = d.IsComplete ? d.StatusText : d.Info.Total is > 0 ? Loc.F("Prop_PercentComplete", d.Progress.ToString("0.00")) : d.StatusText;
        var page = new TextBlock { VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis };
        if (Uri.TryCreate(i.Referer, UriKind.Absolute, out var from) && from.Scheme is "http" or "https")
        {
            var link = new System.Windows.Documents.Hyperlink(new System.Windows.Documents.Run(i.Referer)) { NavigateUri = from };
            link.RequestNavigate += (_, e) => System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(e.Uri.AbsoluteUri) { UseShellExecute = true })?.Dispose();
            page.Inlines.Add(link);
        }
        var details = new TextBox { IsReadOnly = true, TextWrapping = TextWrapping.Wrap, MaxHeight = 130, MinHeight = 60 }.Named("Progress_DownloadDetails");
        var expander = new Expander { Header = Loc.T("Progress_Details"), Content = details };
        expander.Expanded += async (_, _) => { try { details.Text = Details(await App.Client.DetailAsync(i.Id)); } catch (CoreException ex) { details.Text = ex.Message; } };

        var p = new StackPanel { Margin = new Thickness(12) };
        p.Children.Add(head);
        p.Children.Add(Ui.Form(105,
            ("Common_Type", Ro(d.Type)),
            ("Common_Status", Ro(status)),
            ("Common_Size", Ro(i.Total is { } t ? Fmt.BytesExact(t) : Loc.T("Common_Unknown"))),
            ("Common_SaveToDialog", Ui.With(_saveTo.Named("Common_SaveToDialog"), browse)),
            ("Common_Address", Ro(i.Url)),
            ("Main_ColDescription", _description),
            ("Main_ColPage", page),
            ("AddUrl_Referrer2", Ro(i.Referer ?? "")),
            ("Main_ColLastTry", Ro(d.LastTryText)),
            ("Main_Date", Ro(d.DateText)),
            (null, expander)));
        var open = Ui.Button(Loc.T("Progress_Open"), () => { if (i.FinalPath is { } f) Shell.Open(this, f); });
        open.IsEnabled = d.IsComplete;
        p.Children.Add(Ui.Buttons(open, Ui.Button(Loc.T("Common_OK"), Accept, isDefault: true), Ui.Button(Loc.T("Common_Cancel"), isCancel: true)));
        Content = p;
    }

    private static string Details(DownloadDetail d) => string.Join(Environment.NewLine, new[]
    {
        d.FinalUrl is { } f && f != d.Info.Url ? Loc.F("Progress_FinalAddress", f) : null,
        d.ContentType is { } ct ? Loc.F("Progress_ContentType", ct) : null,
        d.Etag is { } et ? Loc.F("Progress_ETag", et) : null,
        d.LastModified is { } lm ? Loc.F("Progress_LastModified", lm) : null,
        d.Checksum is { } cs ? Loc.F("Progress_Checksum", cs) : null,
        Loc.F("Progress_Parts", d.Segments.Count),
    }.Where(s => s is not null));

    private void Browse()
    {
        if (Ui.PickFolder(this, Path.GetDirectoryName(_saveTo.Text) ?? "") is { } f) _saveTo.Text = Path.Combine(f, Path.GetFileName(_saveTo.Text));
    }

    private async void Accept()
    {
        try
        {
            if (_description.Text.Trim() != _d.Info.Description) await App.Client.SetDescriptionAsync(_d.Id, _description.Text.Trim());
            string to = _saveTo.Text.Trim().Trim('"');
            if (_d.Info.FinalPath is { } old && to != old)
            {
                if (!Path.IsPathFullyQualified(to)) throw new CoreException(Loc.T("Main_MovePrompt"));
                await App.Client.MoveDownloadAsync(_d.Id, Path.GetDirectoryName(to), Path.GetFileName(to));
            }
            DialogResult = true;
        }
        catch (CoreException ex) { MessageBox.Show(this, ex.Message, Title, MessageBoxButton.OK, MessageBoxImage.Error); }
    }
}
