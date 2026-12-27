# Builds Visix.exe with the .NET Framework compiler that ships with Windows.
#   powershell -ExecutionPolicy Bypass -File launcher\build.ps1 [-Out folder]
param([string]$Out = (Join-Path $PSScriptRoot '..\target\launcher'))
$ErrorActionPreference = 'Stop'
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

# The icon: the logo without its lettering, which is unreadable at these sizes.
Add-Type -AssemblyName System.Drawing
$ico = Join-Path $Out 'visix.ico'
$full = [Drawing.Image]::FromFile((Join-Path $PSScriptRoot 'icon.png'))
$pngs = foreach ($n in 16, 24, 32, 48, 64, 256) {
    $b = New-Object Drawing.Bitmap $n, $n
    $g = [Drawing.Graphics]::FromImage($b)
    $g.InterpolationMode = 'HighQualityBicubic'
    $g.PixelOffsetMode = 'HighQuality'
    $g.DrawImage($full, 0, 0, $n, $n)
    $g.Dispose()
    $m = New-Object IO.MemoryStream
    $b.Save($m, [Drawing.Imaging.ImageFormat]::Png)
    , @($n, $m.ToArray())
}
$full.Dispose()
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

$refs = 'System.dll', 'System.Core.dll', 'Microsoft.CSharp.dll', 'System.Drawing.dll', 'System.Windows.Forms.dll', 'System.IO.Compression.dll', 'System.IO.Compression.FileSystem.dll', 'System.Web.Extensions.dll' | ForEach-Object { "-r:$_" }
$res = @("-resource:$PSScriptRoot\logo.png,logo.png") + (Get-ChildItem "$PSScriptRoot\lang\*.txt" | ForEach-Object { "-resource:$($_.FullName),$($_.Name)" }) +
    (Get-ChildItem "$PSScriptRoot\..\locales\*.json" | ForEach-Object { "-resource:$($_.FullName),menu.$($_.Name)" }) +
    (Get-ChildItem "$PSScriptRoot\..\locales\*.json" | ForEach-Object { "-resource:$PSScriptRoot\..\hustler\locales\$($_.Name),hustler.$($_.Name)" }) + @("-resource:$PSScriptRoot\settings.txt,settings.txt", "-resource:$PSScriptRoot\hustler-settings.txt,hustler-settings.txt", "-resource:$PSScriptRoot\..\crates\larp-hle\src\settings\consoles.txt,consoles.txt")
$src = Join-Path $PSScriptRoot 'Launcher.cs'
& $csc -nologo -codepage:65001 -target:winexe -platform:x64 -optimize+ "-win32icon:$ico" "-win32manifest:$PSScriptRoot\app.manifest" @res "-out:$Out\Visix.exe" @refs $src
if ($LASTEXITCODE) { throw 'launcher did not build' }
& $csc -nologo -codepage:65001 -target:exe -platform:x64 "-main:Visix.Tests" @res "-out:$Out\tests.exe" @refs $src (Join-Path $PSScriptRoot 'tests\Tests.cs')
if ($LASTEXITCODE) { throw 'tests did not build' }
& $csc -nologo -codepage:65001 -target:exe -platform:x64 "-out:$Out\echo.exe" (Join-Path $PSScriptRoot 'tests\Echo.cs')
if ($LASTEXITCODE) { throw 'echo did not build' }
Write-Host "built $Out\Visix.exe"
