# Visix launcher and package

- `build.ps1` builds `Visix.exe` (and its tests) with the .NET Framework compiler that ships with Windows.
- `package.ps1` puts the package together in a folder. The `build.ps1` in the root of the source calls it after it has
  built the programs. With `-Zip` it wants everything committed, because the source goes into the package
  (`kaynak\visix-kaynak.zip`).
- `lang/` has the launcher's texts in ten languages. The names of the options come from the layer's own `locales/`.
- `settings.txt` is the list of the F10 menu's options, for "Detailed settings". A test of the layer fails when the
  two differ; with `VISIX_WRITE=1` set, `cargo test -p larp-hle the_launcher_has` writes the list anew.
- `package/visix.env` holds the layer's switches. `package/OKU-BENI.txt` (Turkish) and `package/README.txt` (English)
  are the guides for players.

The root's `build.ps1` builds the layer with `.cargo/config.avx2.toml`; a `.cargo/config.toml` of your own is used in its
place.

NVIDIA's DLLs are not in the package: their licence does not go with the GPL. The launcher takes them from NVIDIA's
own releases and checks each against a SHA-256 in `Launcher.cs`. MFG Unlocker is another project's file and not in the
package either; the launcher takes it from its author's release, only when the player asks. DLSSG for SM86 (`bin\sm86`,
RTX 20 and 30) is the same kind of file. AMD's FidelityFX DLLs are
in the package, with their licence.

Visix Hustler (VisixNative before) is the second program; its source is in `hustler/` and it goes in the folder
`VisixHustler` beside `bin`. The window has the choice between the two at its top only where that folder is. The one
chosen is what the window shows, writes and starts. For Visix Hustler the button first has `darner.exe native-ready <the game>` make `render.pack` and the pipelines, whose lines it
shows as progress. `render.pack` is made from the player's game and is never packed.
