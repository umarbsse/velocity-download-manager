using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Interop;

namespace Velocity.App;

/// <summary>Notification-area icon of one download window that was minimized to the tray.</summary>
internal sealed class DownloadTray : IDisposable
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

    private const uint Add = 0, Modify = 1, Delete = 2;
    private const uint HasMessage = 1, HasIcon = 2, HasTip = 4;
    private const int Callback = 0x8000 + 1, LeftUp = 0x202, RightUp = 0x205;
    private static readonly int TaskbarCreated = RegisterWindowMessageW("TaskbarCreated");

    private readonly HwndSource _window;
    private readonly Action _open;
    private readonly Func<ContextMenu> _menu;
    private readonly IntPtr _icon;
    private string _tip;
    private bool _disposed;

    /// <summary>False when Windows did not take the icon: the window must stay reachable another way.</summary>
    public bool Shown { get; private set; }

    public DownloadTray(string tip, Action open, Func<ContextMenu> menu)
    {
        (_tip, _open, _menu) = (tip, open, menu);
        // A hidden top-level window: only those hear that the taskbar was restarted.
        _window = new HwndSource(new HwndSourceParameters("VelocityDownloadTray") { WindowStyle = unchecked((int)0x80000000), Width = 0, Height = 0 });
        _window.AddHook(Hook);
        if (Environment.ProcessPath is { } exe) ExtractIconExW(exe, 0, IntPtr.Zero, out _icon, 1);
        Shown = Send(Add);
    }

    public void SetTip(string tip)
    {
        if (tip == _tip) return;
        _tip = tip;
        Send(Modify);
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
        if (message == TaskbarCreated) Send(Add);
        else if (message == Callback)
        {
            handled = true;
            switch ((int)l & 0xFFFF)
            {
                case LeftUp: _open(); break;
                case RightUp:
                    // Without the foreground the menu would not close on a click elsewhere.
                    SetForegroundWindow(_window.Handle);
                    var m = _menu();
                    m.Placement = PlacementMode.MousePoint;
                    m.IsOpen = true;
                    break;
            }
        }
        return IntPtr.Zero;
    }

    public void Dispose()
    {
        if (_disposed) return;
        _disposed = true;
        Send(Delete);
        _window.Dispose();
        if (_icon != IntPtr.Zero) DestroyIcon(_icon);
    }
}
