using System.IO;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using Velocity.Core;

namespace Velocity.App;

/// <summary>
/// Installed toolbar skins: <c>%LOCALAPPDATA%\Velocity\skins\&lt;id&gt;\</c>
/// holding <c>skin.json</c> and its PNG pictures, next to the built-in skins.
/// </summary>
public static class SkinStore
{
    public static string Folder => Path.Combine(Velocity.Core.Ipc.CoreClientOptions.DefaultDataDir(), "skins");

    /// <summary>Built-in skins, then installed ones (broken ones are skipped).</summary>
    public static List<(SkinManifest Skin, string? Dir)> All()
    {
        var list = Skins.BuiltIn.Select(s => (s, (string?)null)).ToList();
        if (!Directory.Exists(Folder)) return list;
        foreach (var dir in Directory.GetDirectories(Folder).OrderBy(d => d, StringComparer.OrdinalIgnoreCase))
        {
            try
            {
                var m = Skins.ParseManifest(File.ReadAllText(Path.Combine(dir, "skin.json")));
                var images = Directory.GetFiles(dir, "*.png").Select(Path.GetFileName).OfType<string>().ToHashSet();
                Skins.Validate(m, images);
                if (m.Id == Path.GetFileName(dir) && list.All(x => x.Item1.Id != m.Id)) list.Add((m, dir));
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or FormatException) { }
        }
        return list;
    }

    /// <summary>Install a downloaded skin file; returns its manifest.</summary>
    public static SkinManifest Install(string file)
    {
        SkinManifest m;
        Dictionary<string, byte[]> files;
        using (var fs = File.OpenRead(file)) (m, files) = Skins.ReadPackage(fs);
        if (Skins.BuiltIn.Any(b => b.Id == m.Id)) throw new FormatException(Loc.F("Main_SkinBuiltIn", m.Id));
        string dir = Path.Combine(Folder, m.Id);
        string temp = dir + ".installing";
        if (Directory.Exists(temp)) Directory.Delete(temp, true);
        Directory.CreateDirectory(temp);
        foreach (var (name, data) in files) File.WriteAllBytes(Path.Combine(temp, name), data);
        if (Directory.Exists(dir)) Directory.Delete(dir, true);
        Directory.Move(temp, dir);
        return m;
    }

    public static void Remove(string id)
    {
        if (Skins.BuiltIn.Any(b => b.Id == id)) return;
        string dir = Path.Combine(Folder, id);
        if (Directory.Exists(dir)) Directory.Delete(dir, true);
    }

    /// <summary>A skin picture, decoded once at toolbar size (null if unreadable).</summary>
    public static ImageSource? LoadImage(string dir, string name)
    {
        try
        {
            var bmp = new BitmapImage();
            bmp.BeginInit();
            bmp.CacheOption = BitmapCacheOption.OnLoad; // file not kept open
            bmp.DecodePixelWidth = 48;
            bmp.UriSource = new Uri(Path.Combine(dir, name));
            bmp.EndInit();
            bmp.Freeze();
            return bmp;
        }
        catch (Exception ex) when (ex is IOException or NotSupportedException or UnauthorizedAccessException or InvalidOperationException or ArgumentException) { return null; }
    }
}
