<#
.SYNOPSIS
  Builds the sample downloadable toolbar skin "Badges" (PNG pictures: white
  symbols on coloured rounded badges) as a .vdmskin file. See docs/SKINS.md.
.PARAMETER Out
  The .vdmskin file to write.
#>
param([string]$Out = (Join-Path (Split-Path -Parent $PSScriptRoot) 'out\skins\Badges.vdmskin'))
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

# Button -> (glyph of Segoe Fluent Icons, badge colour)
$buttons = [ordered]@{
    AddUrl       = @(0xE710, '#2E7D32'); Resume    = @(0xE768, '#1565C0'); Pause     = @(0xE769, '#EF6C00')
    ResumeAll    = @(0xE8EE, '#1565C0'); PauseAll  = @(0xE769, '#E65100'); StartQueue = @(0xE8FD, '#6A1B9A')
    StopQueue    = @(0xE71A, '#4A148C'); ManageQueues = @(0xE787, '#00838F'); Grabber = @(0xE774, '#00695C')
    Delete       = @(0xE74D, '#C62828'); Options   = @(0xE713, '#455A64')
    DeleteCompleted = @(0xE73E, '#AD1457'); TellFriend = @(0xE8E1, '#3949AB')
}
$fontName = if ((New-Object System.Drawing.Text.InstalledFontCollection).Families.Name -contains 'Segoe Fluent Icons') { 'Segoe Fluent Icons' } else { 'Segoe MDL2 Assets' }

$work = Join-Path $env:TEMP ('vdm-skin-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $work | Out-Null
try {
    $manifest = [ordered]@{ id = 'badges'; name = 'Badges'; author = 'Velocity'; version = '1.0'; buttons = [ordered]@{} }
    foreach ($key in $buttons.Keys) {
        $glyph, $color = $buttons[$key]
        $size = 48
        $bmp = New-Object System.Drawing.Bitmap $size, $size
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.SmoothingMode = 'AntiAlias'; $g.TextRenderingHint = 'AntiAliasGridFit'
        $g.Clear([System.Drawing.Color]::Transparent)
        $path = New-Object System.Drawing.Drawing2D.GraphicsPath
        $r = 12; $w = $size - 2
        $path.AddArc(1, 1, $r, $r, 180, 90); $path.AddArc($w - $r + 1, 1, $r, $r, 270, 90)
        $path.AddArc($w - $r + 1, $w - $r + 1, $r, $r, 0, 90); $path.AddArc(1, $w - $r + 1, $r, $r, 90, 90); $path.CloseFigure()
        $g.FillPath((New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml($color))), $path)
        $font = New-Object System.Drawing.Font $fontName, 28, ([System.Drawing.FontStyle]::Regular), ([System.Drawing.GraphicsUnit]::Pixel)
        $fmt = New-Object System.Drawing.StringFormat; $fmt.Alignment = 'Center'; $fmt.LineAlignment = 'Center'
        $g.DrawString([string][char]$glyph, $font, [System.Drawing.Brushes]::White, (New-Object System.Drawing.RectangleF 0, 1, $size, $size), $fmt)
        $g.Dispose()
        $file = "$($key.ToLowerInvariant()).png"
        $bmp.Save((Join-Path $work $file), [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
        $manifest.buttons[$key] = @{ image = $file }
    }
    [IO.File]::WriteAllText((Join-Path $work 'skin.json'), ($manifest | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding $false))
    New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
    Remove-Item $Out -ErrorAction SilentlyContinue
    [System.IO.Compression.ZipFile]::CreateFromDirectory($work, $Out)
    Write-Host "skin written: $Out"
} finally { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
