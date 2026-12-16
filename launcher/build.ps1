# Builds Visix.exe with the .NET Framework compiler that ships with Windows.
#   powershell -ExecutionPolicy Bypass -File launcher\build.ps1 [-Out folder]
param([string]$Out = (Join-Path $PSScriptRoot '..\target\launcher'))
$ErrorActionPreference = 'Stop'
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

# The icon: a white V on a violet tile, as a PNG inside an .ico.
Add-Type -AssemblyName System.Drawing
$ico = Join-Path $Out 'visix.ico'
$pngs = foreach ($n in 16, 32, 48, 256) {
    $b = New-Object Drawing.Bitmap $n, $n
    $g = [Drawing.Graphics]::FromImage($b)
    $g.SmoothingMode = 'AntiAlias'
    $r = New-Object Drawing.Rectangle 0, 0, $n, $n
    $fill = New-Object Drawing.Drawing2D.LinearGradientBrush $r, ([Drawing.Color]::FromArgb(142, 112, 255)), ([Drawing.Color]::FromArgb(82, 48, 210)), 60
    $d = [single]($n * 0.44); $e = [single]($n - $d)
    $path = New-Object Drawing.Drawing2D.GraphicsPath
    $path.AddArc(0, 0, $d, $d, 180, 90); $path.AddArc($e, 0, $d, $d, 270, 90)
    $path.AddArc($e, $e, $d, $d, 0, 90); $path.AddArc(0, $e, $d, $d, 90, 90); $path.CloseFigure()
    $g.FillPath($fill, $path)
    $pen = New-Object Drawing.Pen ([Drawing.Color]::White), ([single]($n * 0.14))
    $pen.StartCap = 'Round'; $pen.EndCap = 'Round'; $pen.LineJoin = 'Round'
    $pts = [Drawing.PointF[]]@((New-Object Drawing.PointF ($n * 0.27), ($n * 0.29)), (New-Object Drawing.PointF ($n * 0.5), ($n * 0.73)), (New-Object Drawing.PointF ($n * 0.73), ($n * 0.29)))
    $g.DrawLines($pen, $pts)
    $m = New-Object IO.MemoryStream
    $b.Save($m, [Drawing.Imaging.ImageFormat]::Png)
    , @($n, $m.ToArray())
}
$w = New-Object IO.BinaryWriter ([IO.File]::Create($ico))
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$pngs.Count)
$at = 6 + 16 * $pngs.Count
foreach ($p in $pngs) {
    $w.Write([byte]($p[0] % 256)); $w.Write([byte]($p[0] % 256)); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$p[1].Length); $w.Write([uint32]$at)
    $at += $p[1].Length
}
foreach ($p in $pngs) { $w.Write([byte[]]$p[1]) }
$w.Close()

$refs = 'System.dll', 'System.Core.dll', 'Microsoft.CSharp.dll', 'System.Drawing.dll', 'System.Windows.Forms.dll', 'System.IO.Compression.dll' | ForEach-Object { "-r:$_" }
$src = Join-Path $PSScriptRoot 'Launcher.cs'
& $csc -nologo -codepage:65001 -target:winexe -platform:x64 -optimize+ "-win32icon:$ico" "-win32manifest:$PSScriptRoot\app.manifest" "-out:$Out\Visix.exe" @refs $src
if ($LASTEXITCODE) { throw 'launcher did not build' }
& $csc -nologo -codepage:65001 -target:exe -platform:x64 "-main:Visix.Tests" "-out:$Out\tests.exe" @refs $src (Join-Path $PSScriptRoot 'tests\Tests.cs')
if ($LASTEXITCODE) { throw 'tests did not build' }
& $csc -nologo -codepage:65001 -target:exe -platform:x64 "-out:$Out\echo.exe" (Join-Path $PSScriptRoot 'tests\Echo.cs')
if ($LASTEXITCODE) { throw 'echo did not build' }
Write-Host "built $Out\Visix.exe"
