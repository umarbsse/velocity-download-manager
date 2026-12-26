using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;

namespace Velocity.App;

/// <summary>Asks before downloads and their files are deleted: to the Recycle Bin, or for good.</summary>
public sealed class DeleteDialog : Window
{
    private readonly CheckBox _permanent;
    public bool Permanent => _permanent.IsChecked == true;

    public DeleteDialog(string what)
    {
        Title = Loc.T("Main_DeleteTitle");
        AutomationProperties.SetAutomationId(this, "DeleteDialog");
        Width = 460;
        SizeToContent = SizeToContent.Height;
        ResizeMode = ResizeMode.NoResize;
        WindowStartupLocation = WindowStartupLocation.CenterOwner;
        ShowInTaskbar = false;
        var panel = new StackPanel { Margin = new Thickness(16) };
        panel.Children.Add(new TextBlock { Text = Loc.F("Main_RemoveWithFiles", what), TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 0, 0, 14) });
        // Never remembered: deleting for good is chosen each time.
        _permanent = new CheckBox { Content = Loc.T("Main_DeletePermanently") };
        AutomationProperties.SetAutomationId(_permanent, "PermanentBox");
        panel.Children.Add(_permanent);
        var note = new TextBlock { Text = Loc.T("Main_DeleteToBin"), TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 8, 0, 0) };
        void Update()
        {
            note.Text = Loc.T(Permanent ? "Main_DeleteNoUndo" : "Main_DeleteToBin");
            note.FontWeight = Permanent ? FontWeights.SemiBold : FontWeights.Normal;
            AutomationProperties.SetHelpText(_permanent, note.Text);
        }
        _permanent.Checked += (_, _) => Update();
        _permanent.Unchecked += (_, _) => Update();
        Update();
        panel.Children.Add(note);
        var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 18, 0, 0) };
        var delete = new Button { Content = Loc.T("Main_DeleteButton"), MinWidth = 90, Margin = new Thickness(0, 0, 8, 0) };
        AutomationProperties.SetAutomationId(delete, "DeleteButton");
        delete.Click += (_, _) => DialogResult = true;
        buttons.Children.Add(delete);
        // Enter cancels, so nothing is deleted by accident.
        var cancel = new Button { Content = Loc.T("Common_Cancel"), IsCancel = true, IsDefault = true, MinWidth = 90 };
        buttons.Children.Add(cancel);
        panel.Children.Add(buttons);
        Content = panel;
        Loaded += (_, _) => cancel.Focus();
    }
}
