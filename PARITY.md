# Parity checks before `base-next` replaces `main`

Each check is ticked only with a run that shows it: the build, the save, the card and the log or recording.

## Checklist of 2026-12-05
- [ ] Phone dialogue plays (the voice in phone calls).
- [ ] Frame generation works with DLSS and with FSR, and is paced (F1 on and off).
- [ ] No device-removed crash (`0x887A0005`) on the bench route, on 12 GB and on 8 GB cards.
- [ ] F1 parity: every F1 setting the earlier `main` has is there with the same effect, or is listed in CARRY.md.

## Also before the switch
- [ ] Saves from earlier Darner load (`%LOCALAPPDATA%\darner\data`), and saving keeps them readable by the earlier build.
- [ ] The bench kit's in-game route runs on both, at native 1440p with no DLSS and no frame generation, and `base-next` is not slower.
- [ ] RAM and video memory on the route are no higher than on `main`, or the difference is agreed by staff.
- [ ] Series S profile on an 8 GB card: reaches the world and plays for 30 minutes.
- [ ] Mouse and keyboard, the controller and DualSense all work.
- [ ] Release package: `darner.exe`, `shader-replace\`, `D3D12\`, `dlss\` and `fsr\`, with no local user or folder names in the exe.

## F1 menu: Darner rows not in `base-next` yet

The F1 menu now opens with F1 (F10 still works) and is drawn as Darner draws it (`overlay/dmenu.rs`, from Darner's `host/menu.rs`): its box, tabs with Q and E, rows with switches and `< value >` with their place, the description with the values, the note and the build at the foot. The keys stay the base's (Space resets the row, F resets all). What the menu does sits on one action bar under the list on every tab: PROFILE, SETTINGS, SAVE DATA and SHADERS each open a small menu upward (switch or add a profile; import, export, auto-detect, reset all; import or export a save; preload or clear the shaders), then ZIP LOGS FOR A BUG REPORT, CLOSE and SAVE FOR NEXT START, whose arrow opens SAVE AND RESTART NOW and SAVE AND CLOSE GAME. Down from the last row (or Up from the first) reaches the bar, Left and Right move along it, Enter opens a menu or acts, Up and Down move in a menu, and Esc closes only the menu. The mouse works as in Darner: a click on a tab, Q or E turns the page, on a row picks it and steps its value (back on its `<`), on the bar opens a menu (a second click, or a click off it, closes it) or acts (twice for a restart or a profile switch), on the reset question answers it; the wheel moves the cursor. Its tabs are in Darner's order:
- Picture
- Screen effects
- Lighting
- Memory
- Frame generation
- Display and info
- Stats panel
- Controls
- Tools

Every setting of the base's own F10 panel is in the F1 menu too, in Darner's tab: its title options of unknown effect ("untested") are no tabs of their own any more but sections in Darner's tabs (quality under Picture, shadows and water under Lighting, textures under Memory), with the note that their effect is not known. The base's own extra rows sit in the matching tab: DualSense trigger strength, light bar, haptics, haptics gain, settings export and import, and the base's title settings. F3 shows or hides the stats panel.

Rows added from Darner because their code is in the base:
- DLSS model
- HDR
- Skip intro videos
- Dark title bar
- Invert map drag
- PlayStation pads
- Controls: move, aim and trigger bindings, right-stick look keys, mouse buttons and wheel, vehicle driving, radial-wheel and game-menu mouse input. The Darner layout loads Darner's `bindings.ini` when first used or selected in F1. Existing Classic PC, Modern PC and Custom profiles remain available. F1 uses the same live controls store as the game and saves bindings to `controls.ini`.
- ReBAR (Memory; off by default, as Darner ships it)
- Tools: Darner folder, shader cache folder, preload workers. Darner's ACTIONS (reset all to play defaults, export save, import save, auto-detect run again with UNDO, zip logs for a bug report, close, save and close game, save and restart now, save for next start), the profiles and the base's settings export and import are on the action bar under every tab; the base's restart is its SAVE AND RESTART NOW
- Lighting, all of Darner's rows in its order (`darner-hle` `settings/lighting.rs`): light estimate, gray shadow lift (live), exposure (the base's own `DARNER_EXPOSURE` row, with Darner's name and help), gamma (the base's), neutral probe light, reflection estimate, fog cap, water light, heap defrag and heat haze, distant RT shadows, foliage speck fix, mirror light
- Picture > Ray tracing: the ray tracing mode (hardware, software, off; off is the non-RT mode for weaker cards)

Rows shown dimmed, with a note saying why:
- Picture > Ray tracing > RT build, RT hit triangles, RT compaction: this build has one way for each (in place, true triangles, as the title asks); the row shows it
- Lighting > Repainted textures: not in this build yet. Darner looks at textures on a schedule; this base looks at a texture when its memory changes, so the row has nothing to drive
- Every row of Frame generation and Display and info (CARRY.md lists each and whose code it drives)

Picture and Screen effects (F1 > Picture, F1 > Screen effects; `settings/picture.rs`, `apps/darner/src/picture.rs`), in Darner's order and with Darner's names:
- PRESETS: Darner's six presets on the base's rows (console, resolution, upscaler mode, texture detail) and on the Lighting rows where those are in (`DARNER_MENU_RT`, `DARNER_AMBIENT`, `DARNER_AMBIENT_SPECULAR`, `DARNER_AMBIENT_AIR`). Left and right show one, Enter applies it. The base's Performance preset stays beside it in the classic program alone; in the native one its two rows are set by hand or by a preset.
- Resolution (the base's resolution row covers Darner's Series X, Series S and picture size rows), console, aspect ratio (`DARNER_ASPECT`, through the base's native output profile), DLSS/FSR4 mode (the base's upscaler and upscaler mode), frame rate cap (the base's: 30/40/60, the title's own cap), NVIDIA Reflex (the base's, default on), GPU (`DARNER_ADAPTER`), DLSS model, sharpen amount (the base's upscaler sharpening, 0 to 1), sharpener NIS/CAS (`DARNER_SHARPENER`), texture LOD bias (`DARNER_MIP_BIAS`).
- Screen effects: vignette, dark screen edges, screen overlay and depth of field (shader patterns at translation), aim and speed vignette and lens flare (title patches), weather (`DARNER_WEATHER=classic`). All effects off by default, as Darner ships them.

Shown dimmed, with a note, because their feature is not in this build:
- RT build (hardware), RT hit triangles (HW), RT compaction (HW): the base always builds the title's ray-tracing structures its own way (positions kept and compaction when the title asks), so Darner's three choices have nothing to choose between.
- Repainted textures (Lighting): Darner's look-again schedule for textures the title repaints is not in the base.

The rows below drive code the base does not have yet. Each one comes with its feature's port (see CARRY.md) and is not shown until then, so the menu has no rows that do nothing.

| Darner tab | Rows waiting for their feature |
|---|---|
| Lighting | none (see below) |
| Memory | Shown dimmed, with the reason in their help (CARRY.md, Memory tab): card reads game memory (needs Darner's in-place heaps), soft views (always on in effect: the page-mapping copies never run here), texture pass budget (no per-frame texture pass here). ReBAR's test switches beyond the row (advanced). In and working: video memory limit, skip big copy-backs, ReBAR, texture no wait, texture quality (the base's texture detail), RAM trim, free idle pipelines, keep audio in RAM, the small-card guard and Series S on 8 GB cards |
| Stats panel | none: Darner's own panel (its look, `overlay/dfont.rs` + `overlay/dstats.rs`, from Darner's `host/font.rs` and `host/panel.rs`) with every part (FPS, console and build, picture, GPU, memory, CPU, PC specs, history graphs, cost), the frame bar with a line for each of its parts, and the card's memory bar by the base's pools. Left out: the mouse on a bar part (every part has its own line instead), the start notice and the advisor (F2). |
| Controls | none: every Darner Controls row is in (see the list above) |
| Advanced (for tests) | Tab in (last, after Tools). Working: early depth test, card compares from, recording threads (the base's added threads), rain fog fix, record set guard, step over game checks. Shown dimmed, waiting for Darner's renderer parts (see below): relay, card steps, constants after placed copies, narrow GPU barriers, indirect batch, constants heap in place, thin lists, join parts, async submit, narrow bake waits |

### Advanced rows shown dimmed: what each waits for

Each needs a part of Darner's renderer the base does not have; none is within reach of one port, so the rows are in the tab, dimmed, with a note, and cannot be changed (their variables are not read):

| Row (variable, Darner's default) | Darner's code | What it depends on |
|---|---|---|
| Relay (`DARNER_RELAY`, 2) | `shadow.rs` `relay()`, `host.rs` `relay_exact` and the relay's fetches (Darner's `shadow.rs` is 18,727 lines against the base's 5,624, `host.rs` 27,698 against 19,742) | the submission relay: the title's lists sent from a thread of Darner's |
| Card steps (`DARNER_CARD_STEPS`, 2) | `host/card_steps.rs`, 4,921 lines | the relay's exact wait (`relay_exact`), Darner's flights and landing |
| Constants after placed copies (`DARNER_PLACED_FILLS`, off) | in `host/card_steps.rs` | card steps |
| Narrow GPU barriers (`DARNER_NARROW_BARRIERS`, off) | `host/place.rs`, 1,197 lines | copies done on the card at their place in the list (`DARNER_COPIES_IN_PLACE`), `gpuskip`, `barstat`, `marks` |
| Indirect batch (`DARNER_INDIRECT_BATCH`, 2) | `draw.rs` `batches` and the batched clamps (Darner's `draw.rs` 14,178 lines against 8,509; `indirect.rs`) | Darner's clamp passes and `HostList::batch_written` |
| Constants heap in place (`DARNER_PORT_CONSTANTS`, auto) | `port.rs` (531), `inplace.rs`, `darner-hle` `xmem.rs` | the renderer port (`ported_core_*`, 7 files) |
| Thin lists (`DARNER_THIN`, on) | `list/thin.rs`, 1,904 lines | the line of submissions (`queue/behind.rs`, 1,806 lines) |
| Join parts (`DARNER_JOIN_PARTS`, 8) | `host.rs` `joins` | the line of submissions and `ahead_of_writes` |
| Async submit (`DARNER_ASYNC_SUBMIT`, off) | `queue/behind.rs` | the relay and lists cut at their waits |
| Narrow bake waits (`DARNER_BAKE_FLUSH_NARROW`, on) | `host/settlers.rs` (368), `draw.rs` `flush_for_bake` | texture uploads ahead of use and their slot flips (`DARNER_UPLOAD_AHEAD`), which the base lacks |

