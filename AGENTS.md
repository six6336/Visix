# AGENTS.md: rules for AI agents and contributors

This is **Visix** (https://github.com/six6336/Visix). It has two programs in one repository:

| Folder | What | Based on |
|---|---|---|
| `apps/larp`, `crates/`, `shaders/`, `locales/` | Visix: the compatibility layer (`larp.exe`) | larp |
| `hustler/` | Visix Hustler (`darner.exe`), a Cargo workspace of its own | Darner |
| `launcher/` | The launcher (C#), the package script, the players' guides | |

Read [README.md](README.md) first, then [launcher/README.md](launcher/README.md) or
[hustler/VISIXHUSTLER.md](hustler/VISIXHUSTLER.md) for the part you change.

## Where things are posted

- Issues and pull requests about this code belong in **this repository only**. Never report a problem of Visix or Visix
  Hustler to larp, LarpCeption, Darner, CoinTosser's Hustler or any other project it is based on: they do not support it.
- `CONTRIBUTING.md`, `docs/`, `hustler/AGENTS.md`, `hustler/CONTRIBUTING.md` and `hustler/docs/` came from those projects.
  Their technical notes mostly hold here; their addresses, issue numbers, milestones, branches and support channels do not.
- Post, push, tag or publish only when the person you work for asked for it. Search the existing issues before a new one.

## Never

- **Commit anything of the game**: its files, code, assets, dumps, keys, or what is made from it on a player's computer
  (`render.pack`, `render.pipelines`, `created-*.bin`, caches, saves). No links to copies of the game either.
- **Commit `.exe`, `.dll`, `.pdb` or `.zip` files**, or NVIDIA's, AMD's or Microsoft's runtimes. `build.ps1` and the launcher
  fetch those from their makers and check them. A changed address needs a new SHA-256 of a file you checked.
- **Remove a credit or a licence text.** Code taken from another project keeps its author's name in `CREDITS.md`, and is
  taken from its source, never from a built program. Everything here is GPL-3.0-or-later.
- **Lower the picture quality or the resolution to gain speed**, or change a player's saved settings without being asked.
- **Weaken the scoping of the pipeline blobs** by adapter, driver and PIX (`crates/larp-gpu/src/pipeline/blobs.rs`, and the
  same file in `hustler/crates/darner-gpu`).

## When you change something

- **Shaders and caches.** A change in `crates/larp-shader/`, `shaders/` or `crates/larp-gpu/src/shader_cache.rs` can make every
  player's shaders be prepared again, which takes long. Say so in the commit or pull request. A new module in
  `crates/larp-shader/src/` outside `emit/by_hash/` must be listed in `larp_shader::sources()`. The same goes for
  `hustler/crates/darner-shader`.
- **Other hardware.** Workarounds for AMD, or for Wine, stay behind `is_amd()` / `on_wine()`.
- **Texts.** The launcher and the menu are in ten languages: change all of `launcher/lang/*.txt` or `locales/*.json` together.
  The latter must stay valid JSON. Do not change the line endings of a file.
- **Options.** `launcher/settings.txt` lists the menu's options and a test compares the two;
  [launcher/README.md](launcher/README.md) says how to write it anew.
- **One subject per change**, with a test for a bug that was fixed where one is possible.

## Building and testing

[README.md](README.md) has the build, with `build.ps1` and by hand. Tests, without the game:

```powershell
cargo test --workspace          # Visix, from the root
cd hustler
cargo test --workspace          # Visix Hustler; again in hustler\native for the game's side
```

Say only what you did: which tests you ran, whether it was seen in the game, and on which graphics card. A number for speed
needs a measurement before and after, in the same place in the game.

Pushing to `main` or a tag that begins with `v` starts a GitHub build that also adds its programs to the release. Work goes to
`visix-vram`, and release tags are plain numbers such as `1.0.0`.
