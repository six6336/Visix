# Credits

Visix was made by six#0189 on Fluxer.

Visix is a modified version of LarpCeption, which is itself a fork of larp. It was made in December 2026 and is
licensed under GPL-3.0-or-later ([LICENSE](LICENSE)). It is not any of the projects below, and their authors do not
support it. Almost all of the work in it is theirs.

## What Visix is built on

- **LarpCeption** by **larpalpatin** (`github.com/larpalpatin/LarpCeption`), GPL-3.0-or-later: the direct base, by way of the copy of its
  version 2 that **codyrainy-bit** published with some ports of their own (11 and 12 December 2026).
- **larp** (CNF, and the community fork gamingwithhomie/larp), GPL-3.0-or-later.
- **VIctory** by Marvisak and contributors, GPL-3.0-or-later: what larp is a
  modified version of.
- **Darner** and contributors, GPL-3.0-or-later: DualSense, button prompts,
  `nv-profile`, HDR10, exposure, phone audio, the direct mouse camera and others.
- **XCL** by ivall and contributors, GPL-2.0-only: used by larp as a reference for
  behaviour.

## What was ported into Visix

Changes were ported, some of them rewritten, from these projects. The commit messages and the comments in the code say
what came from where.

- **Rain fix**: KetcappDev (Larp Universal Rain Fix, MIT), Enlil and kGierek, as in **Vodka** 0.8, with its pull request 4407. **Weather fix**: sov87.
- **Vodka**: lighting order, Ray Reconstruction, first-person field of view, shader skips, DLAA at the exact size,
  loader priority, 32 MB card heaps on small cards (off by default) and others. From its 0.8, with the work it carries:
  far street lights read from cube arrays (PandaChanMan), underwater light columns (larp-more-better #90), sun shadow
  tiles packed right (frizzynero, Whiskey), the local shadow body in each host wave (motixo, recompdev/tequila), plain
  files read straight into mip buffers (EmanuelErnesto, larp-more-better #219), and small memory slots kept out of use
  while a storage read writes them (v8816).
- **DelusionFix 2.0**: its Adaptive VRAM (tight holes, idle texture heaps given back, largest textures placed first;
  off by default).
- **larp-more-better** (lmb): texture heaps and compaction, tiled alias pool, mip read pool, record pool and others.
  From LARPing Man Bad 0.8.1 (GPL-3.0): the hair tile shadows (`apps/larp/src/hair.rs`), the frame pacing modes and the
  background frame rate (`crates/larp-gpu/src/frame.rs`), where the title reports achievements and the notice's sound
  (`crates/larp-hle/src/achievements.rs`), and the audio mixer kept at the title's priority.
- **Kelvaroq**: refused textures made again, spare card memory given back, slow pipelines first and others.
- **Suspect 2.3.0** (DKSus17/Suspect, GPL-3.0-or-later) and the work it carries: far trees and plants counted after both halves
  of a group (manupa14, larp-more-better #571), no speed for a thing just made (manupa14, #578), what a pixel that finishes
  early hands on in the lamp shadow filters (MaximiliumM, #683), the search for a type that finds nothing (tomk134's
  Polka), and the handle of no model (the Kelvaroq contributors, Kelvaroq-Resurrectum 0.4.0).
- **larpcity/larp**: its video memory pressure governor (off by default) and cheap refusals in the pager.
- **VCRR**: a waiting thread makes its own pipeline, earlier pools evicted, idle tiles given back
  sooner on a full card.
- **JHX**: late heap buffers refreshed in the same frame.
- **bandaid**: process and thread priorities, the title functions rewritten in Rust, the shader reverts, and the fix
  for a computed texture discarded just before it is read.
- **Ryuki V1** (YukiRyuu) and the work it credits (jaxe, Zelbrad/VIda-LARP): even frame pacing, the hold before a
  mip is dropped, the loop fold, the particle collision shader, and the deferred command lists (off by default; with
  **Vodka**'s fix that holds the objects a list names).
- **Golden Hour 0.6.0** (SenorFinn) and the work it carries: split fused multiply-adds, reverb overlap, shore terrain loads
  and photos copied again (larp-dilih, RicerBoy), fog tile bounds (larpcity #2998, geektechniquestudios), game saves
  written in the background (SASKOMANDO, after thanos-larp).
- **Reflection clarity** (off by default): sov87's larp-rt-ultra 2.0 presets, as cuddlyblanket/larp-frontier and dilih
  use them, written the way Gimzzy's `rt_raw` does.
- **Beer 0.13.2** (GPL-3.0-or-later): the shapes by which the programs of depth of field, the vignette and heat haze are
  found and left out (the F10 screen effect options); mesh pipelines made in play drawn with once on their worker
  (`crates/larp-gpu/src/pipeline/make/meshwarm.rs`), anisotropic texture filtering (`crates/larp-gpu/src/aniso.rs`) and the
  swap chain presenting from a queue of its own (`LARP_PRESENT_QUEUE`), the mouse on the right stick's key caps
  (`crates/larp-game/src/prompts.rs`) and the vehicle keys giving way while D-pad Down is held.
- **larpcity/larp** (GPL-3.0): the dark screen edges switch, which leaves the title's vignette at rest while it builds its
  screen effect values (`crates/larp-hle/src/screenfx.rs`).
- **Legend[FAC] (FiXaFAiL)** (https://github.com/fixafail/Legend, GPL-3.0): uploads that leave out the pages the card has
  already (`crates/larp-gpu/src/changed.rs`), one writer per shared table (`apps/larp/src/onewriter.rs`), shader code lent
  to the system (`crates/larp-gpu/src/pipeline/code.rs`), dropped buffer copies freed on their own thread, streamed
  geometry read in place, and the upper half of products in replacement shaders (`shaders/replace/high_product.hlsli`).
  Adapted here to this tree; the first three files keep their own headers.
- **GhostX, dilih, AMER**: single fixes and ideas.
- **CoinTosser's Hustler / LarpSandwich Native** (**MishuMocha**, `git.gtahub.st/LarpSandwich/LarpSandwich_Native`, GPL-3.0-or-later):
  1-pixel fine hair strands (`VS_HairStrandGeometry`) and distance-dependent near-hair blur removal
  (`PS_SingleDrawBlurLowMaskUpscale2x`) under DLSS in Visix Hustler (`hustler/crates/darner-shader/src/emit/bitcode/hair.rs`,
  `hustler/native/crates/darner-pc/src/render/hair.rs`).

Other projects and people are named in the code the base came with, beside what is theirs; among them MiniXS,
DelusionFix, SAS CNF LARP LAUNCHER, CuteBooty/victory-8gb and lobomfz/VIctory-xmem.

New in Visix: the launcher (`launcher/`), its package and translations, the logo, and the name in the menus and the
window's caption.

## Third-party components

| Component | Where | Licence |
|---|---|---|
| D3D12 Memory Allocator (AMD) | `crates/larp-gpu/d3d12ma` | `LICENSE.txt` and `NOTICES.txt` there |
| NVIDIA Image Scaling | `crates/larp-gpu/src/nis` | `LICENSE.txt` there |
| libdeflate | `third-party/libdeflate-1.27` | `COPYING` there |
| Opus | `crates/larp-hle/lib/opus.lib` | in the package, `lisanslar/opus.txt` |
| Direct3D 12 Agility SDK (Microsoft), `D3D12Core.dll` | only in the package, `VisixHustler/D3D12` (Visix uses it too, on Windows 10) | in the package, `VisixHustler/D3D12/microsoft-d3d12-license.txt` |
| AMD FidelityFX DLLs | only in the package, `bin/fsr` | in the package, `lisanslar/AMD-FidelityFX.md` |

Not part of Visix, and not in its source or package. The launcher downloads them from their owners' own pages when the
player asks for it:

- NVIDIA DLSS and Streamline DLLs, under NVIDIA's own licence.
- [MFG Unlocker](https://github.com/dashdogy/MFG-Unlocker) by DashyDoge, optional, for RTX 20 and 30 cards.
- [DLSSG for SM86](https://github.com/sdli1995/dlssg_for_sm86) 0.4.3-bugfix2 by sdli1995 (MIT), optional (the "Faster DLSS" button on
  RTX 20 and 30): not in the package, the launcher takes it from its author's release.
- [MFG Unlock](https://github.com/mavismmg/MFGAdaUnlock-RenoDx) 2.0.0 by mavismmg, optional (the "XeMFG" button), and with it
  Intel's XeSS frame generation and XeLL DLLs, under Intel's own licence. The same two DLLs come from
  [Intel's repository](https://github.com/intel/xess) for the "2x (Intel XeSS)" entry of the frame generation list.

## Contributors to larp

This list is the one in larp's own README ([docs/README-larp.md](docs/README-larp.md)), as it was when Visix was made.

Huge thanks to everyone whose PRs, debugging, DRED/RGD captures, and hardware testing made this fork possible:
- **Core Reviewers, GPU, Shaders, Memory & Stability:** `@vanya890`, `@ZerefDragnee1l`, `@Kal0s-design`, `@weidana678-star`, `@snakeed`, `@erdtreefaithful`, `@yyc160`, `@kadiratesdev`, `@ambrosia-works`, `@Lakanya`, `@smacket-dev`, `@prikhi`, `@SteamEngineAmur`, `@ExzoTikStyle`, `@unluckiestly`, `@mikakod`, `@az1111mb`, `@HolyRoses`, `@DriifterSelf`, `@Logan1h`, `@iws322112`, `@rtho782`, `@kirksw`, `@talfour`, `@Sans0001010`, `@owsware`, `@Bud-Open`, **Mitto** (`drawn-pipelines.txt` hot-PSO residency design).
- **AMD RDNA Debugging, Live-Quads Breakthrough & Community Forks:** `@Dyll-Dot`, `@Skilletz-ttv`, `@Spo7ty`, `@iceboerg00` (`larp-amd`), `@Bov3rs` (`larp-amd`), `@Zelbrad` (`VIda-LARP`), `@StormicK` (`larp-amd-linux`), `@MrStuffnStuff` ([`MrStuffnStuff/larp-amd-linux`](https://github.com/MrStuffnStuff/larp-amd-linux)).
- **Linux / SteamOS / Proton:** `@cadae`, `@r32601366`.
- **Controls, Input, Ultrawide, UI & Localisation:** `@greedtv92`, `@IndianStalker`, `@Kassadd`, `@860776819`, `@Logard0`, `@Lynat1k`, `@Wraithstalker90`, `@H-Bole`, `@Magn-coder`, `@SheppardX`, `@Omnicrash`, `@compl3xity1337`.
- **Fluxer Community Moderators:** **Xinsys** (`Xinsys#6772`) and **NotPecunia** (`9soqko#7988`).

## Site tables: all 64 ray-traced programs as host ray queries

Contributed by the `larp-site-tables-64` work (CNF Inevitable Build); the translator
machinery and the entries in `crates/larp-shader/src/emit/sites.rs`,
`crates/larp-shader/src/emit/sites/table.rs` and `crates/larp-shader/src/emit/rayquery.rs`.
The notes below are that contribution's own, kept as written.

- The constant-compare checks (`pointer_kind`, `Facts`) are ours. Its screen probes (0x9ac4b1d124bf5473): the next entry.
- The screen probes' walks as host ray queries (`CS_ScreenProbes_TraceRays_RayBinning_BVH_Mixed_ShaderBinning`,
  0x9ac4b1d124bf5473, three sites in `crates/larp-shader/src/emit/sites/table.rs`): after PlutoVamp/pluto-launcher
  (GPL-3.0), patch `33-rt-reflections-6d7f-and-9ac4.patch`, its table entry for that program; every offset, register,
  flag, mask and meaning checked against the program's own code and found right, and taken as it was. Corrected: its
  form, written for older machinery (pairs in place of groups, no lane-flags or scalar-candidate fields), and its
  comments, rewritten from the code. Its test and the comparison with f22a's matching walks are ours.
- The distant shadows' contact ray in `CS_RTDistantShadowTraceLeakPlugTemporalUpsample4X32_Tiled` (0xafeea48bbb9913ad,
  site 0 in `crates/larp-shader/src/emit/sites/table.rs`): after PlutoVamp/pluto-launcher (GPL-3.0), patch
  `37-rt-extra-sites-41d9-and-e8c9.patch`, its entry for that program; checked against the program and corrected where
  it was wrong (the ray's direction, which the walk keeps in scalars, and the accept-first flag). The program's other
  two sites, the other three distant-shadow programs, and the scalar ray elements and wave-stack outputs they needed
  (`emit/sites.rs`, `emit/rayquery.rs`) are ours.
- The ray-binning V-buffer's walks as host ray queries (`CS_RaytraceVBuffer_RayBinning_ShaderBinning_Mixed`,
  0x41d9434155880e8a, in `crates/larp-shader/src/emit/sites/table.rs`): after PlutoVamp/pluto-launcher (GPL-3.0), patch
  `37-rt-extra-sites-41d9-and-e8c9.patch`, its entry for that program's first two walks (their entries, exits, node
  tests, rays, view, roots, mask register, outputs, decisions and loads); checked against the program and corrected
  where it was wrong: the walks were taken as opaque (their alpha tests not run; they now run as 6d7f's do, under the
  console's own opacity test), the bodies' first instructions, the candidates' missing barycentrics, and the bottom
  structure's header +60 and the triangle's order byte, listed as the order byte and a base. Its third walk (the third
  view's, whose body keeps the nearest front face) is ours.

## Card memory reservation, barriers, DLSS stabiliser and GI Ultra (December 2026)

- `LARP_VRAM_RESERVE` (`crates/larp-gpu/src/cardmem.rs`): larpcity/larp 76fd0edd (GPL-3.0).
- One barrier group for the texture transitions of a title barrier call (`title_transitions`, `crates/larp-gpu/src/barriers.rs`):
  after yotikz c665af6 (GPL-3.0); the runs that keep a texture named twice in order are ours.
- `LARP_DLSS_STABILISE` (`crates/larp-gpu/src/stabilise.rs`, `stabilise.hlsl`, `ring.rs`): larpcity/larp cf241908 (#675), from
  Clancy 34b4b6b95 (GPL-3.0).
- `LARP_GI_ULTRA_REFLECT_FIX`: zeldapkmn/larp-RT 60d5d4a16, by way of RicerBoy/DropItLikeItsHot 3cce948 and Legend 1d9684a
  (GPL-3.0-or-later). `LARP_RT_Q3_NAN_GUARD` (`crates/larp-hle/src/q3_guard.rs`) and the splits in `indirect.rs`: Legend 1d9684a and
  1fcedc3 (fixafail, GPL-3.0-or-later), after sov87's Ultra RT 2.0. `LARP_GI_ULTRA_PROBE_FIX`
  (`crates/larp-shader/src/emit/by_hash/gi_ultra_probes.rs`): Legend[FAC] (FiXaFAiL) c85b4d8, https://github.com/fixafail/Legend.

## Eight fixes from Vodka 0.9.0 and Vilocity (22 December 2026)

- From **Vodka** 0.9.0 (skuzadev, GPL-3.0-or-later): the local ray-traced shadows' nine samples averaged (951bb66, after
  @Zedjones); `LARP_WINDOW_FENCE` (ae22008, @BUZZARDGTA, the barrier's design by @Obuk0); the hair colour tables read at the
  recording (`crates/larp-gpu/src/hairtables.rs`, 31c12b6 and 2d2073b, @sanleesam, @pedrovl97-netizen, @fromthemoonx,
  @1tsethan); `LARP_LIGHTING_A1_SYNC` (a3d61e3, @iPixzl, @ZakME).
- From **Vilocity** (Voidopcode, GPL-3.0-or-later): the title's upscaler masks (`apps/larp/src/upscaler_masks.rs`, 1d92b50c)
  and DLSS's bias mask from them (`crates/larp-gpu/src/dlss/`, a29dc515); a whole texture kept in place of one with pieces
  missing (eeaa45fe); holes in the texture heaps not counted as free on cards under 16 GB (5b2118a4); DLSS's jitter count
  rounded up (4896cdb9).
- The way they sit in this source (the thin recorder's copy with its rows, the masks' part apart from Ray Reconstruction) is ours.

## Kept textures, small processor savings, reflections and water (22 December 2026)

- `LARP_KEPT_AGAIN` (`crates/larp-gpu/src/keptagain.rs`): dilih/larp-dilih #61 (GPL-3.0-or-later).
- `LARP_KEPT_RAM_MB` (`crates/larp-gpu/src/mips/ram.rs`): JonathanMXO/Vespera 1.2.1 (GPL-3.0-or-later). Its counterpart for
  geometry is not here: this source reaches streamed geometry through standing views that never ask for a parked piece again.
- Small processor savings from **LarpCity** (larpcity/larp, vanya890, GPL-3.0): c3208d14, b8703711 with 34c4de4d, ec54dc1e,
  a14db0e1, 9a19ae4c, 49a3c743, a215cb74, 582ab3f6, 44045d79, 8fa73d35, 549ef71a, eb62e889 whole; 5e081e50 and d1f425d1 in
  part. In `draw.rs` the check that a write changes the constants, and in `rt.rs` the refit notes, are this source's own.
- `full_reflections` (`apps/larp/src/full_reflections.rs`) and the reflections' two tile lists (`reflection_tiles`,
  `apps/larp/src/hooks.rs`): **Vodka** 0.9.0 (skuzadev, GPL-3.0-or-later), f00685b for the second, with @HabibX34 and
  @man4red; the quality table's switches were found by Beer, by way of larp-more-better and @freyandere.
- `LARP_RR_WATER` (`crates/larp-gpu/src/rr/water.rs`, `rr/convert.rs`): Vodka 0.9.0 (a7faaf5, f00685b), after
  larp-more-better's water guide. How a list is told to be a graphics list is ours: both host queues here are direct ones.

- A mirror's filter weights handed to the part of the split lighting that resolves it (`apps/larp/src/subrender.rs`):
  **Vodka** (skuzadev, GPL-3.0-or-later), 7fc1ea0, its #3543 by @CHampppppppp.

## Light probes of GI Ultra and the sun in mirrors (23 December 2026)

- `LARP_GI_ULTRA_LIGHT_PROBE_FIX` (`crates/larp-shader/src/emit/by_hash/gi_ultra_light_probes.rs`), the mirror's flags beside its
  weights (`apps/larp/src/subrender.rs`; the weights are Vodka's 7fc1ea0) and the launcher's saves, advice and defaults are ours.

## A card that is always busy, and memory (23 December 2026)

- The wait before a game tick that keeps the card's next frame ready (`crates/larp-gpu/src/leadpace.rs`), the comparison of two
  ways by turns in one run (`LARP_AB`, `crates/larp-gpu/src/abab.rs`), the target memory of ray tracing in heaps of its own
  (`crates/larp-gpu/src/pieces.rs`) and the copies of objects no longer drawn given back (`LARP_COPIES_EVICT`) are ours.
- `LARP_POOL_CLEARABLE`: pool textures the card can clear at once, after larp-more-better's promoted clears (LARPing Man Bad
  0.8.1, GPL-3.0-or-later).
- The title's own five recording threads and with them its asynchronous compute (`LARP_SUBRENDER_WORKERS=5`): CNF Inevitable
  1.0.9 (GPL-3.0-or-later). Off here: measured slower on a card this size.
- `LARP_FMA_SPLIT` for the tiled shadow programs alone is ours.
- The copies of small title buffers made no larger than they are (`LARP_TIGHT_COPIES`, `crates/larp-gpu/src/shadow.rs`), from
  what a buffer was measured to take on the card, are ours.
- The title's small streaming categories keep their own budget when the pool is lowered (`category_budget`,
  `crates/larp-gpu/src/pager.rs`): **larp-dilih** #3895 by Akspro2006 (GPL-3.0-or-later).
- Level sets answered from a finer texture on the card (`LARP_KEPT_FINER`), the kept textures' ceiling that follows the card's
  room (`LARP_KEPT_ROOM`) and the parking ring's thread and give-back (`crates/larp-gpu/src/mips/ram.rs`) are ours.

## Root constant buffers for tables and constants (23 December 2026)

- `LARP_TABLE_CBV` and `LARP_PROMO_CBV` (`crates/larp-shader/src/emit/lower/cbv.rs`, `crates/larp-gpu/src/draw.rs`):
  **larp-more-better** 0.8.1 (GPL-3.0-or-later), its flat table and promoted constant buffer reads, with its budgets and the two
  programs it leaves out. How the host binds them (the lists on 256 bytes, copies with zeros after a view that ends early, the
  translation without them where a root signature has no room) is this source's own.

## Mesh programs in one wave (23 December 2026)

- `LARP_MESH_FOLD` (`crates/larp-shader/src/emit/bitcode/mesh_fold.rs`): **larp-more-better** (LARPing Man Bad 0.8.1,
  GPL-3.0-or-later), its mesh thread group fold with the passes counted from the meshlet and the shared reads made once. The
  check of the folded module, with the program kept as it was where it fails, and the test on a device are ours.

## Stability (25 December 2026)

- Zeros at a discard only for textures the title made a target or gave a clear value (`LARP_DISCARD_ZERO`,
  `crates/larp-gpu/src/barriers/discard_zero.rs`): **Beer** 0.15.0 (GPL-3.0-or-later).
- Memory priorities that leave alone what Windows ranks itself, and heaps ranked by size
  (`crates/larp-gpu/src/residency.rs`): **Darner** (5cc16033, 67f13888, f53993eb, GPL-3.0-or-later).
- The guard of the list of visible objects (`apps/larp/src/instance_list.rs`): **VODKA** by skuza, pull request 96 by
  grosterr on the guard by sanleesam, by way of Darner 3a2e403d (GPL-3.0-or-later).
- Scripts that read a list or call an object that is not there (`crates/larp-loader/src/script_null.rs`): **LarpSandwich
  Native** 0.1.8 by MishuMocha, after Vodka 0.8.1 and Darner (GPL-3.0-or-later).
- The job workers' look before they sleep (`apps/larp/src/joblook.rs`, off): **Hustler** by way of Darner (GPL-3.0-or-later).
- Five processor changes (27 December 2026): the idle priority of Direct3D's background compile threads
  (`crates/larp-gpu/src/bgidle.rs`) is **Darner**'s (GPL-3.0-or-later) by way of Visix Hustler, and **Beer** (0.15.6) does the
  same; the number and mix of the descriptor records' counters are **Vodka**'s by way of Darner (GPL-3.0-or-later); the cache
  hints for the ray tracing object list (`apps/larp/src/rage_opt/rt_collector.rs`, off) are **larp-more-better** v0.6.3's
  (GPL-3.0-or-later); the idea of job workers that wake each other is **SHI8**'s (AGPL-3.0; the code in
  `apps/larp/src/jobwake.rs` is Visix's own, none of SHI8's is used). The keyboard is asked about only after input: Visix's own.
- A mission script's clean-up and a search among entities without their data (`crates/larp-loader/src/script_guard.rs`):
  **VODKA** 0.9.1 by skuza, the search's answer from LinkoArts, the interpreter's frame from clancy-larp by ka1qux; taken
  from **Darner** cf5cbd06 (all GPL-3.0-or-later).
- A frame pool asked before it is set up (`crates/larp-recomp/src/alloc.rs` `wait_for_pool`): **Darner** be5baf79
  (GPL-3.0-or-later).
- The bytes past a written typed view (`crates/larp-gpu/src/descriptor/host.rs` `WRITE_SLACK`): the fault is
  NotGomenesai's find (**Darner** b11a3e68), the fog's list that needs some of them **LarpCity**'s (GPL-3.0-or-later).
- Ray-traced local shadows change at the next start: Tempo's find, by way of **Fidelity** 89c5d25 and Darner d8968adf.

## Picture (25 December 2026)

- Glass seen from under water (`apps/larp/src/water_glass.rs`): Coroq by way of **Victory Fidelity** b3f64ff
  (GPL-3.0-or-later).
- Hair and terrain quality as options (`crates/larp-game/src/settings.rs`): **Victory Fidelity** 47f6c7d, after VIctory-Hydra
  and OverkillLabs3's list (GPL-3.0-or-later).
- Containers' colours and the light probes' budget in reflections (`crates/larp-gpu/src/pipeline/host.rs` `ended_entries`,
  `crates/larp-gpu/src/probes.rs`): **ZakME** bc2a7e1 (GPL-3.0-or-later).
- Ray traced bodies whose update finds no structure (`crates/larp-gpu/src/rt.rs` `rebuilds_an_update`): **r3d**'s fork of
  LarpSandwich, 7de117b (GPL-3.0-or-later). The check of the size its place was found for is ours.

## Controls (25 December 2026)

- The trigger motors of Xbox pads (`crates/larp-hle/src/impulse.rs`, `impulse/wheels.rs`): the feedback, its values, the
  script functions and the tyres' layout are **ImpulseTriggersVI** by **okone1995** (GPL-3.0-or-later), the tyres after
  DriveLab (MIT); taken from **Darner** (e75583b, GPL-3.0-or-later), as is the hook of the script update
  (`crates/larp-hle/src/scripthook.rs`).
- The Visix Menu entry of the game's pause menu (`crates/larp-hle/src/pausemenu.rs`): **Meritline** by **SumoNoir**
  (iamdopamine, `github.com/iamdopamine/Meritline`, MIT, Copyright (c) 2026 SumoNoir) found the menu's code, how its
  Settings row is copied and how a confirm on the copy is seen; by way of **Darner** and **Hustler** (GPL-3.0-or-later).
- The Darner controls profile, the mouse wheel, quick throw and shoulder as the game's own actions
  (`crates/larp-hle/src/gameactions.rs`, `gameinput/mouse.rs`): **Darner** and its native build (GPL-3.0-or-later).
- Standing back when TrueKeys is in the game's folder, and by which files it is known (`truekeys_active` in
  `gameinput/mouse.rs`): **Beer** (GPL-3.0-or-later). Nothing of TrueKeys itself is in Visix.
- Several keys for each control (`MoreKeys` in `gameinput/mouse.rs`): **Beer** 0.15.1 (GPL-3.0-or-later).
- The photo studio's pictures saved as PNG files (`crates/larp-gpu/src/screenshot.rs`, `take_screenshot` in
  `crates/larp-hle/src/modules/display.rs`): **Darner** (GPL-3.0-or-later).

## Frame clock (25 December 2026)

- The game's speed under a frame-rate cap (`crates/larp-gpu/src/frame.rs`): that the title's interval does not follow its
  cap, and the clock made from the cap, are **LarpCity**'s (`set_cap`), by way of **Fidelity** (3106fa0) and **Darner**
  (cd43d633); that no frame is made up after a late one is **Vodka**'s, there from recompdev/tequila (all
  GPL-3.0-or-later). Written anew for Visix's pacing modes.

## 1.0.5 (27 December 2026)

From **Beer** 0.15.5 by **Beer-XOF** (`git.gtahub.st/Beer-XOF/Beer`, GPL-3.0-or-later; itself of Larp More Better and
larp-frontier by CuddlyBlanket, its origins are in its `licenses/SOURCE-ORIGINS.txt`), changed for Visix:

- A lamp's finished shadow map cleared a second time before its light was read (`crates/larp-gpu/src/local_shadow.rs`).
- "Couldn't save" at high frame rates: a save's time in milliseconds, not frames (`apps/larp/src/buffer_deadline.rs`).
- The phone no longer makes the scene jump in brightness (`phone_exposure.rs` in `apps/larp` and `crates/larp-game`).
- Finer lamp shadows (`apps/larp/src/lamp_shadows.rs`), in Beer after a community change to the game's lamp shadows.
- Screens taller than 16:9, such as 16:10 (`crates/larp-wide`, `apps/larp/src/wide.rs`, with its parts of
  `hud_layout.rs`, `planes.rs`, `mapmouse.rs` and `copyback.rs`); Beer names it adapted GPL-3.0-or-later code.
- Steady indirect light while the camera moves (`shaders/steady/34fb51b8a0312e82.compute.hlsl`).

From **Darner** (GPL-3.0-or-later):

- Ray Reconstruction gets at least 32 places within a pixel and is never asked to find the exposure by itself
  (`crates/larp-gpu/src/dlss.rs`): **ntsthay**, 18278a68 and c8de3735.
- Intel XeSS frame generation in the launcher: suggested and first tried by **AlnairMuridae**. The code behind it was in
  Visix already (`crates/larp-gpu/src/xefg.rs`, from MrEikka/jaxe, GPL-3.0).
- Visix Hustler moved to Darner v2026.12.26.01. New in it, by TrustNo1 (trustno1-coder) and with work of **ntsthay**,
  **tikD1337**, **CarpetHead**, **vimm**, **iWhacko**, **XBytez32**, **Voryn**, **OZeT**, **LooN** and **LazyRedCat**.
  Everybody else is named in `VisixHustler\NOTICE.md` and `CREDITS.md`.

From **tequila** by **Ememas07** (`Ememas07/tequila`, GPL-3.0), adapted for Visix Hustler:

- Ray-tracing field memory allocated atomically and released-before-allocation file textures not kept at zero bytes (`render/field.rs`, `render/files.rs`): **Fidelity** by **808squigg** (GPL-3.0-or-later), via Ememas07/tequila (`0eb78745`, `b89a9110`).
- Moving objects (cars, people) entering ray-traced reflections from 1 degree at every quality (`engine/far_objects.rs`): **Ememas07/tequila** (`35d7f501`, GPL-3.0).
- Compacting nearly empty buffer heaps when card memory is tight (`render/space/together.rs`, `space.rs`, `mapper.rs`, `recorder.rs`, `submit.rs`, `hooks.rs`): **Ememas07/tequila** (`df9a9679`, `547263fb`, GPL-3.0).
- Prioritizing CPU-written textures and waiting by write generation (`render/files.rs`, `render/files_card.rs`, `render/views.rs`): **Ememas07/tequila** (`22bb70ff`, GPL-3.0).
- CPU overhead and renderer fixes (`render/views.rs`, `render/transfer.rs`, `render/mapper.rs`, `render/submit.rs`, `render/ahead.rs`, `engine/order.rs`, `render/buffers.rs`, `render/cached.rs`, `render/pipelines.rs`, `render/programs.rs`, `render/files_card.rs`, `render/layouts.rs`, `render/plan.rs`, `render/rootsig.rs`, `render/recorder.rs`): **albiiced**, via **Ememas07/tequila** (GPL-3.0; `d0448716`, `e18fc122`, `a918dc47`, `a5e5d735`, `285ab85c`, `2254125e`, `8f385f41`, `98dfd09e`, `53b15389`, `502d4d69`, `2afe86d0`, `69a44035`, `4d54fe01`, `8fce2cc7`).

From **Tequila** 0.7.2 by **Xmarc** (`github.com/recompdev/tequila`, GPL-3.0-or-later) via **LarpSandwich Native** by **MishuMocha** (`git.gtahub.st/MochaMishu/LarpSandwich_Native`, commit `5d2f2d6a`, GPL-3.0-or-later), adapted for Visix Hustler:

- Trimming unused mesh-shader outputs on NVIDIA (`render/meshtrim.rs`, `render/pipelines.rs`, `render/card.rs`).
- Skipping CPU readback copies for GPU-written row-major textures whose address the title never requested (`render/asked.rs`, `render/resources.rs`, `render/textures.rs`, `render/transfer.rs`, `render/views.rs`, `render/hooks.rs`).
- Native engine CPU optimizations (`engine/futex.rs`, `engine/joinwake.rs`, `engine/spins.rs`, `engine/hotspots.rs`, `darner-game/src/hooks.rs`): user-space futex worker sleep/wake, task-graph join worker pre-wake, TTAS spinlock and MPMC queue-pop pause, and hot CAS-to-`LOCK ADD`/`XADD`, AVX2 sparse scan, and div-by-4 patches (originally after **larp-more-better** v0.6.3, GPL-3.0-or-later).
- Exposure sum UAV memory barrier (`render/recorder.rs`, `EXPOSURE_SUMS`) and 60 fps pre-world loading screen cap (`render/pace.rs`).
- From **VODKA Continued** (`git.gtahub.st/ClemEsBot1/vodka-continued`, PR #634, GPL-3.0-or-later), patch and tests by **awwab12** via **Shorty**: stop streamed textures looping endlessly between heaps when free stretches in other heaps are too fragmented (`render/files_card.rs`).
- From **SlopFactory** (`git.gtahub.st/slopfactory/slopfactory`, v0.1.1, `74dad36`, GPL-3.0-or-later): opt-in `stays_as_compiled` (`D3D12_BACKGROUND_PROCESSING_MODE_DISABLE_BACKGROUND_WORK`) to disable driver background shader recompilation during play (`render/driver.rs`, `render/start.rs`), and opt-in mesh-to-vertex rendering (`render/corners.rs`, `shaders/corners_arguments.hlsl`, `pack.rs` form 4, `pipelines.rs`, `programs.rs`, `recorder.rs`, `submit.rs`).

## 1.0.6 – 1.0.7 (29–30 December 2026)

From **tequila** by **Ememas07** (`Ememas07/tequila`, commits `2e1260be` and `ecb045d3`, GPL-3.0-or-later; itself after Tequila's `coldtargets.rs`), adapted for Visix Hustler (enabled by default in 1.0.7, opt-out via `DARNER_PC_RENDER_REST=0`):

- Evicting resting render-target pool textures whose pages have been overwritten when card memory is short (`card::short` / `card::tight`), keeping textures that came back until card memory is nearly exhausted, and deferring depth-texture UAV twin creation until shaders actually write them (`render/rest.rs`, `render/textures.rs`, `render/views.rs`, `render/layouts.rs`, `render/recorder.rs`, `render/transfer.rs`, `render/card.rs`, `system/memory.rs`).

From **SlopFactory** (`git.gtahub.st/slopfactory/slopfactory`, v0.1.1, `74dad36`, GPL-3.0-or-later), adapted for Visix Hustler (enabled by default on NVIDIA in 1.0.7, opt-out via `DARNER_PC_RENDER_VERTEX=0`):

- Pure-Rust port of `mesh2vertex.py` operating directly on `darner-shader`'s SSA `bitcode::Module` (`hustler/crates/darner-shader/src/emit/bitcode/mesh_vertex.rs`), packed as deduplicated form 4 (`VERTICES`) entries in `render.pack` (`hustler/crates/darner-pack/src/lib.rs`, NVIDIA pack version 9) and precompiled/rendered via a 64 MiB index ring (`render/corners.rs`, `render/programs.rs`, `render/prepare.rs`, `render/recorder.rs`).

## The PS5 Pro preset

The "PS5 Pro (by feroz)" graphics preset, in the launcher and in the F10 menu, has the values of the
PS5 Pro preset made by **feroz**. Its settings file was for LMB 0.8.1; every value that has a
counterpart in Visix was taken over.

## The trainer (26 December 2026)

- F10 > Trainer (`crates/larp-hle/src/trainer.rs` and `trainer/`, `settings/trainer.rs`): **Darner**'s (GPL-3.0-or-later),
  by way of **Visix Hustler**, after **worldsmith by worldsmithh** and the worldsmith contributors, WorldSmithTrainerVI,
  `git.gtahub.st/WorldSmith/WorldSmithTrainerVI` (GPL-3.0-or-later): its options, the script functions each one calls with
  their arguments, flags and values, and the script-function hashes it names. Its attribution notice, kept as its section
  7(b) additional term asks:

  > worldsmith (this menu, its features, its loader, its installer scripts, and the addresses, signatures and methods worked out for it) is by **worldsmithh and the worldsmith contributors** (<https://git.gtahub.st/WorldSmith/WorldSmithTrainerVI>). Banner, logo and menu theme art by **Cavs**. Licence: GPL-3.0-or-later. Code and facts it takes from other projects keep their own credits and licences, named in the code and in the README.
  >
  > Additional term (GPL-3.0 section 7(b): preservation of author attributions): every copy, fork, port, translation, adaptation or other work that takes code, addresses, signatures, methods or texts from this source must keep this notice and must visibly credit **"worldsmith by worldsmithh"** (and **Cavs** where the art is used) in its documentation and in its about / credits text, including any in-game credits screen.

  No art of it is used. The script-function hashes come, by its own data file, from the **VISE** project's published list
  for build 1.0.2.1.
- The trainer's weapon list (`trainer/weapons.rs`): names, ids and classes from the `names.json` catalogue of **Menyoo DX12**
  by **joeplenty** (`github.com/joeplenty/menyoo-dx12`, MIT, Copyright (c) 2026 joeplenty); no Menyoo code is included.
- The debug camera noclip and the free camera use (`trainer/devcam.rs`) and Hide HUD (`crates/larp-gpu/src/hudless.rs`):
  **Darner** (GPL-3.0-or-later).

## Visix Hustler (26 December 2026)

The package's second program is not made from Visix. It is a variation of **Darner** by TrustNo1 and its contributors
(`git.gtahub.st/TrustNo1/Darner`, version v2026.12.26.01, 152ae6a2), whose version of this kind is built on **Hustler** by **CoinTosser**
(`git.gtahub.st/skodar/CoinTosser`); both GPL-3.0-or-later. The renderer, the menu and the counter are theirs; the logo,
the colours and the changes listed in `VisixHustler\VISIXHUSTLER.md` are Visix's. It also has work of **r3d** and
**Coroq** by way of **Victory Fidelity**, of **LARPing Man Bad**, of **Suspect** 2.3.0 (DKSus17) and those it credits, and of **Vodka** by skuza with the many people named in
`VisixHustler\NOTICE.md`, `CREDITS.md` and `THIRD-PARTY-NOTICES.md`. Thank you all.
