# Puts the Visix package together: package.ps1 -Out <folder> -Fsr <folder with AMD's signed DLLs> -Licences <folder>
param([Parameter(Mandatory)][string]$Out, [Parameter(Mandatory)][string]$Fsr, [Parameter(Mandatory)][string]$Licences, [string]$Version = '1.0',
    # Visix Hustler's source and the darner.exe built from it; without them the package has Visix alone.
    [string]$NativeSource, [string]$NativeProgram)
$ErrorActionPreference = 'Stop'
$src = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (git -C $src status --porcelain) { throw 'uncommitted changes: the source in the package would not be the one built' }
$p = Join-Path $Out 'Visix'
if (Test-Path $p) { throw "$p exists already" }
foreach ($d in 'bin\fsr', 'bin\shader-replace', 'lisanslar', 'kaynak') { New-Item -ItemType Directory -Force (Join-Path $p $d) | Out-Null }
& (Join-Path $PSScriptRoot 'build.ps1') -Out (Join-Path $src 'target\launcher')
Copy-Item (Join-Path $src 'target\launcher\Visix.exe') $p
Copy-Item (Join-Path $src 'target\release\larp.exe') "$p\bin"
Copy-Item (Join-Path $src 'target\shader-replace\*') "$p\bin\shader-replace" -Recurse
Copy-Item (Join-Path $PSScriptRoot 'package\visix.env') "$p\bin"
Copy-Item (Join-Path $PSScriptRoot 'package\OKU-BENI.txt'), (Join-Path $PSScriptRoot 'package\README.txt') $p
Copy-Item (Join-Path $src 'docs\controls.example.ini') $p
foreach ($f in 'amd_fidelityfx_loader_dx12.dll', 'amd_fidelityfx_upscaler_dx12.dll', 'amd_fidelityfx_framegeneration_dx12.dll') {
    $sig = Get-AuthenticodeSignature (Join-Path $Fsr $f)
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'Advanced Micro Devices') { throw "$f is not AMD's" }
    Copy-Item (Join-Path $Fsr $f) "$p\bin\fsr"
}
Copy-Item (Join-Path $src 'LICENSE'), (Join-Path $src 'CREDITS.md') $p
Copy-Item "$Licences\fsr\license.md" "$p\lisanslar\AMD-FidelityFX.md"
Copy-Item (Join-Path $src 'crates\larp-gpu\d3d12ma\LICENSE.txt') "$p\lisanslar\D3D12MemoryAllocator.txt"
Copy-Item (Join-Path $src 'crates\larp-gpu\d3d12ma\NOTICES.txt') "$p\lisanslar\D3D12MemoryAllocator-NOTICES.txt"
Copy-Item (Join-Path $src 'crates\larp-gpu\src\nis\LICENSE.txt') "$p\lisanslar\NVIDIA-Image-Scaling.txt"
Copy-Item (Join-Path $src 'third-party\libdeflate-1.27\COPYING') "$p\lisanslar\libdeflate.txt"
Copy-Item "$Licences\opus.txt" "$p\lisanslar\opus.txt"
git -C $src archive --format=zip --prefix=visix-kaynak/ -o "$p\kaynak\visix-kaynak.zip" HEAD
if ($LASTEXITCODE) { throw 'git archive failed' }
if ($NativeSource) {
    if (git -C $NativeSource status --porcelain) { throw 'uncommitted changes in Visix Hustler' }
    $n = Join-Path $p 'VisixHustler'
    New-Item -ItemType Directory -Force "$n\D3D12" | Out-Null
    # darner.exe carries the rest. What it makes from the game (native\) is the game's content and never goes in here.
    Copy-Item $NativeProgram "$n\darner.exe"
    $d3d = Join-Path (Split-Path $NativeProgram) 'D3D12'
    $sig = Get-AuthenticodeSignature "$d3d\D3D12Core.dll"
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'Microsoft') { throw "D3D12Core.dll is not Microsoft's" }
    Copy-Item "$d3d\D3D12Core.dll", "$d3d\microsoft-d3d12-license.txt" "$n\D3D12"
    foreach ($f in 'LICENSE', 'NOTICE.md', 'CREDITS.md', 'THIRD-PARTY-NOTICES.md', 'VISIXHUSTLER.md') { Copy-Item (Join-Path $NativeSource $f) $n }
    git -C $NativeSource archive --format=zip --prefix=visixhustler-kaynak/ -o "$p\kaynak\visixhustler-kaynak.zip" HEAD
    if ($LASTEXITCODE) { throw 'git archive failed for Visix Hustler' }
}
# Nothing of the game, of the player or of NVIDIA's.
$wrong = Get-ChildItem $p -Recurse -File | Where-Object { $_.Name -match '^(render\..*pack|render\.pipelines|created-.*|nvngx_.*|sl\..*|settings\.ini|menu_style\.ini|game-dir\.txt)$' }
if ($wrong) { throw "not for a package: $($wrong.FullName -join ', ')" }
$zip = Join-Path $Out "Visix-$Version.zip"
if (Test-Path $zip) { Remove-Item $zip }
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::CreateFromDirectory($p, $zip, 'Optimal', $true)
Get-FileHash $zip | Format-List Path, Hash
