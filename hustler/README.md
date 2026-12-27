# Visix Hustler

The second program in the Visix package. It makes a Windows program from an Xbox Series title, on your PC, from files you supply: the title's own code runs on Windows with a Direct3D 12 renderer of its own, and none of the console's drawing commands are translated while you play. It is experimental.

It is a modified version of **Darner** (its v2026.12.26.01, `152ae6a2`, 26 December 2026), whose native renderer is built on **CoinTosser's Hustler**. Most of what is here is their work. What was changed or added, with the switch that turns each part off, is in [VISIXHUSTLER.md](VISIXHUSTLER.md).

**There are no game files or assets here.** You need your own legal copy of the game; `render.pack` is made from it on your own PC and must not be shared. Some programs in [shaders/replace](shaders/replace/README.md) were written by starting from the translation of one of the game's. Visix Hustler has no connection with the maker of the game, Microsoft, NVIDIA or AMD, and Darner and Hustler do not support it: please do not take its problems to them.

## Playing

Use the Visix launcher: choose **Visix Hustler** at the top, press the button that prepares `render.pack` once, then play. The settings are in the game, with F1 or F10. The launcher, the players' guides and the `build.ps1` that builds everything are in [the folder above](../README.md).

The rest of this page is Darner's, for those who build the program. Names such as `darner.exe` and `DARNER_*` are unchanged.

## Documentation

| Guide | What it covers |
|---|---|
| [Setup and save migration](docs/setup-and-quickstart.md) | Folder layout, `nv-profile`, `series-s` / `series-x`, laptop GPU choice, save transfers |
| [Troubleshooting](docs/troubleshooting-and-crashes.md) | Exit codes and crash offsets |
| [Controls and input](docs/controls-and-input.md) | Mouse and keyboard, DualSense, `controls.ini`, `mods\` |
| [Achievements](docs/achievements.md) | Unlock notices, the pause menu's Achievements and Darner menu entries, saved progress |
| [FAQ](docs/faq.md) | Common questions |
| [Switches](docs/environment-variables.md) | Every `darner.exe` command and `DARNER_*` switch |

## Folders

- Saves and settings: `%LOCALAPPDATA%\darner\data` (the same place as earlier Darner builds, so saves carry over).
- Caches: `%LOCALAPPDATA%\darner\cache-next`. This is not `cache`, because earlier Darner builds keep other formats there.

## Building from Source

Requirements: Windows 10/11 x64, Rust through rustup (it takes the version `rust-toolchain.toml` names), Visual Studio 2022 C++ Build Tools, and Windows 10/11 SDK (`dxc.exe`).

`darner.exe` carries the game's Windows program, which has a workspace of its own in `native/`. So that is built first, and `DARNER_NATIVE_DIR` says where it is:

```powershell
cd native
cargo build --release --locked -p darner-native --target x86_64-pc-windows-msvc
cd ..
$env:DARNER_NATIVE_DIR = "$PWD\native\target\x86_64-pc-windows-msvc\release"
cargo build --release --locked -p darner
# Then run target\release\darner.exe where it is, or copy it beside the release darner.exe you play with
```

Without `DARNER_NATIVE_DIR` the build goes through as well, but that `darner.exe` cannot start the game: it says that it "was made without the game's Windows program". The variable counts for the one PowerShell window. The tests (`cargo test --workspace`, here and in `native/`) are for changes to the code; a build does not need them.

### Running a source build in place

The steps above make `target\release\darner.exe`. Folders `D3D12\`, `dlss\` and `fsr\` of your own count beside `darner.exe`, not in `%LOCALAPPDATA%\darner`; what `darner get-dlss` and `darner get-fsr` fetch goes there (`nvidia-sdk\`, `amd-fidelityfx\`) and is found there. The other runtime files are redistributable SDK files that are not in this repository. Releases are a single `darner.exe` (there is no package with a `bin\` folder): the release exe carries the D3D12 runtime and writes it to `D3D12\` beside itself on its first start, and offers NVIDIA's and AMD's files (`darner get-dlss`, `darner get-fsr`) when they are missing. The easiest way to give a source build all of them is to run a release `darner.exe` once in a folder, then put the source build's `darner.exe` in that folder. To run `target\release\darner.exe` where it was built, give it each piece:

| Runtime piece | Where `darner.exe` looks | For `target\release\darner.exe` |
|---|---|---|
| Agility SDK (D3D12 runtime) | `D3D12\D3D12Core.dll` beside `darner.exe` | Copy the `D3D12\` folder a release `darner.exe` wrote beside itself to `target\release\D3D12\`, or take `D3D12Core.dll` and `d3d12SDKLayers.dll` from `build\native\bin\x64\` of the NuGet package [`Microsoft.Direct3D.D3D12` 1.620.2](https://www.nuget.org/packages/Microsoft.Direct3D.D3D12/1.620.2) (the version `apps/darner/src/agility.rs` asks for). Without it, darner runs on Windows' own D3D12 runtime, logs `D3D12 runtime: asking Windows for SDK version ... (no D3D12\D3D12Core.dll beside darner.exe)`, byte-offset buffer views are off, and DLSS 5 is refused (F1 says the D3D12 folder is missing). |
| DLSS | `DARNER_DLSS_PATH`, else `dlss\` beside `darner.exe` | Run `darner get-dlss` (it fetches NVIDIA's files), or copy a `dlss\` folder you already have to `target\release\dlss\`, or set `DARNER_DLSS_PATH` to it. For `DARNER_RR=1` (Ray Reconstruction), keep `nvngx_dlssd.dll` in the same folder (`darner get-dlss` fetches it); note that `DARNER_RR=1` disables the title's reflection denoisers at startup, so any frame that falls back to DLSS Super Resolution has undenoised reflections. |
| FSR | `DARNER_FSR_PATH`, else `fsr\` beside `darner.exe` | Run `darner get-fsr` (it fetches AMD's files), or copy an `fsr\` folder you already have to `target\release\fsr\`, or set `DARNER_FSR_PATH` to it. With neither, FSR is unavailable. |
| SDL3 (pads, optional) | `DARNER_SDL_PATH`'s folder, else `SDL3.dll` beside `darner.exe` | Not in the release exe. If you want it (Switch Pro, 8BitDo and generic pads), take `SDL3.dll` from an official SDL 3.4.x or newer Windows x64 release, as in [controls-and-input.md §3](docs/controls-and-input.md#3-other-controllers-via-sdl3-switch-pro-8bitdo-generic-bluetoothusb-pads). Put it in `target\release\`, or set `DARNER_SDL_PATH` to its folder. A DualSense read through SDL gets no adaptive triggers or light bar effects. Without it, darner's own backend reads XInput pads and DualSense / DualShock 4 pads over HID. By default it reads the PlayStation pads only while no XInput pad is connected. `DARNER_DUALSENSE=1` reads both kinds, and `DARNER_DUALSENSE=0` reads no PlayStation pad. |

`darner.exe` links the Visual C++ runtime dynamically (it imports `MSVCP140.dll` and `VCRUNTIME140.dll`). Copied to a PC without the [Visual C++ 2015-2022 x64 Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe), it will not start, so install that there first.

With no DLSS or FSR folder, nothing answers the title's upscaler and its own path runs; on NVIDIA with `series-s` that path can leave the 3D scene black (#81). Give darner the `dlss\` folder (or `DARNER_UPSCALER=dlss` with `DARNER_DLSS_PATH`) before reporting a black picture from a source build.

A launch from the repository root, in PowerShell:

```powershell
$env:DARNER_DLSS_PATH = 'C:\path\to\dlss'      # folder with nvngx_dlss.dll
$env:DARNER_UPSCALER  = 'dlss'
& .\target\release\darner.exe run "C:\path\to\game_scarlett_master.exe" --execute --console series-s
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for PR rules.

## Licence and credits

Visix Hustler, like Darner, is licensed under **GPL-3.0-or-later** (see [LICENSE](LICENSE)). Its sources and upstream projects are credited in [NOTICE.md](NOTICE.md), and everyone who has helped in [CREDITS.md](CREDITS.md).
