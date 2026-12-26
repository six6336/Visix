# Visix launcher and package

- `build.ps1` builds `Visix.exe` (and its tests) with the .NET Framework compiler that ships with Windows.
- `package.ps1` puts the package together in a folder and zips it. It wants everything committed, because the source
  goes into the package (`kaynak\visix-kaynak.zip`).
- `lang/` has the launcher's texts in ten languages. The names of the options come from the layer's own `locales/`.
- `settings.txt` is the list of the F10 menu's options, for "Detailed settings". A test of the layer fails when the
  two differ; with `VISIX_WRITE=1` set, `cargo test -p larp-hle the_launcher_has` writes the list anew.
- `package/visix.env` holds the layer's switches. `package/OKU-BENI.txt` (Turkish) and `package/README.txt` (English)
  are the guides for players.

The layer: `cargo build --release -p larp --locked`, with `.cargo/config.avx2.toml` copied to `.cargo/config.toml`
and `__PGO_PROFILE__` in it replaced by the full path of `pgo/merged.profdata`. Add
`"--remap-path-prefix=<your user folder>=user"` to `rustflags` there to keep your user name out of the program.

NVIDIA's DLLs are not in the package: their licence does not go with the GPL. The launcher takes them from NVIDIA's
own releases and checks each against a SHA-256 in `Launcher.cs`. MFG Unlocker is another project's file and not in the
package either; the launcher takes it from its author's release, only when the player asks. AMD's FidelityFX DLLs are
in the package, with their licence.

Visix Hustler (VisixNative before) is a second program with a repository of its own; `package.ps1 -NativeSource <its
source> -NativeProgram <its darner.exe>` puts it in the folder `VisixHustler` beside `bin`. Only where that folder is has
the window the choice between the two at its top. The one chosen is what the window shows, writes and starts. For Visix
Hustler the button first has `darner.exe native-ready <the game>` make `render.pack` and the pipelines, whose lines it
shows as progress. `render.pack` is made from the player's game and is never packed.
