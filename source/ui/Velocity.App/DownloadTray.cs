using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Velocity.App;

/// <summary>
/// The notification-area icon for all download windows that are hidden: one icon, a
/// green arrow, beside the globe of Velocity itself. A click lists the downloads.
/// </summary>
internal sealed class DownloadTray
{
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct NotifyData
    {
        public int Size;
        public IntPtr Window;
        public uint Id, Flags, Message;
        public IntPtr Icon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Tip;
        public uint State, StateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string Info;
        public uint Version;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string InfoTitle;
        public uint InfoFlags;
        public Guid Item;
        public IntPtr BalloonIcon;
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern bool Shell_NotifyIconW(uint message, ref NotifyData data);
    [StructLayout(LayoutKind.Sequential)]
    private struct MenuInfo { public int Size; public uint Mask, Style, MaxHeight; public IntPtr Back; public uint Help; public IntPtr Data; }

    [DllImport("user32.dll")]
    private static extern IntPtr CreatePopupMenu();
    [DllImport("user32.dll")]
    private static extern bool DestroyMenu(IntPtr menu);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern bool AppendMenuW(IntPtr menu, uint flags, IntPtr id, string? text);
    [DllImport("user32.dll")]
    private static extern bool SetMenuInfo(IntPtr menu, ref MenuInfo info);
    [DllImport("user32.dll")]
    private static extern int TrackPopupMenuEx(IntPtr menu, uint flags, int x, int y, IntPtr window, IntPtr area);
    [DllImport("user32.dll")]
    private static extern bool GetCursorPos(out Spot at);
    [StructLayout(LayoutKind.Sequential)]
    private struct Spot { public int X, Y; }
    [DllImport("user32.dll")]
    private static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")]
    private static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")]
    private static extern IntPtr CreateIconFromResourceEx(byte[] data, int size, bool icon, uint version, int width, int height, uint flags);
    [DllImport("user32.dll")]
    private static extern bool DestroyIcon(IntPtr icon);
    [DllImport("user32.dll")]
    private static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern int RegisterWindowMessageW(string name);

    private const uint AddIcon = 0, Modify = 1, Delete = 2;
    private const uint HasMessage = 1, HasIcon = 2, HasTip = 4;
    private const int Callback = 0x8000 + 1, LeftUp = 0x202, RightUp = 0x205;
    private static readonly int TaskbarCreated = RegisterWindowMessageW("TaskbarCreated");

    private static DownloadTray? _current;

    private readonly List<ProgressWindow> _hidden = [];
    private readonly HwndSource _window;
    private readonly IntPtr _icon;
    private string _tip = "";
    private bool _menuOpen;

    /// <summary>List a window in the tray. False when Windows did not take the icon: the window must stay reachable another way.</summary>
    public static bool Add(ProgressWindow w)
    {
        bool first = _current is null;
        var tray = _current ??= new DownloadTray();
        tray._hidden.Add(w);
        tray._tip = tray.Tip();
        if (tray.Send(first ? AddIcon : Modify) || !first) return true;
        Remove(w);
        return false;
    }

    /// <summary>The window is shown again or closed; the icon goes with the last one.</summary>
    public static void Remove(ProgressWindow w)
    {
        if (_current is not { } tray || !tray._hidden.Remove(w)) return;
        if (tray._hidden.Count > 0) { Refresh(); return; }
        _current = null;
        tray.Send(Delete);
        tray._window.Dispose();
        if (tray._icon != IntPtr.Zero) DestroyIcon(tray._icon);
    }

    /// <summary>The text shown over the icon, after a hidden download moved on.</summary>
    public static void Refresh()
    {
        if (_current is not { } tray || tray.Tip() is var tip && tip == tray._tip) return;
        tray._tip = tip;
        tray.Send(Modify);
    }

    private DownloadTray()
    {
        // A hidden top-level window: only those hear that the taskbar was restarted.
        _window = new HwndSource(new HwndSourceParameters("VelocityDownloadTray") { WindowStyle = unchecked((int)0x80000000), Width = 0, Height = 0 });
        _window.AddHook(Hook);
        _icon = DrawIcon(Math.Max(16, GetSystemMetrics(49))); // SM_CXSMICON
    }

    /// <summary>The arrow of the button that hides the window, large enough to tell it from Velocity's globe.</summary>
    private static IntPtr DrawIcon(int size)
    {
        var drawing = new DrawingVisual();
        using (var dc = drawing.RenderOpen())
        {
            dc.PushTransform(new ScaleTransform(size / 16.0, size / 16.0));
            // A light edge keeps it visible on a dark and on a light taskbar.
            var edge = new Pen(new SolidColorBrush(Color.FromRgb(0xE8, 0xFF, 0xE4)), 1) { LineJoin = PenLineJoin.Round };
            dc.DrawGeometry(new SolidColorBrush(Color.FromRgb(0x14, 0x70, 0x0F)), edge, Geometry.Parse("M0.5,5 H7.5 V1 L15.5,8 L7.5,15 V11 H0.5 Z"));
            dc.DrawGeometry(new SolidColorBrush(Color.FromRgb(0x2F, 0xC4, 0x2B)), null, Geometry.Parse("M1,5.5 H8 V2.1 L14.7,8 H1 Z"));
        }
        var picture = new RenderTargetBitmap(size, size, 96, 96, PixelFormats.Pbgra32);
        picture.Render(drawing);
        var png = new PngBitmapEncoder();
        png.Frames.Add(BitmapFrame.Create(picture));
        using var file = new MemoryStream();
        png.Save(file);
        return CreateIconFromResourceEx(file.ToArray(), (int)file.Length, true, 0x00030000, size, size, 0);
    }

    /// <summary>One download with its speed, or one line for each; Windows shows 127 characters.</summary>
    private string Tip()
    {
        if (_hidden.Count == 1) return _hidden[0].TrayTip;
        string tip = "";
        foreach (var w in _hidden)
        {
            string next = tip.Length == 0 ? w.TrayText : tip + "\n" + w.TrayText;
            if (next.Length > 127) break;
            tip = next;
        }
        return tip;
    }

    private bool Send(uint message)
    {
        var d = new NotifyData
        {
            Size = Marshal.SizeOf<NotifyData>(), Window = _window.Handle, Id = 1, Flags = HasMessage | HasIcon | HasTip,
            Message = Callback, Icon = _icon, Tip = _tip.Length > 127 ? _tip[..127] : _tip, Info = "", InfoTitle = "",
        };
        return Shell_NotifyIconW(message, ref d);
    }

    private IntPtr Hook(IntPtr window, int message, IntPtr w, IntPtr l, ref bool handled)
    {
        if (message == TaskbarCreated) Send(AddIcon);
        else if (message == Callback)
        {
            handled = true;
            if (((int)l & 0xFFFF) is LeftUp or RightUp) ShowMenu();
        }
        return IntPtr.Zero;
    }

    /// <summary>"Restore all download windows" (from two), then every hidden download with how far it is.</summary>
    private void ShowMenu()
    {
        if (_menuOpen) return;
        const uint separator = 0x800, returnId = 0x100, rightButton = 2, rightToLeft = 0x8000;
        var rows = _hidden.ToList(); // downloads finish while the menu is open
        var menu = CreatePopupMenu();
        // No empty column for check marks.
        var look = new MenuInfo { Size = Marshal.SizeOf<MenuInfo>(), Mask = 0x10, Style = 0x80000000 };
        SetMenuInfo(menu, ref look);
        if (rows.Count > 1)
        {
            AppendMenuW(menu, 0, 1, Loc.T("Prog_RestoreAll"));
            AppendMenuW(menu, separator, 0, null);
        }
        // "&" in a file name is not a keyboard shortcut.
        for (int i = 0; i < rows.Count; i++) AppendMenuW(menu, 0, 2 + i, rows[i].TrayText.Replace("&", "&&"));
        GetCursorPos(out var at);
        // Without the foreground the menu would not close on a click elsewhere.
        SetForegroundWindow(_window.Handle);
        _menuOpen = true;
        int choice = TrackPopupMenuEx(menu, returnId | rightButton | (Loc.Culture.TextInfo.IsRightToLeft ? rightToLeft : 0), at.X, at.Y, _window.Handle, IntPtr.Zero);
        _menuOpen = false;
        DestroyMenu(menu);
        if (!_window.IsDisposed) PostMessageW(_window.Handle, 0, IntPtr.Zero, IntPtr.Zero);
        if (choice == 1) foreach (var w in rows) w.LeaveTray();
        else if (choice >= 2) rows[choice - 2].LeaveTray();
    }
}
