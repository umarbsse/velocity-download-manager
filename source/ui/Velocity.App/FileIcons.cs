using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Velocity.App;

/// <summary>Windows' icon for a file type (by extension only; the file need not exist).</summary>
public static partial class FileIcons
{
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct ShFileInfo
    {
        public IntPtr Icon;
        public int Index;
        public uint Attributes;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string DisplayName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 80)] public string TypeName;
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    private static extern IntPtr SHGetFileInfoW(string path, uint attributes, ref ShFileInfo info, uint size, uint flags);

    [DllImport("user32.dll")]
    private static extern bool DestroyIcon(IntPtr icon);

    private const uint UseFileAttributes = 0x10, IconFlag = 0x100, SmallIcon = 0x1, Normal = 0x80;
    private static readonly Dictionary<string, ImageSource?> Cache = new(StringComparer.OrdinalIgnoreCase);

    public static ImageSource? For(string fileName, bool large = false)
    {
        string ext;
        try { ext = Path.GetExtension(fileName); } catch (ArgumentException) { ext = ""; }
        if (ext.Length > 20) ext = "";
        string key = ext + (large ? "|L" : "|S");
        if (Cache.TryGetValue(key, out var img)) return img;
        var info = new ShFileInfo();
        SHGetFileInfoW("file" + ext, Normal, ref info, (uint)Marshal.SizeOf<ShFileInfo>(), UseFileAttributes | IconFlag | (large ? 0 : SmallIcon));
        if (info.Icon != IntPtr.Zero)
        {
            try
            {
                img = Imaging.CreateBitmapSourceFromHIcon(info.Icon, Int32Rect.Empty, BitmapSizeOptions.FromEmptyOptions());
                img.Freeze();
            }
            catch (Exception ex) when (ex is COMException or ArgumentException) { img = null; }
            finally { DestroyIcon(info.Icon); }
        }
        return Cache[key] = img;
    }
}
