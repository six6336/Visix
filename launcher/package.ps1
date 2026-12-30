# Puts the Visix package together from what build.ps1 (the one in the root, which calls this) built.
param([Parameter(Mandatory)][string]$Out,
    # AMD's signed DLLs and their license.md.
    [Parameter(Mandatory)][string]$Fsr, [string]$Version = '1.0',
    # Visix Hustler's darner.exe, and Microsoft's D3D12 runtime for it; without them the package has Visix alone.
    [string]$NativeProgram, [string]$D3D12, [switch]$Zip)
$ErrorActionPreference = 'Stop'
$src = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
# Without a repository (the source as a download) or with changes there is no source to put in: fine to play with, not to pass on.
$whole = $false
if ((Test-Path (Join-Path $src '.git')) -and (Get-Command git -ErrorAction SilentlyContinue)) {
    $whole = -not (git -C $src status --porcelain)
}
if ($Zip -and -not $whole) { throw 'a zip carries the source it was built from: it needs the git repository, with everything committed' }
$p = Join-Path $Out 'Visix'
if (Test-Path $p) { throw "$p exists already" }
foreach ($d in 'bin\fsr', 'bin\shader-replace', 'lisanslar') { New-Item -ItemType Directory -Force (Join-Path $p $d) | Out-Null }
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
Copy-Item "$Fsr\license.md" "$p\lisanslar\AMD-FidelityFX.md"
Copy-Item (Join-Path $src 'crates\larp-gpu\d3d12ma\LICENSE.txt') "$p\lisanslar\D3D12MemoryAllocator.txt"
Copy-Item (Join-Path $src 'crates\larp-gpu\d3d12ma\NOTICES.txt') "$p\lisanslar\D3D12MemoryAllocator-NOTICES.txt"
Copy-Item (Join-Path $src 'crates\larp-gpu\src\nis\LICENSE.txt') "$p\lisanslar\NVIDIA-Image-Scaling.txt"
Copy-Item (Join-Path $src 'third-party\libdeflate-1.27\COPYING') "$p\lisanslar\libdeflate.txt"
Copy-Item (Join-Path $src 'crates\larp-hle\lib\opus-LICENSE.txt') "$p\lisanslar\opus.txt"
if ($whole) {
    New-Item -ItemType Directory -Force "$p\kaynak" | Out-Null
    git -C $src archive --format=zip --prefix=visix-kaynak/ -o "$p\kaynak\visix-kaynak.zip" HEAD
    if ($LASTEXITCODE) { throw 'git archive failed' }
} else { Write-Warning 'The source is not in this folder (no repository, or changes not committed): do not pass it on.' }
if ($D3D12 -and (Test-Path "$D3D12\D3D12Core.dll")) {
    $sig = Get-AuthenticodeSignature "$D3D12\D3D12Core.dll"
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'Microsoft') { throw "D3D12Core.dll is not Microsoft's" }
    New-Item -ItemType Directory -Force "$p\bin\D3D12" | Out-Null
    Copy-Item "$D3D12\D3D12Core.dll", "$D3D12\microsoft-d3d12-license.txt" "$p\bin\D3D12"
}
if ($NativeProgram) {
    $n = Join-Path $p 'VisixHustler'
    New-Item -ItemType Directory -Force "$n\D3D12" | Out-Null
    # darner.exe carries the rest. What it makes from the game (native\) is the game's content and never goes in here.
    Copy-Item $NativeProgram "$n\darner.exe"
    $sig = Get-AuthenticodeSignature "$D3D12\D3D12Core.dll"
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'Microsoft') { throw "D3D12Core.dll is not Microsoft's" }
    Copy-Item "$D3D12\D3D12Core.dll", "$D3D12\microsoft-d3d12-license.txt" "$n\D3D12"
    foreach ($f in 'LICENSE', 'NOTICE.md', 'CREDITS.md', 'THIRD-PARTY-NOTICES.md', 'VISIXHUSTLER.md') { Copy-Item (Join-Path $src "hustler\$f") $n }
}
# Nothing of the game, of the player or of NVIDIA's.
$wrong = Get-ChildItem $p -Recurse -File | Where-Object { $_.Name -match '^(render\..*pack|render\.pipelines|created-.*|nvngx_.*|sl\..*|settings\.ini|menu_style\.ini|game-dir\.txt|cache-dir\.txt|GA\d+_.*|sm86_.*|dlssg_sm86.*|libxess.*|libxell.*)$' }
if ($wrong) { throw "not for a package: $($wrong.FullName -join ', ')" }
if ($Zip) {
    $file = Join-Path $Out "Visix-$Version.zip"
    if (Test-Path $file) { Remove-Item $file }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($p, $file, 'Optimal', $true)
    Get-FileHash $file | Format-List Path, Hash
}
