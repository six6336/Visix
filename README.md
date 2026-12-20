<p align="center"><img src="launcher/logo.png" alt="Visix" width="220"></p>

# Visix

A compatibility layer that runs one Xbox Series title natively on Windows, from files you supply yourself, together
with a simple launcher. Visix is a modified version of LarpCeption, a fork of
larp, which comes from VIctory.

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

## Building

You need Windows, Rust (`rust-toolchain.toml` picks the version), the Visual Studio 2022 C++ Build Tools and the
Windows SDK. In PowerShell, from the root of the source:

```powershell
$p = (Join-Path $PWD 'pgo/merged.profdata').Replace('\','/')
(Get-Content .cargo/config.avx2.toml -Raw).Replace('__PGO_PROFILE__', $p) | Set-Content .cargo/config.toml
cargo build --release -p larp --locked
powershell -ExecutionPolicy Bypass -File launcher\build.ps1
```

This makes `target\release\larp.exe` (the layer) and `target\launcher\Visix.exe` (the launcher). Paths from your
computer, your user name included, can end up in `larp.exe`; [launcher/README.md](launcher/README.md) says how to keep
them out and how the package is put together.

## Where things are

| Folder | |
|---|---|
| `apps/larp`, `crates/` | The layer |
| `shaders/replace` | Replacement shaders |
| `launcher/` | The launcher, its languages, tests and package |
| `locales/` | The F10 menu's languages |
| `docs/` | The base project's documentation: [its README](docs/README-larp.md), [environment variables](docs/environment-variables.md), [controls](docs/controls-and-input.md), [crashes](docs/troubleshooting-and-crashes.md) |

The documents in `docs/` were written for larp. The switches and explanations mostly hold here too, but the launch
files, downloads and support links in them are not those of Visix.

## Licence and credits

GPL-3.0-or-later, without warranty: [LICENSE](LICENSE). If you pass the program on, pass its source on as well.
Who made what, and the licences of the parts by others: [CREDITS.md](CREDITS.md).
