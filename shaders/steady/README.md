# Programs of the `steady_light` option

Compiled by `apps/larp/build.rs` into `target/shader-replace/steady/`, as `shaders/replace` is into the folder above
it (its README has the contract), and read in place of the translation only while `steady_light`
(`LARP_STEADY_LIGHT`) is on at the start. A file that is missing or refused leaves the translation in place.

| Program | What it does |
|---|---|
| 34fb51b8a0312e82 | The resolve of the indirect light over the frames, with a longer memory on like surfaces. From Beer 0.15.5 (Beer-XOF, GPL-3.0-or-later). |
