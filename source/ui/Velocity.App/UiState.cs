using System.IO;
using System.Text.Json;

namespace Velocity.App;

/// <summary>Per-user window and column layout, stored in %LOCALAPPDATA%\Velocity\ui.json.</summary>
public sealed class UiState
{
    public double Left { get; set; } = double.NaN;
    public double Top { get; set; } = double.NaN;
    public double Width { get; set; } = 1000;
    public double Height { get; set; } = 560;
    public bool Maximized { get; set; }
    public double SidebarWidth { get; set; } = 146;
    public List<ColumnState> Columns { get; set; } = [];
    /// <summary>Floating drop target shown, and where.</summary>
    public bool DropTarget { get; set; }
    /// <summary>Download list text size: 0 normal, 1 large, 2 extra large.</summary>
    public int TextSize { get; set; }
    /// <summary>Toolbar: hidden buttons (command names) and style (0 icons+text, 1 icons, 2 text, 3 large).</summary>
    public List<string> HiddenButtons { get; set; } = ["ResumeAll", "Grabber"];
    public int ToolbarStyle { get; set; } = 3;
    /// <summary>Toolbar skin id.</summary>
    public string Skin { get; set; } = Velocity.Core.Skins.Classic;
    /// <summary>Layout generation: an older ui.json gets the classic layout once.</summary>
    public int Layout { get; set; }
    public const int CurrentLayout = 2;
    public bool HideSidebar { get; set; }
    public bool ShowStatusBar { get; set; }
    /// <summary>Parts of the download window (Options → Downloads).</summary>
    public bool HideLimiterTab { get; set; }
    public bool HideCompletionTab { get; set; }
    public bool HideDetails { get; set; }
    /// <summary>Font of the program (View → Font); empty / 0 = the look's own.</summary>
    public string FontName { get; set; } = "";
    /// <summary>In points.</summary>
    public double FontSize { get; set; }
    /// <summary>Grabber settings saved as templates.</summary>
    public List<GrabberTemplate> GrabberTemplates { get; set; } = [];
    /// <summary>Folders used last, for the "Save As" list.</summary>
    public List<string> RecentFolders { get; set; } = [];
    public double DropLeft { get; set; } = double.NaN;
    public double DropTop { get; set; } = double.NaN;

    public sealed class GrabberTemplate
    {
        public string Name { get; set; } = "";
        public Velocity.Core.Ipc.GrabberProject Project { get; set; } = new();
    }

    public sealed class ColumnState
    {
        public string Key { get; set; } = "";
        public bool Visible { get; set; } = true;
        public double Width { get; set; }
        public int DisplayIndex { get; set; }
    }

    // "Not set" positions are NaN, which plain JSON cannot hold.
    private static readonly JsonSerializerOptions Json = new()
    {
        WriteIndented = true,
        NumberHandling = System.Text.Json.Serialization.JsonNumberHandling.AllowNamedFloatingPointLiterals,
    };

    private static string FilePath => Path.Combine(Velocity.Core.Ipc.CoreClientOptions.DefaultDataDir(), "ui.json");

    private static UiState? _current;
    /// <summary>The one state shared by all windows.</summary>
    public static UiState Current => _current ??= Load();

    private static UiState Load()
    {
        try
        {
            if (File.Exists(FilePath) && JsonSerializer.Deserialize<UiState>(File.ReadAllText(FilePath), Json) is { } st)
            {
                if (st.Layout < CurrentLayout)
                {
                    // 0.5 and older: other columns, toolbar and icons. Keep what is still right.
                    var fresh = new UiState();
                    (st.Columns, st.HiddenButtons, st.ToolbarStyle, st.SidebarWidth) = ([], fresh.HiddenButtons, fresh.ToolbarStyle, fresh.SidebarWidth);
                    if (st.Skin == "standard") st.Skin = fresh.Skin;
                    st.Layout = CurrentLayout;
                }
                return st;
            }
        }
        catch (Exception ex) when (ex is IOException or JsonException or UnauthorizedAccessException) { }
        return new UiState { Layout = CurrentLayout };
    }

    public void Save()
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
            File.WriteAllText(FilePath, JsonSerializer.Serialize(this, Json));
        }
        // Saving the layout must never take the window down.
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException) { }
    }
}
