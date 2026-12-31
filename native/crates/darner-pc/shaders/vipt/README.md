# The programs of VIPT

Version 0.4.1 of [VIPT by noasden](https://github.com/noasden/VIPT/tree/ceb396de448252bf0db8b80e5354d2d67d8cb0f9), based on the author's 0.4.0 port to Darner Native.

The author permitted GPL-3.0-or-later on 30 December 2026 for the 0.4.0 code in that port.
The new upstream code in this local build retains GPL-3.0-only (see the repository's `LICENSE` for the GPL v3 text).

`build_vipt.rs` compiles them for three sizes of picture; `src/render/vipt` runs them.

Darner's `fg_rails.hlsl` is separate from the donor programs. With VIPT and Darner's own DLSS frame generation at 2x, it corrects
repeated thin edges in an intermediate picture only where both real pictures agree. Comparison mode, warped frames and Streamline
are left alone. Its two temporary pictures cost about 28 MiB together at 2560 x 1440.

Native adaptations

- `path.hlsl` keeps the skin filter's sample coordinates in a loop to preserve rounding. The three colour loops use constant indices.
- `stages.hlsl` uses each ray's rank in its material bin and a wave prefix sum to place it in the group. Empty trailing groups return together.
- `shared.hlsli` puts the temporary list of glass pixels in ray storage between path passes. The glass surfaces, results and history keep their own space.
- `instead.hlsl` records the raw reflection format with `gleamForm` (pass 15) before `noTiles` (10). In comparison mode it keeps the engine's lists. The divider remains in `screen.rs` after Ray Reconstruction.
- `materials.hlsl` and `colour.hlsli` bound access to the shared lamp palette by the number of colours available at the current dispatch. Missing entries use the light's own state.
- `stages.hlsl`: keep light on blinds and curtains continuous across tiles. Darner uses the same material test when choosing a lamp and tracing it from behind,
  and limits the ray offset for nearby lights. It keeps the 0.4.1 handling of illuminated figures.

- `trace.hlsl`: use the title's moving foliage mask near trees and retain dark ground contact in the interior of a shadow when a ray misses.
- `trace.hlsl`: an instance without triangles is one whose place is `0xfffffffe` or `0xffffffff`. This renderer writes both, VIPT's host only the second.
- `guides.hlsl`: the memory of the paths is `u0, space1`, where this renderer's passes have their buffers (VIPT: `u8`), and its includes are beside it.
- `pane.hlsl`: both water ray programs provide depth, surface direction and size together. Darner runs `waterBegin` and `waterInputs` there and writes to the selected resolve with `waterPut` or `waterPutRaw`. The external host's separate `waterFacing` copy is unnecessary here. The raw mirror resolve uses the supplied views and live size constants (`GIVEN`).

VIPT's programs `noPanes`, `paths` and `notes`, and the forms of others for its own measurements, are not here: none of its four profiles uses them.
