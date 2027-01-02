<#
.SYNOPSIS
  Shared by the UI tests: the top-level windows of one program as UI Automation
  elements. Searching the children of the desktop instead asks every program,
  and waits half a minute when one of them does not respond.
#>
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class TopWindows {
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr h, uint what);
  // A dialog of a visible window is found below that window, as in the automation tree. 4 = GW_OWNER.
  public static IntPtr[] Of(uint pid) {
    var r = new List<IntPtr>();
    EnumWindows((h, l) => {
      uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) { var o = GetWindow(h, 4); if (o == IntPtr.Zero || !IsWindowVisible(o)) r.Add(h); }
      return true;
    }, IntPtr.Zero);
    return r.ToArray();
  }
}
"@
function Get-TopWindows([int]$processId, [string]$automationId) {
    foreach ($h in [TopWindows]::Of($processId)) {
        try {
            $w = [System.Windows.Automation.AutomationElement]::FromHandle($h)
            if (-not $automationId -or $w.Current.AutomationId -eq $automationId) { $w }
        } catch { } # closed meanwhile
    }
}
