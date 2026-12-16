# Visix launcher and package

- `build.ps1` builds `Visix.exe` (and its tests) with the .NET Framework compiler that ships with Windows.
- `package.ps1` puts the package together in a folder and zips it.
- `package/visix.env` holds the layer's switches, `package/OKU-BENI.txt` the guide for players (Turkish).

The layer: `cargo build --release -p larp --locked`, with `.cargo/config.avx2.toml` copied to `.cargo/config.toml`
and `__PGO_PROFILE__` in it replaced by the full path of `pgo/merged.profdata`. `--remap-path-prefix` in `rustflags`
keeps the builder's user name out of the program.

NVIDIA's DLLs are not in the package: their licence does not go with the GPL. The launcher takes them from NVIDIA's
own releases and checks each against a SHA-256 in `Launcher.cs`. AMD's FidelityFX DLLs are in it, with their licence.
