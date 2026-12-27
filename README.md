<p align="center"><img src="launcher/logo.png" alt="Visix" width="220"></p>

# Visix

A compatibility layer that runs one Xbox Series title natively on Windows, from files you supply yourself, together
with a simple launcher. Visix is a modified version of LarpCeption, a fork of
**larp by CNF**, which comes from VIctory. Almost all of the work in it is theirs: see [CREDITS.md](CREDITS.md).

**There are no game files, game assets or keys here.** You need your own legal copy of the game. Visix has no
connection with the maker of the game, Microsoft, NVIDIA or AMD, and the projects it is based on do not support it.

Türkçe kılavuz: [launcher/package/OKU-BENI.txt](launcher/package/OKU-BENI.txt)

<p align="right"><sub>made by six#0189 on Fluxer</sub></p>

## What is in it

- **A launcher** (`Visix.exe`) in ten languages: choose the game folder, let it check the computer, download the
  NVIDIA files, press PLAY. *Detailed settings* has the options of the F10 menu in the game.
- **Upscaling**: DLSS, DLAA, Ray Reconstruction, FSR.
- **Frame generation**: DLSS on RTX 40 and 50, AMD FSR 2x on other cards.
- **Less video memory pressure**, meant for 8 GB cards: smaller texture heaps with compaction, a tiled render target
  pool, unused blocks given back.
- **Controls**: Xbox and PlayStation controllers, mouse and keyboard, first-person view with its own field of view.

## Requirements

- Windows 10 or 11, 64-bit, and a processor with AVX2
- A DirectX 12 graphics card; 8 GB of video memory is what it was played with
- At least 20 GB free on the disk for the prepared shaders

It was played on one computer only: RTX 5070 Laptop 8 GB, 24 GB RAM, Windows 11, 1920x1080. Other hardware, AMD and
Intel cards included, is untested.

## Using it

1. Extract the whole package to a simple folder such as `C:\Visix`.
2. Open `Visix.exe` and complete its three steps.
3. Press PLAY. The first start takes long, because the shaders are prepared on your computer.

The player's guide: [English](launcher/package/README.txt), [Turkish](launcher/package/OKU-BENI.txt).

| Key | |
|---|---|
| F10 | Settings |
| F9 | Performance display |
| F7 | First person |
| Alt+Enter | Full screen |

## Settings for your own computer

The package has the values its maker plays with, on an RTX 5070 Laptop 8 GB with a Core i7-13650HX and 24 GB of RAM. On a
weaker computer, or if something looks or runs worse, change these in `bin\visix.env`: close the game, open the file in
Notepad, change the line, save, and start again. They are for Visix, not for Visix Hustler.

| Line | What it does | When to change it |
|---|---|---|
| `LARP_DSTORAGE_WORKERS=6` | 6 threads load the map, so that roads and buildings can come faster | With 16 GB of RAM or a weaker processor, if the game stutters: put a `#` in front. It then uses 4 at most. |
| `LARP_VRAM_GOVERNOR=1` | When the card's memory is full, textures not used for a while and empty blocks are let go. Texture detail is not lowered. Experimental: no gain in speed was measured. | If textures come late or it stutters more: write `0`. |
| `LARP_DLSS_PRESET=M` | The DLSS model. Also in the launcher: *Detailed settings*, "DLSS model". No effect while Ray Reconstruction is on. | On RTX 20 and 30, where `M` costs much more, or if far trees look blurred or shimmer: `K`. |

HDR10 is off by default. Turn HDR on in Windows for the main display, then in the launcher choose *Detailed settings* >
*Display* > *HDR*; the brightness of the interface and of the screen are below it. Its maker has not tested it.

## Building

One command builds both programs and the launcher and puts them in one folder. You need Windows 10 or 11 and:

1. **Rust**: [rustup](https://rustup.rs). It fetches the two versions this source names by itself.
2. **Visual Studio 2022 C++ build tools**: the [installer](https://aka.ms/vs/17/release/vs_BuildTools.exe), with
   "Desktop development with C++", which brings the **Windows SDK** too (10.0.26100 was used).
3. **Git**, about 25 GB of free disk and an internet connection.

```powershell
git clone <this repository's address> C:\Visix-source
cd C:\Visix-source
powershell -ExecutionPolicy Bypass -File build.ps1
```

The result is `Visix-build\Visix\Visix.exe`, beside the source folder: Visix does not run from inside its own source
(`-Out` names another place). The first build takes half an hour or more. `-VisixOnly` leaves Visix Hustler
out and `-Zip` makes a package to pass on, with the source in it. What is missing on your computer is named at the start.

The script fetches AMD's FSR files and Microsoft's Direct3D 12 runtime from AMD and Microsoft and checks them; the
launcher fetches NVIDIA's DLSS files with one press. Your own game is not needed to build, only to play: Visix Hustler
makes its `render.pack` from it on your computer, and that file must not be shared.

### By hand

`build.ps1` only runs these for you. In PowerShell, from the root of the source:

```powershell
# Visix: target\release\larp.exe and target\shader-replace
$p = (Join-Path $PWD 'pgo/merged.profdata').Replace('\','/')
(Get-Content .cargo/config.avx2.toml -Raw).Replace('__PGO_PROFILE__', $p) | Set-Content .cargo/config.toml
cargo build --release --locked -p larp

# The launcher: target\launcher\Visix.exe
powershell -ExecutionPolicy Bypass -File launcher\build.ps1
```

Visix Hustler is built in two steps, because `darner.exe` carries what the first one makes. Use a new PowerShell window.
`D3D12Core.dll` is in `build\native\bin\x64` of the NuGet package
[Microsoft.Direct3D.D3D12 1.620.2](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.620.2); put it in a folder with
the package's `LICENSE.txt`, renamed `microsoft-d3d12-license.txt`.

```powershell
$root = "$PWD"
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=user"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = 'link.exe'
$env:DARNER_BUILD = 'visixhustler-2'
$env:DARNER_BUILD_ID = 'dev-yerel'
$env:DARNER_D3D12_DIR = 'C:\path\to\D3D12'
$env:DARNER_NATIVE_DIR = "$root\target\hustler-native\release"

cd "$root\hustler\native"
$env:CARGO_TARGET_DIR = "$root\target\hustler-native"
cargo build --release --locked -p darner-native

cd "$root\hustler"
$env:CARGO_TARGET_DIR = "$root\target\hustler"
cargo build --release --locked -p darner
```

Where each file goes in the folder to play from is in [launcher/package.ps1](launcher/package.ps1): `larp.exe` and
`shader-replace` in `bin`, AMD's three DLLs in `bin\fsr`, `darner.exe` in `VisixHustler`.

## Where things are

| Folder | |
|---|---|
| `apps/larp`, `crates/` | Visix: the layer |
| [`hustler/`](hustler/README.md) | Visix Hustler: the second program, made from Darner |
| `build.ps1` | Builds it all |
| `shaders/replace` | Replacement shaders |
| `launcher/` | The launcher, its languages, tests and package |
| `locales/` | The F10 menu's languages |
| `docs/` | The base project's documentation: [its README](docs/README-larp.md), [environment variables](docs/environment-variables.md), [controls](docs/controls-and-input.md), [crashes](docs/troubleshooting-and-crashes.md) |

The documents in `docs/` were written for larp. The switches and explanations mostly hold here too, but the launch
files, downloads and support links in them are not those of Visix.

## Licence and credits

GPL-3.0-or-later, without warranty: [LICENSE](LICENSE). If you pass the program on, pass its source on as well.
Who made what, and the licences of the parts by others: [CREDITS.md](CREDITS.md).
