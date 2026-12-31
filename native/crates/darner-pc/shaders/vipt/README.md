# The programs of VIPT

Version 0.4.0 of <https://github.com/noasden/VIPT> by noasden, commit `04050fd`.

Licence: GPL-3.0-or-later (the text is the repository's `LICENSE`). VIPT's own repository says GPL-3.0-only; its author, noasden, allows version 3 or any later one for
what Darner has of it, here and in `src/render/vipt` (30 December 2026).

`build_vipt.rs` compiles them for three sizes of picture; `src/render/vipt` runs them.

Darner's `fg_rails.hlsl` is separate from the donor programs. With VIPT and Darner's own DLSS frame generation at 2x, it corrects
repeated thin edges in an intermediate picture only where both real pictures agree. Comparison mode, warped frames and Streamline
are left alone. Its two temporary pictures cost about 28 MiB together at 2560 x 1440.

They are VIPT's files as they are, but for:

- `instead.hlsl`: the comparison line is drawn as an interface panel by `screen.rs` after Ray Reconstruction, outside lighting and history. The split in the lighting stays on the same tile.
- `stages.hlsl`: keep light on blinds and curtains continuous across tiles. Darner uses the same material test when choosing a lamp and tracing it from behind,
  and limits the ray offset for nearby lights. Based on the blind fix described by noasden in [VIPT 0.4.1](https://github.com/noasden/VIPT/commit/ceb396de448252bf0db8b80e5354d2d67d8cb0f9), implemented here on the 0.4.0 sources.

- `trace.hlsl`: use the title's moving foliage mask near trees and retain dark ground contact in the interior of a shadow when a ray misses.
- `trace.hlsl`: an instance without triangles is one whose place is `0xfffffffe` or `0xffffffff`. This renderer writes both, VIPT's host only the second.
- `guides.hlsl`: the memory of the paths is `u0, space1`, where this renderer's passes have their buffers (VIPT: `u8`), and its includes are beside it.
- `pane.hlsl`: `waterPut` has a second form (`RAW`) that writes to views at registers instead of by number, for the engine's resolve of water that runs with Ray
  Reconstruction here.

VIPT's programs `noPanes`, `paths` and `notes`, and the forms of others for its own measurements, are not here: none of its four profiles uses them.
