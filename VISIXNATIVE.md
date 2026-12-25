# VisixNative

A private variation of Darner's native version: the game runs as a Windows program with a Direct3D 12 renderer of its own, and none of the console's
commands are translated. The base is Darner `main` at `49ed2156` (2026-12-25), unchanged in the first commit here. Everything after it is ours:

| what | where | off with |
|---|---|---|
| Without Reverse ReBAR, textures of the files still go to the PC's memory while the game has more of the card than Windows gives it; Windows would otherwise move something of its own choice there, render targets too | `render/limit.rs` | `DARNER_RRB_OVER=0` |
| Up to 384 MiB of textures nobody shows stay on a card that is nearly full, as long as 256 MiB are free. On a card of 8 GB none stayed | `render/files.rs` | `DARNER_KEPT_FLOOR_MB=0` |
| A buffer's memory that is let go, taken again and let go once more within a few frames is not given to others while the card may still read it (Hustler V1) | `render/space.rs` | |
| Some of the engine's dispatches run beside the drawing (Hustler V1). **Off unless asked for:** Darner's own additions to the renderer were not made with it in mind | `engine/beside.rs`, `engine/order.rs` | `DARNER_PC_BESIDE=best` turns it on |
| A child entity that is gone is passed over in place of a crash (Visix) | `engine/small_fixes.rs` | `DARNER_CHILD_GUARD=0` |
| Glass seen from under water shows what is behind it (Coroq, Victory Fidelity) | `engine/small_fixes.rs` | `DARNER_WATER_GLASS=0` |
| Hair is in the sun's own shadows at the lowest quality of other lights' shadows too (LARPing Man Bad) | `engine/small_fixes.rs` | `DARNER_HAIR_SUN_SHADOWS=0` |
| A game that stands still says in the log which recording jobs wait, and for what (Hustler V1) | `system/ending.rs` | |
| The three programs that sort, shrink and apply projected decals (stains, blood, dirt) are ours again, not the translated ones. The card was found standing for good in the first of them (`1f1fbd86759b3da2`) each time the upscaler's mode had been changed in play, and a pixel whose position is no number no longer takes the decals from its whole 8 by 8 tile. Not yet seen in the game | `darner-pack/src/ours.rs`, `shaders/replace` | |
| The noise of the pixels that get a reflection's ray takes the whole number of the frame: no standing grain on half-rough floors (Bionov, larp-more-better 552, by way of CoinTosser's Hustler). Not yet seen in the game | `shaders/replace/f0c91b4d2578f5bf` | |
| `darner native-ready <the game>` makes everything a first start makes, without a window, for the launcher; `DARNER_NATIVE_ONLY=1`: no classic start instead | `native.rs` | |
| The renderer's tests take the fast card of a laptop, not the processor's | `render/testgpu.rs` | |

## Left out, and why

* **Hustler's lighting in two halves**: shadows came out too dark there.
* **Constants of tables at rows the driver cannot know** (Victory Fidelity `e222757`): Darner's converter does it for a program's own words, but not for
  constant buffers taken out of a table (`b128` and on). NVIDIA's driver may give old values for those, which looks like leaves, clothes or windows that
  flicker for a frame. It takes a whole new `render.pack` and may cost the card time. To be done if somebody sees such flicker.
* **What Visix does to translate the console's commands, shaders and memory**: there is nothing of that here to change.
* **Visix's recompiled engine functions** (`larp-recomp`): no measured gain, and Darner compares some of those bytes itself.
