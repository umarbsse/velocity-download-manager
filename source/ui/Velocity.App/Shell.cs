using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Windows;

namespace Velocity.App;

/// <summary>Opening files and folders with Windows. Programs are started by full
/// path, so the search order (which begins with Velocity's own folder) is never involved.</summary>
internal static class Shell
{
    public static string Explorer { get; } = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");
    private static string OpenWithExe { get; } = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "OpenWith.exe");

    private static void Try(Window owner, ProcessStartInfo info)
    {
        try { Process.Start(info)?.Dispose(); }
        catch (Win32Exception ex) { MessageBox.Show(owner, ex.Message, owner.Title, MessageBoxButton.OK, MessageBoxImage.Error); }
    }

    private static bool Exists(Window owner, string path)
    {
        if (File.Exists(path)) return true;
        MessageBox.Show(owner, Loc.F("Main_FileGone", path), owner.Title, MessageBoxButton.OK, MessageBoxImage.Error);
        return false;
    }

    public static void Open(Window owner, string path)
    {
        if (Exists(owner, path)) Try(owner, new ProcessStartInfo(path) { UseShellExecute = true });
    }

    public static void OpenWith(Window owner, string path)
    {
        if (!Exists(owner, path)) return;
        var info = new ProcessStartInfo(OpenWithExe) { UseShellExecute = false };
        info.ArgumentList.Add(path);
        Try(owner, info);
    }

    /// <summary>Show the file in its folder; the folder alone when the file is not there.</summary>
    public static void OpenFolder(Window owner, string? file, string folder)
    {
        if (file is not null && File.Exists(file))
            Try(owner, new ProcessStartInfo(Explorer) { Arguments = $"/select,\"{file}\"", UseShellExecute = false });
        else if (Directory.Exists(folder)) Try(owner, new ProcessStartInfo(folder) { UseShellExecute = true });
        else MessageBox.Show(owner, Loc.F("Main_FolderMissing", folder), owner.Title, MessageBoxButton.OK, MessageBoxImage.Error);
    }
}
