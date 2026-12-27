# Builds everything from this source and puts the playable folder together:
#
#   powershell -ExecutionPolicy Bypass -File build.ps1
#
# makes Visix-build\Visix beside this folder (Visix does not run inside its own source): Visix.exe (the
# launcher), Visix and Visix Hustler. It needs Windows 10 or 11, Rust (rustup), the
# Visual Studio 2022 C++ build tools and a Windows SDK; it says what is missing. The first run takes long (half an hour or
# more), about 25 GB of disk and an internet connection.
#
#   -VisixOnly   without Visix Hustler
#   -Zip         also Visix-build\Visix-<version>.zip
#   -Version     the zip's version
#   -Out         another folder than Visix-build; not one inside the source
#   -PipelineList <file>   a list of the engine's pipelines for Visix Hustler to carry (`darner pipeline-list --carry`):
#                its first preparation is then more complete. Without one it works too.
param([string]$Out, [string]$Version = '1.0.4', [switch]$Zip, [switch]$VisixOnly, [string]$PipelineList)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$root = $PSScriptRoot
if (-not $Out) { $Out = Join-Path ([IO.Path]::GetDirectoryName($root)) 'Visix-build' }
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
for ($d = $Out; $d; $d = [IO.Path]::GetDirectoryName($d)) {
    if (Test-Path -LiteralPath (Join-Path $d '.larp-root')) { throw "$Out is inside a copy of the Visix source ($d), where Visix does not run. Name a folder outside it with -Out." }
}
if (Test-Path (Join-Path $Out 'Visix')) {
    throw "$Out\Visix exists already. It may hold your saves, so it is not replaced: move it away, or name another folder with -Out."
}

# --- What has to be there.
$missing = @()
if (-not (Get-Command cargo -ErrorAction SilentlyContinue) -or -not (Get-Command rustup -ErrorAction SilentlyContinue)) {
    $missing += 'Rust: install rustup from https://rustup.rs (it then fetches the right versions by itself)'
}
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = if (Test-Path $vswhere) { & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath }
if (-not $vs) {
    $missing += 'C++ build tools: https://aka.ms/vs/17/release/vs_BuildTools.exe, with "Desktop development with C++"'
}
$dxc = Get-ChildItem (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin\*\x64\dxc.exe') -ErrorAction SilentlyContinue
if (-not $env:DXC -and -not $dxc) {
    $missing += 'Windows SDK with dxc.exe: https://developer.microsoft.com/windows/downloads/windows-sdk/ (10.0.26100 was used)'
}
if ($missing) { throw "Not installed:`n  - " + ($missing -join "`n  - ") }
$drive = Get-PSDrive -Name ([IO.Path]::GetPathRoot($root).Substring(0, 1)) -ErrorAction SilentlyContinue
if ($drive -and $drive.Free -lt 25GB) { Write-Warning ('{0:N0} GB free: the first build wants about 25.' -f ($drive.Free / 1GB)) }

# --- The makers' files, from the makers, checked. They are not in the source; NVIDIA's are the launcher's to fetch.
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$made = Join-Path $root 'target\runtime'
function Get-Checked([string]$Url, [string]$To, [string]$Sha256) {
    if ((Test-Path $To) -and (Get-FileHash $To -Algorithm SHA256).Hash -eq $Sha256) { return }
    New-Item -ItemType Directory -Force (Split-Path $To) | Out-Null
    Write-Host "fetching $Url"
    Invoke-WebRequest -Uri $Url -OutFile "$To.part" -UseBasicParsing
    $is = (Get-FileHash "$To.part" -Algorithm SHA256).Hash
    if ($is -ne $Sha256) { Remove-Item "$To.part"; throw "$Url is not the file this was made with (SHA-256 $is)" }
    Move-Item "$To.part" $To -Force
}
$fsr = Join-Path $made 'fsr'
$amd = 'https://raw.githubusercontent.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/v2.4.0/Kits/FidelityFX'
Get-Checked "$amd/signedbin/amd_fidelityfx_loader_dx12.dll" "$fsr\amd_fidelityfx_loader_dx12.dll" 'E2191D3C0828BE45EB8AFFD4E3EC0378F2293ADC345B772A7170EDCF3B021ECB'
Get-Checked "$amd/signedbin/amd_fidelityfx_framegeneration_dx12.dll" "$fsr\amd_fidelityfx_framegeneration_dx12.dll" 'E6843252F58B0341A0D80F6A20BC0D840643EE95BC48C22CAC08745344577BB6'
Get-Checked "$amd/signedbin/amd_fidelityfx_upscaler_dx12.dll" "$fsr\amd_fidelityfx_upscaler_dx12.dll" 'AAD4FCCCCB29084A655F9A4F9F613BD22C8C03FB4A0F8840148CC6543B4CCACE'
if (-not (Test-Path "$fsr\license.md")) { Invoke-WebRequest -Uri "$amd/docs/license.md" -OutFile "$fsr\license.md" -UseBasicParsing }

$d3d = Join-Path $made 'D3D12'
$core = '70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0'
if (-not $VisixOnly -and -not ((Test-Path "$d3d\D3D12Core.dll") -and (Test-Path "$d3d\microsoft-d3d12-license.txt") -and (Get-FileHash "$d3d\D3D12Core.dll").Hash -eq $core)) {
    $url = 'https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg'
    New-Item -ItemType Directory -Force $d3d | Out-Null
    Write-Host "fetching $url"
    Invoke-WebRequest -Uri $url -OutFile "$made\d3d12.nupkg" -UseBasicParsing
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $box = [IO.Compression.ZipFile]::OpenRead("$made\d3d12.nupkg")
    try {
        foreach ($f in @('build/native/bin/x64/D3D12Core.dll', 'D3D12Core.dll'), @('LICENSE.txt', 'microsoft-d3d12-license.txt')) {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($box.GetEntry($f[0]), (Join-Path $d3d $f[1]), $true)
        }
    } finally { $box.Dispose() }
    if ((Get-FileHash "$d3d\D3D12Core.dll").Hash -ne $core) { Remove-Item "$d3d\D3D12Core.dll"; throw 'D3D12Core.dll is not the file this was made with' }
}

# --- The programs. Your user folder is written as "user" in them, not by its name.
function Invoke-Cargo([string]$In, [string[]]$With) {
    Push-Location $In
    try {
        & cargo @With
        if ($LASTEXITCODE) { throw "cargo $($With -join ' ') failed in $In" }
    } finally { Pop-Location }
}
$mine = "--remap-path-prefix=$env:USERPROFILE=user"
$build = @('build', '--release', '--locked', '-p', 'larp')
if (Test-Path "$root\.cargo\config.toml") {
    Write-Host 'Visix, with the .cargo\config.toml that is there'
} else {
    Write-Host 'Visix'
    $flags = ("profile-use=$root\pgo\merged.profdata", $mine | ForEach-Object { '"' + $_.Replace('\', '\\') + '"' }) -join ', '
    $config = [IO.File]::ReadAllText("$root\.cargo\config.avx2.toml").Replace('"profile-use=__PGO_PROFILE__"', $flags)
    if (-not $config.Contains('--remap-path-prefix')) { throw '.cargo\config.avx2.toml is not as expected' }
    New-Item -ItemType Directory -Force "$root\target" | Out-Null
    [IO.File]::WriteAllText("$root\target\build-config.toml", $config)
    $build += '--config', "$root\target\build-config.toml"
}
Invoke-Cargo $root $build

$native = $null
if (-not $VisixOnly) {
    Write-Host 'Visix Hustler'
    # The folder above may have a config of its own (Visix's): these go before what it says.
    $set = @{
        CARGO_ENCODED_RUSTFLAGS = $mine
        CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = 'link.exe'
        CFLAGS_x86_64_pc_windows_msvc = ' '
        CXXFLAGS_x86_64_pc_windows_msvc = ' '
        DARNER_BUILD = 'visixhustler-2'
        DARNER_BUILD_ID = 'dev-yerel'
        DARNER_D3D12_DIR = $d3d
        DARNER_NATIVE_DIR = "$root\target\hustler-native\release"
        DARNER_NATIVE_LIST = $(if ($PipelineList) { (Resolve-Path $PipelineList).Path })
        CARGO_TARGET_DIR = "$root\target\hustler-native"
    }
    $was = @{}
    foreach ($k in $set.Keys) { $was[$k] = [Environment]::GetEnvironmentVariable($k); [Environment]::SetEnvironmentVariable($k, $set[$k]) }
    try {
        Invoke-Cargo "$root\hustler\native" @('build', '--release', '--locked', '-p', 'darner-native')
        $env:CARGO_TARGET_DIR = "$root\target\hustler"
        Invoke-Cargo "$root\hustler" @('build', '--release', '--locked', '-p', 'darner')
    } finally { foreach ($k in $was.Keys) { [Environment]::SetEnvironmentVariable($k, $was[$k]) } }
    $native = "$root\target\hustler\release\darner.exe"
}

# --- The launcher, and all of it in one folder.
& "$root\launcher\package.ps1" -Out $Out -Fsr $fsr -Version $Version -NativeProgram $native -D3D12 $d3d -Zip:$Zip
Write-Host "Ready: $Out\Visix\Visix.exe"
