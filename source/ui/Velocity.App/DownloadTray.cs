using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;

namespace Velocity.App;

/// <summary>
/// The notification-area icon for all download windows that were minimized to the
/// tray: one icon, there while at least one is hidden. A click lists them.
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
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern uint ExtractIconExW(string file, int index, IntPtr large, out IntPtr small, uint count);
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
        if (Environment.ProcessPath is { } exe) ExtractIconExW(exe, 0, IntPtr.Zero, out _icon, 1);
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

    /// <summary>"Restore all download windows", then every hidden download with how far it is.</summary>
    private void ShowMenu()
    {
        var menu = new ContextMenu { Placement = PlacementMode.MousePoint };
        void Item(string text, Action click)
        {
            var item = new MenuItem { Header = text };
            // By itself it only closes while it has the keyboard.
            item.Click += (_, _) => { menu.IsOpen = false; click(); };
            menu.Items.Add(item);
        }
        Item(Loc.T("Prog_RestoreAll"), () => { foreach (var w in _hidden.ToList()) w.LeaveTray(); });
        menu.Items.Add(new Separator());
        // "_" in a file name is not a keyboard shortcut.
        foreach (var w in _hidden) Item(w.TrayText.Replace("_", "__"), w.LeaveTray);
        // Without the foreground the menu would not close on a click elsewhere.
        SetForegroundWindow(_window.Handle);
        menu.IsOpen = true;
    }
}
