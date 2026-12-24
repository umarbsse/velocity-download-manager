using System.Windows.Input;

namespace Velocity.App;

public static class Commands
{
    private static RoutedUICommand Make(string text, string name, params InputGesture[] gestures) =>
        new(text, name, typeof(Commands), new InputGestureCollection(gestures));

    public static readonly RoutedUICommand AddUrl = Make(Loc.T("Cmd_AddUrl"), nameof(AddUrl), new KeyGesture(Key.N, ModifierKeys.Control));
    public static readonly RoutedUICommand AddMedia = Make(Loc.T("Cmd_AddMedia"), nameof(AddMedia), new KeyGesture(Key.N, ModifierKeys.Control | ModifierKeys.Shift));
    public static readonly RoutedUICommand Grabber = Make(Loc.T("Cmd_Grabber"), nameof(Grabber), new KeyGesture(Key.G, ModifierKeys.Control));
    public static readonly RoutedUICommand Resume = Make(Loc.T("Cmd_Resume"), nameof(Resume), new KeyGesture(Key.R, ModifierKeys.Control));
    public static readonly RoutedUICommand Pause = Make(Loc.T("Cmd_Pause"), nameof(Pause), new KeyGesture(Key.P, ModifierKeys.Control));
    public static readonly RoutedUICommand ResumeAll = Make(Loc.T("Cmd_ResumeAll"), nameof(ResumeAll), new KeyGesture(Key.R, ModifierKeys.Control | ModifierKeys.Shift));
    public static readonly RoutedUICommand PauseAll = Make(Loc.T("Cmd_PauseAll"), nameof(PauseAll), new KeyGesture(Key.P, ModifierKeys.Control | ModifierKeys.Shift));
    public static readonly RoutedUICommand Delete = Make(Loc.T("Cmd_Delete"), nameof(Delete), new KeyGesture(Key.Delete));
    public static readonly RoutedUICommand DeleteWithFile = Make(Loc.T("Cmd_DeleteWithFile"), nameof(DeleteWithFile), new KeyGesture(Key.Delete, ModifierKeys.Shift));
    public static readonly RoutedUICommand Restart = Make(Loc.T("Cmd_Restart"), nameof(Restart));
    public static readonly RoutedUICommand RefreshAddress = Make(Loc.T("Cmd_RefreshAddress"), nameof(RefreshAddress));
    public static readonly RoutedUICommand MoveRename = Make(Loc.T("Cmd_MoveRename"), nameof(MoveRename));
    public static readonly RoutedUICommand OpenFile = Make(Loc.T("Cmd_OpenFile"), nameof(OpenFile), new KeyGesture(Key.Enter));
    public static readonly RoutedUICommand OpenFolder = Make(Loc.T("Cmd_OpenFolder"), nameof(OpenFolder), new KeyGesture(Key.E, ModifierKeys.Control));
    public static readonly RoutedUICommand CopyUrl = Make(Loc.T("Cmd_CopyUrl"), nameof(CopyUrl), new KeyGesture(Key.C, ModifierKeys.Control));
    public static readonly RoutedUICommand AddBatch = Make(Loc.T("Cmd_AddBatch"), nameof(AddBatch), new KeyGesture(Key.B, ModifierKeys.Control));
    public static readonly RoutedUICommand OpenWith = Make(Loc.T("Cmd_OpenWith"), nameof(OpenWith));
    public static readonly RoutedUICommand DeleteCompleted = Make(Loc.T("Tool_DeleteCompleted"), nameof(DeleteCompleted));
    public static readonly RoutedUICommand TellFriend = Make(Loc.T("Tool_TellFriend"), nameof(TellFriend));
    public static readonly RoutedUICommand ShowDownload = Make(Loc.T("Cmd_ShowDownload"), nameof(ShowDownload), new KeyGesture(Key.D, ModifierKeys.Control));
    public static readonly RoutedUICommand Properties = Make(Loc.T("Cmd_Properties"), nameof(Properties), new KeyGesture(Key.Enter, ModifierKeys.Alt));
    public static readonly RoutedUICommand Options = Make(Loc.T("Cmd_Options"), nameof(Options), new KeyGesture(Key.OemComma, ModifierKeys.Control));
    public static readonly RoutedUICommand Find = Make(Loc.T("Cmd_Find"), nameof(Find), new KeyGesture(Key.F, ModifierKeys.Control));
    public static readonly RoutedUICommand FindNext = Make(Loc.T("Cmd_FindNext"), nameof(FindNext), new KeyGesture(Key.F3));
    public static readonly RoutedUICommand CloseWindow = Make(Loc.T("Cmd_CloseWindow"), nameof(CloseWindow));
    public static readonly RoutedUICommand ExitAll = Make(Loc.T("Cmd_ExitAll"), nameof(ExitAll));
    public static readonly RoutedUICommand CheckUpdates = Make(Loc.T("Cmd_CheckUpdates"), nameof(CheckUpdates));
    public static readonly RoutedUICommand About = Make(Loc.T("Cmd_About"), nameof(About));
    public static readonly RoutedUICommand StartQueue = Make(Loc.T("Cmd_StartQueue"), nameof(StartQueue));
    public static readonly RoutedUICommand StopQueue = Make(Loc.T("Cmd_StopQueue"), nameof(StopQueue));
    public static readonly RoutedUICommand ManageQueues = Make(Loc.T("Cmd_ManageQueues"), nameof(ManageQueues), new KeyGesture(Key.Q, ModifierKeys.Control));
    public static readonly RoutedUICommand MoveUp = Make(Loc.T("Cmd_MoveUp"), nameof(MoveUp), new KeyGesture(Key.Up, ModifierKeys.Control));
    public static readonly RoutedUICommand MoveDown = Make(Loc.T("Cmd_MoveDown"), nameof(MoveDown), new KeyGesture(Key.Down, ModifierKeys.Control));
}
