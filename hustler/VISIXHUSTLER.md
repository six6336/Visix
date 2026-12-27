# Visix Hustler

(Called VisixNative until 26 December 2026.)

A variation of Darner's native version, which is built on CoinTosser's Hustler: the game runs as a Windows program with a Direct3D 12 renderer of its own, and none of the console's
commands are translated. The base is Darner v2026.12.26.01 (`152ae6a2`, 2026-12-26). What is ours:

| what | where | off with |
|---|---|---|
| Without Reverse ReBAR, textures of the files can still go to the PC's memory while the game has more of the card than Windows gives it. **Off unless asked for:** the first session in which it moved anything ended with the card lost; its part in that is not known | `render/limit.rs` | `DARNER_RRB_OVER=1` turns it on |
| A structure for rays whose build could not be made is not used with what it held before, and one whose memory is dealt out again, though nobody said it had ended, is struck out at once | `render/rays.rs`, `render/structures.rs` | |
| Up to 384 MiB of textures nobody shows stay on a card that is nearly full, as long as 256 MiB are free. On a card of 8 GB none stayed | `render/files.rs` | `DARNER_KEPT_FLOOR_MB=0` |
| A buffer's memory that is let go, taken again and let go once more within a few frames is not given to others while the card may still read it (Hustler V1) | `render/space.rs` | |
| Some of the engine's dispatches run beside the drawing (Hustler V1). **Off unless asked for:** Darner's own additions to the renderer were not made with it in mind | `engine/beside.rs`, `engine/order.rs` | `DARNER_PC_BESIDE=best` turns it on |
| A child entity that is gone is passed over in place of a crash (Visix) | `engine/small_fixes.rs` | `DARNER_CHILD_GUARD=0` |
| Glass seen from under water shows what is behind it (Coroq, Victory Fidelity) | `engine/small_fixes.rs` | `DARNER_WATER_GLASS=0` |
| Hair is in the sun's own shadows at the lowest quality of other lights' shadows too (LARPing Man Bad) | `engine/small_fixes.rs` | `DARNER_HAIR_SUN_SHADOWS=0` |
| Far trees and plants: the two halves of a group wait for each other before the plants kept are counted; up to 16 of a batch were gone for a frame (manupa14, larp-more-better 571, by way of Suspect 2.3.0). Not yet seen in the game | `darner-shader/src/emit/by_hash/code.rs`; `render.pack` version 7 on (8 is Darner's own next, for its light on leaves and its reflections) | |
| A thing just made has no speed, so the sun's ray traced shadows of still things show no dots (manupa14, larp-more-better 578, by way of Suspect) | `engine/small_fixes.rs` | `DARNER_FIRST_SPEED=0` |
| A search for a type that finds nothing, and the handle of no model, are answered in place of a crash (tomk134's Polka; the Kelvaroq contributors; both by way of Suspect) | `engine/small_fixes.rs` | `DARNER_KIND_LOOKUP_GUARD=0`, `DARNER_MODEL_NONE_GUARD=0` |
| The filters of lamps' shadows: a pixel that finishes early hands its neighbours its value (MaximiliumM, larp-more-better 683, by way of Suspect) | `shaders/replace/b1eb…`, `c078…` | |
| A game that stands still says in the log which recording jobs wait, and for what (Hustler V1) | `system/ending.rs` | |
| The three programs that sort, shrink and apply projected decals (stains, blood, dirt) are ours again, not the translated ones. The card was found standing for good in the first of them (`1f1fbd86759b3da2`) each time the upscaler's mode had been changed in play, and a pixel whose position is no number no longer takes the decals from its whole 8 by 8 tile. Seen in the game: the squares on the player are gone, and the mode can be changed in play. Darner has since mended its own way of making them; these stay, for they have been tried | `darner-pack/src/ours.rs`, `shaders/replace` | |
| The noise of the pixels that get a reflection's ray takes the whole number of the frame: no standing grain on half-rough floors (Bionov, larp-more-better 552, by way of CoinTosser's Hustler). Not yet seen in the game | `shaders/replace/f0c91b4d2578f5bf` | |
| `darner native-ready <the game>` makes everything a first start makes, without a window, for the launcher | `native.rs` | |
| A tile's lights with a shadow past the sixteenth are traced as its dimmest are, in place of black boxes on the ground (r3d, by way of Victory Fidelity). Not yet seen in the game | `darner-shader/src/emit/by_hash.rs` (`UNCOUNTED`) | |
| With that rule on, what is over the card's limit goes to the PC's memory with 768 MiB of it free, not 2 GiB, and the log says how often there was none | `render/limit.rs` | |
| The budgets for textures and models (Darner's) grow only while the card is not near its limit, whatever else may go beside it | `render/mod.rs` | |
| The menu (F1 or F10) and the counter (F3 or F9) have Visix's logo, name and colours; the entry in the game's pause menu is "Visix Menu". Screenshots for the pictures folder go to `Pictures\Visix` | `panels/`, `locales/` | |
| The launcher's detailed settings have this menu's rows: a test writes their list, `launcher/hustler-settings.txt` | `panels/f1/launcher_list.rs` | |
| The renderer's tests take the fast card of a laptop, not the processor's | `render/testgpu.rs` | |
| Ray-tracing field memory is backed all-or-nothing so a mid-allocation failure leaves no orphaned heaps, and file textures released before card allocation are not kept cached at zero bytes (Fidelity / 808squigg, via Ememas07/tequila) | `render/field.rs`, `render/files.rs` | |
| Cars and people enter ray-traced reflections from 1 degree of apparent size (~150 m for a car) at every ray-tracing structure quality instead of 2 / 1.5 degrees (Ememas07/tequila). Not yet measured in the game | `engine/far_objects.rs` | `DARNER_RT_FAR_OBJECTS=0` |
| Nearly empty buffer heaps can be compacted into fuller heaps when card memory is short, at frame end while no list is open and waiting at most 100 ms for the card (Ememas07/tequila). **Off unless asked for** until measured in play | `render/space/together.rs`, `space.rs`, `mapper.rs`, `recorder.rs`, `submit.rs`, `hooks.rs` | `DARNER_PC_RENDER_SPACE_TOGETHER=1` turns it on |
| CPU-written textures go ahead of loaded ones and draws wait only for the write generation present when they arrived (Ememas07/tequila). Not yet measured in the game | `render/files.rs`, `render/files_card.rs`, `render/views.rs` | |
| Renderer CPU workload reductions and races fixed from albiiced via Ememas07/tequila (not yet measured in the game): `became_ours` turn guard (`render/views.rs`), unlocked large uploads & bulk row copy (`render/transfer.rs`), per-queue mapper wait reuse & single-row fast path (`render/mapper.rs`, `submit.rs`), async `drawn.bin` writer thread (`render/ahead.rs`), 1.5 ms job advance threshold for 5 workers & FIFO head fast path (`engine/order.rs`), arena unlock written-part narrowing (`render/buffers.rs`), 2 KiB retry spans & padded counters (`render/cached.rs`), waited-pipeline prioritization & lock-free signature counts (`render/pipelines.rs`, `programs.rs`), cached texture allocation size queries (`render/files_card.rs`), inline layouts & adjacent texture barrier compaction (`render/layouts.rs`), skip unchanged shift/stride/table writes & copy texture views once (`render/views.rs`), precomputed table ranges, vertex buffer span diffing & scissor pass cache (`render/plan.rs`, `rootsig.rs`, `recorder.rs`), root constant span diffing & frame-local table/spill upload reuse (`render/recorder.rs`), single-table inline view-run reuse & short-run endpoint hints (`render/plan.rs`, `rootsig.rs`, `recorder.rs`) | `render/views.rs`, `render/transfer.rs`, `render/mapper.rs`, `render/submit.rs`, `render/ahead.rs`, `engine/order.rs`, `render/buffers.rs`, `render/cached.rs`, `render/pipelines.rs`, `render/programs.rs`, `render/files_card.rs`, `render/layouts.rs`, `render/plan.rs`, `render/rootsig.rs`, `render/recorder.rs` | `DARNER_PC_RENDER_WRITTEN_PARTS=0`, `DARNER_PC_RENDER_REUSE=0` |

## Left out, and why

* **Hustler's lighting in two halves**: shadows came out too dark there.
* **Constants of tables at rows the driver cannot know** (Victory Fidelity `e222757`): Darner's converter does it for a program's own words, but not for
  constant buffers taken out of a table (`b128` and on). NVIDIA's driver may give old values for those, which looks like leaves, clothes or windows that
  flicker for a frame. It takes a whole new `render.pack` and may cost the card time. To be done if somebody sees such flicker.
* **What Visix does to translate the console's commands, shaders and memory**: there is nothing of that here to change.
* **Visix's recompiled engine functions** (`larp-recomp`): no measured gain, and Darner compares some of those bytes itself.
