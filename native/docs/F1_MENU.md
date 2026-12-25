# The F1 menu: everything Darner's has

Made from Darner's source (`settings/look.rs`, `extra.rs`, `menu.rs`, `neural.rs`, `studio.rs`, `tools.rs`, `keybinds.rs`, `online.rs`, `trainer.rs`) and the native program at f31793634, 2026-12-23. "works": the native program's settings or bindings.ini do it today, by its code, not by a run. "nat-xx": that branch adds it; "(to be asked)": it fits there, but nothing there shows it yet. "nobody": no branch has it.

The last column is the plan from before the menu was merged. Which rows are dim now, and what they say, is in `crates/darner-pc/src/panels/f1/base/ready.rs` (`not_ready`).

Without Expert, tabs are joined: Picture (with Screen effects, Lighting, Shadows, Frame generation, Memory), Display (with Stats panel), Advanced (with Tools), and rows for experts are hidden; the search finds all. (FRAME GEN TYPE is hidden only as long as nobody chose there.) It takes words from an input method too, in the language shown or in English.

Rows in this list by state (QUICK counts twice): nat-ext 2, nat-f3 16, nat-hud 5, nat-keys 15, nat-menu 45, nat-nr 9, nothing to do 4, nobody 95, works 145.

## Quick

The rows players change most (each is in its own tab too), then the pinned rows (Favourites) and the rows changed this session (Recent). Button: Auto Optimize.

### Quick Settings

| Row | Setting key | Native program |
| --- | --- | --- |
| Presets | menu `picture_preset` | nat-menu |
| Resolution | `resolution` | works |
| Frame rate cap | `frame_rate` | works |
| Upscaler | `upscaler` | works |
| DLSS/FSR4 | `upscaler_mode` | works |
| Frame generation | `frame_generation` | works |
| Ray tracing | menu `ray_tracing` | works |
| NVIDIA Reflex | `reflex` | works |

## Picture

### Presets

| Row | Setting key | Native program |
| --- | --- | --- |
| Presets | menu `picture_preset` | nat-menu |

### Output

| Row | Setting key | Native program |
| --- | --- | --- |
| Resolution | `resolution` | works |
| Console | `console` | works, from the next start (`DARNER_CONSOLE`; `darner run … --console` goes before it). With no choice made a card of 8 GB or less is a Series S, any other a Series X |
| Aspect ratio | menu `aspect_ratio` | works, from the next start: 2304x1440, 3440x1440, 5120x1440 or 1920x1440 in place of 2560x1440 (`engine/shapes.rs`) |
| Supersampling | menu `supersampling` | works, from the next start: 3840x2160 (2560x1440 on Series S) brought down to the Resolution, or nothing, as in Darner (`settings/shape.rs`) |
| Stretch to the window | menu `stretch` | works |
| Bars beside the pause menu and map | menu `pause_bars` | works |
| Black bars in cutscenes | menu `cutscene_bars` | works |
| Upscaler | `upscaler` | works |
| DLSS/FSR4 | `upscaler_mode` | works |
| Render scale (title's) | `scaling_mode` | works, from the next start (`scale.rs`); only under the game's own upscaler |
| Frame rate cap | `frame_rate` | works |
| NVIDIA Reflex | `reflex` | works |
| NVIDIA Frame Warp | `frame_warp` | nat-hud |
| Frame Warp reach | `frame_warp_reach` | nat-hud |
| GPU | menu `adapter` | works, from the next start |

### Upscaler

| Row | Setting key | Native program |
| --- | --- | --- |
| DLSS model | menu `dlss_preset` | works |
| Sharpen amount | `upscaler_sharpening` | works |
| Sharpener | menu `sharpener` | works (native key `upscaler_sharpener`) |

### Detail

| Row | Setting key | Native program |
| --- | --- | --- |
| Texture LOD bias | menu `mip_bias` | works |
| Anisotropic filtering | menu `aniso` | nat-menu (the native program reads `DARNER_ANISO` at its start; the row has to hand it over) |
| Temporal anti-aliasing | `taa` | works |
| Draw distance | `draw_distance` | works |

### World

| Row | Setting key | Native program |
| --- | --- | --- |
| Crowd density | `crowd_density` | works |
| Traffic density | `traffic_density` | works |

### Ray tracing

| Row | Setting key | Native program |
| --- | --- | --- |
| Ray tracing | menu `ray_tracing` | works |
| Ray Reconstruction (DLSS) | menu `ray_reconstruction` | works; says what it does now, or why nothing |
| Ray Reconstruction preset | menu `rr_preset` | works |
| Raw reflections (Beer RR) | menu `rr_raw` | works, from the next start, with Ray Reconstruction on; says what becomes of it now. The start before it makes `render.raw.pack` (the raw forms of five programs), beside `render.pack`, which stays as it is |
| Reflection quality | `reflection_quality` | works |
| RT build (hardware) | menu `hw_rt_host` | works (one choice: there is one way) |
| RT hit triangles (HW) | menu `hw_rt_positions` | works (one choice: there is one way) |
| RT compaction (HW) | menu `hw_rt_compact` | works (one choice: there is one way) |

### The game's own options of unknown effect (tag UNTESTED)

| Row | Setting key | Native program |
| --- | --- | --- |
| Desired frame rate | `desired_fps` | works |
| Global illumination quality | `global_illumination_quality` | works |
| Graphics quality preset | `graphics_quality_preset` | works |
| Lighting quality | `lighting_quality` | works |
| Mirror quality | `mirror_quality` | works |
| Particle quality | `particle_quality` | works |
| Subsurface scattering | `subsurface_scatter_quality` | works |
| Tessellation | `tessellation` | works |
| Asynchronous compute | `async_compute_enabled` | works |
| Light through thin surfaces | `alpha_transmission` | works |
| Ray-tracing structure quality | `bvh_quality` | works |
| Damage models | `damage_models_enabled` | works |
| Decal quality | `decal_quality` | works |
| Deep surface quality | `deepsurface_quality` | works |
| Fur display quality | `fur_display_quality` | works |
| Hair memory budget | `hair_gpu_memory_budget` | works |
| Hair simulation quality | `hair_simulation_quality` | works |
| Lens flare resolution shift | `lens_flares_screen_res_div_exponent` | works |
| Parallax occlusion quality | `pom_quality` | works |
| Sharpening strength (adv.) | `sharpen_intensity` | works |
| Screen-space samples | `ssro_sample_count` | works |
| Transfer queues | `transfer_queues_enabled` | works |
| Tree quality | `tree_quality` | works |
| Tree tessellation | `tree_tessellation_enabled` | works |
| Imposter quality | `imposter_quality` | works |
| High-detail vehicles | `vehicle_hd_count` | works |
| Map multisampling | `map_msaa` | works |
| Variable-rate shading | `vrs_enabled` | works |
| Time-of-day quality | `timecycle_quality` | works |

## DLSS 5

| Row | Setting key | Native program |
| --- | --- | --- |
| Enable DLSS 5 | dlss5.ini `enabled` | nat-nr |
| NR Preset | dlss5.ini `preset` | nat-nr |
| NR Style | dlss5.ini `style` | nat-nr |
| NR Intensity | dlss5.ini `intensity` | nat-nr |
| NR Local Tone | dlss5.ini `tone` | nat-nr |
| NR Local Structure | dlss5.ini `structure` | nat-nr |
| NR Skin Structure | dlss5.ini `skin` | nat-nr |
| NR Automatic Mask | dlss5.ini `mask` | nat-nr |
| NR UI Correction | dlss5.ini `ui` | nat-nr |

## Screen effects

### Screen effects

| Row | Setting key | Native program |
| --- | --- | --- |
| Vignette | menu `vignette` | works |
| Aim and speed vignette | menu `aim_vignette` | works |
| Screen darkening strength | menu `darkening_strength` | works |
| Dark screen edges | menu `screen_gradient` | works (native key `dark_edges`) |
| Screen overlay | menu `screen_overlay` | works |
| Lens flare | menu `lens_flare` | works |
| Depth of field | menu `depth_of_field` | works |
| Heat haze | menu `heat_haze` | works |
| Weather | menu `weather` | works |

### Motion blur

| Row | Setting key | Native program |
| --- | --- | --- |
| Motion blur | `motion_blur` | works |
| Motion blur limit | `motion_blur_limit` | works |
| Motion blur scale | `motion_blur_scale` | works |

## Lighting

### Picture

| Row | Setting key | Native program |
| --- | --- | --- |
| Light estimate | menu `light_estimate` | works |
| Gray shadow lift | menu `shadow_lift` | works |
| Exposure | `exposure` | works |
| Color temperature | `color_temperature` | works; not in Classic |
| Gamma | `gamma` | works |
| Neutral probe light | menu `neutral_probe` | works |
| Reflection estimate | menu `reflection_estimate` | works |
| Fog cap | menu `fog_cap` | works |
| Water light | menu `water_light` | works |
| Heap defrag and heat haze | menu `leave_out` | works |
| Repainted textures | menu `repainted_textures` | nothing to do: it had Darner look again at textures the title paints over in memory; here a texture the card paints is one object from the start, and the few the processor paints are read again when it says so (`PC_RENDER.md`, "Textures"). Locked in Darner too |
| Foliage speck fix | menu `chroma_scrub` | nothing to do: in Darner it filters what is left of the engine's own light under the estimate, and that is dropped by default there and always here |
| Mirror light | menu `mirror_light` | works |

### The game's own options of unknown effect (tag UNTESTED)

| Row | Setting key | Native program |
| --- | --- | --- |
| Volumetrics quality | `volumetrics_quality` | works |
| Water quality | `water_quality` | works |
| Volumetric lighting quality | `volumetrics_lighting_quality` | works |
| Volumetric full resolution | `volumetrics_raymarch_resolution_unclamped` | works |
| Water lighting quality | `water_lighting_quality` | works |
| Water reflection width | `water_reflection_res_x` | works |
| Water reflection height | `water_reflection_res_y` | works |
| Water screen-space reflection | `water_reflection_ssr` | works |
| Water simulation quality | `water_simulation_quality` | works |
| Water wave simulation | `water_surface_wave_sim_quality` | works |
| Water tessellation | `water_tessellation_quality` | works |

## Shadows

### Ray-traced shadows

| Row | Setting key | Native program |
| --- | --- | --- |
| Distant RT shadows | menu `distant_rt_shadows` | works |

### The game's own options of unknown effect (tag UNTESTED)

| Row | Setting key | Native program |
| --- | --- | --- |
| Sun shadow quality | `directional_shadow_quality` | works |
| Local shadow quality | `local_shadow_quality` | works |
| Sun screen-space shadows | `directional_screen_space_shadow_quality` | works |
| Ray-traced sun shadows | `rt_directional_shadows` | works |
| Ray-traced local shadows | `rt_local_shadows` | works |
| Ray-traced distant lights | `rt_lod_light_shadows` | works |
| Ray-traced moving shadows | `rt_dynamic_shadows` | works |
| See-through shadow quality | `shadow_alpha_shadow_quality` | works |
| Tinted see-through shadows | `shadow_alpha_tinted_shadows` | works |
| Grass shadows | `shadow_grass_shadows` | works |
| Long shadows | `shadow_long_shadows` | works |
| Particle shadows | `shadow_particle_shadows` | works |
| Soft shadows | `shadow_soft_shadows` | works |
| Height-map shadow quality | `world_height_shadow_quality` | works |

## Memory

### Memory budgets

| Row | Setting key | Native program |
| --- | --- | --- |
| Video memory limit | menu `card_budget` | works (`rows::set`, at once): `DARNER_CARD_BUDGET_MB`, `render/limit.rs`. Without a value: what Windows gives |
| Streaming budget | menu `stream_budget` | nat-menu (the native program reads `DARNER_STREAM_BUDGET_MB` at its start; the row has to hand it over) |
| NVIDIA shader heap | NVIDIA driver profile | can be read (`rows::shader_heap`); every start asks the driver for 1 GiB if it is less (`render/driver_profile.rs`). A row that writes it is open |
| REBAR MEMORY | menu `rebar` | nothing to change: the renderer writes into the card's memory directly where it can, and copies what it writes there where it cannot |
| REVERSE REBAR | menu `rrb` | works (`rows::set`, at once): `DARNER_RRB`. Textures of the files the card has no room for lie in the PC's memory |
| NVAPI CPU-Visible VRAM (CVV) | `nvapi_cvv` | nobody |
| NVIDIA shader heap | NVIDIA driver profile | nobody |
| REBAR MEMORY | menu `rebar` | nobody |
| REVERSE REBAR | menu `rrb` | nobody |
| NVAPI CPU-Visible VRAM (CVV) | `nvapi_cvv` | nat-hud |

### Copies of game memory

| Row | Setting key | Native program |
| --- | --- | --- |
| Skip big copy-backs | menu `wc_no_back` | always so, nothing to change: only the few pictures the engine reads are copied back |
| Card reads game memory | menu `inplace_view` | always so, nothing to change: the card reads the engine's memory where it is |
| Soft views (no cut freezes) | menu `soft_views` | always so, nothing to change: no Windows views are made or cut |
| Texture no wait | menu `texture_no_wait` | nothing to change: a draw waits, 50 ms at most, only for a texture of a picture the engine keeps (`Views::bring`); without that it stays wrong |

### Textures

| Row | Setting key | Native program |
| --- | --- | --- |
| Texture quality | `texture_detail` | works |
| Sharper textures | `sharper_textures` | works; not in Classic |
| Texture pass budget | menu `texture_pass_budget` | nothing to change: there is no pass over the textures once a frame; a thread of their own brings them |

### PC memory (RAM)

| Row | Setting key | Native program |
| --- | --- | --- |
| RAM trim | menu `ram_trim` | works (`rows::set`, at once): `DARNER_RAM_TRIM`, `system/trim.rs` |
| Free idle pipelines | menu `pipeline_release` | works (`rows::set`, at once): `DARNER_PIPELINE_RELEASE`; off: none are taken away |
| Keep audio in RAM | menu `audio_heap_lock` | works (`rows::set`, at once): `DARNER_AUDIO_HEAP_LOCK`, `darner-sound` |

### The game's own options of unknown effect (tag UNTESTED)

| Row | Setting key | Native program |
| --- | --- | --- |
| Texture quality | `texture_quality` | works |
| Decoration texture shift | `decoration_texture_shift` | works |
| Grass detail distance | `grass_lod` | works |
| Object detail distance | `object_detail_distance` | works |
| Texture distance, all | `texture_distance_all` | works |
| Texture distance, high mat. | `texture_distance_high_mat` | works |
| Texture distance, medium mat. | `texture_distance_medium_mat` | works |
| Texture distance, low mat. | `texture_distance_low_mat` | works |
| Texture distance, buildings | `texture_distance_buildings` | works |
| Texture distance, objects | `texture_distance_objects` | works |
| Texture distance, HD models | `texture_distance_hd_models` | works |
| Texture distance, lone HD | `texture_distance_lone_hd` | works |
| Texture distance, distant | `texture_distance_distant` | works |
| Texture distance, far 1 | `texture_distance_far_1` | works |
| Texture distance, far 2 | `texture_distance_far_2` | works |
| Texture distance, far 3 | `texture_distance_far_3` | works |
| Texture distance, far 4 | `texture_distance_far_4` | works |
| Small object cull size | `small_cull_threshold` | works |
| Texture upgrades a frame | `texture_upgrades_a_frame` | works |
| Texture streaming quality | `texture_streaming_quality` | works |
| People texture limit | `people_texture_limit` | works |
| People props texture limit | `people_props_texture_limit` | works |
| Vehicle detail bias | `vehicle_lod_bias` | works |
| Vehicle texture limit | `vehicle_texture_limit` | works |
| Weapon texture limit | `weapon_texture_limit` | works |
| Texture level bias | `texture_level_bias` | works |

## Frame generation

### Frame generation

| Row | Setting key | Native program |
| --- | --- | --- |
| Frame generation | `frame_generation` | works: DLSS up to 6x where the card makes so many, FSR 2x |
| FRAME GEN TYPE | `frame_generator` | works: `dlss` and `fsr`; `xess` makes none, and the row says so |
| Stay under the screen's rate | `stay_under_screen` | works; not in Classic |
| Frame generation pacing | menu `fg_backend` | works from the next start on (`begin::rows`): `DARNER_FG_BACKEND`, `render/streamline.rs`; with `fsr` always our own |
| FSR 4 INT8 MODEL | menu `fsr4_int8` | works |
| Frame gen paused in cutscenes | menu `cutscene_gate` | works |
| FRAME GEN PAUSED IN MOVIES | menu `movie_gate` | nothing to do: always so |

### Compatibility mods

| Row | Setting key | Native program |
| --- | --- | --- |
| MFG UNLOCKER (MOD, RTX 20/30) | menu `mfg_unlocker` | left open, see below |
| FORCE 3X ON RTX 40 (MOD) | menu `force_mfg_rtx40` | left open, see below |

What the two do in Darner (`crates/darner-gpu/src/mfg.rs`, `slfg.rs`, `apps/darner/src/mods.rs`, `display_rows.rs`). In the native program: `render/mfg.rs` for the RTX 40,
and for the RTX 20 and 30 `mods.rs`, which loads the other maker's file only where `render/streamline.rs` goes on to load Streamline.

* **MFG UNLOCKER** (`DARNER_MFG_UNLOCKER=1`). On RTX 50 nothing is changed. On RTX 40 it changes two bytes, in memory only, of NVIDIA's frame generation
  library once that is loaded (`nvngx_dlssg*.dll`, or the newer copy the driver fetched, a `.bin`): the check that allows more than one generated frame
  only on newer cards. The files on disk stay. A library with another check is left alone and 2x stays. On RTX 20 and 30 the built-in way
  does nothing: there it needs another maker's `winmm.dll` or `MFGUnlocker.dll` (folder `mfg` or `mfg-unlocker`, or beside the program,
  `DARNER_MFG_UNLOCKER_DLL`), loaded before the device is made, and NVIDIA's Streamline files (`sl.interposer.dll`, `sl.common.dll`, `sl.dlss_g.dll`,
  `sl.reflex.dll`, `sl.pcl.dll`), since that file refuses frame generation without Streamline.
* **FORCE 3X ON RTX 40** (`DARNER_FORCE_MFG_RTX40=1`). Touches no file of its own: it turns the unlocker on, and where frame generation is at 2x, asks for 3x.

## Display and info

### On-screen indicators

| Row | Setting key | Native program |
| --- | --- | --- |
| WHAT LIMITS FPS (F2) | menu `what_limits_fps` | works (`rows::set`, at once): `DARNER_WHAT_LIMITS_FPS`, F2, `panels/limits.rs` |
| FPS AT THE TOP (F4) | menu `fps_line` | works |
| FPS AND STATS POSITION | menu `panel_corner` | works for the F9 panel (`panel_side`, two corners); nat-f3 for F3 |
| Start-up advice | menu `advisor` | works (`rows::set`, next start): `DARNER_ADVISOR=0` for none. Memory below its rated speed, and the driver's small room for shaders |

### HUD

| Row | Setting key | Native program |
| --- | --- | --- |
| HUD placement | `hud_placement` | nat-hud |
| HUD scale | `hud_scale` | nat-hud |

### Language

| Row | Setting key | Native program |
| --- | --- | --- |
| INTERFACE LANGUAGE | `language` | nat-hud |

### Output

| Row | Setting key | Native program |
| --- | --- | --- |
| FULLSCREEN (NO BORDER) | menu `display_mode` | works |
| HDR (TURN ON WINDOWS HDR) | menu `hdr` | works |
| HDR PAPER WHITE | menu `hdr_paper_white` | nat-menu (the native program reads `DARNER_HDR_PAPER_WHITE` at its start; the row has to hand it over) |
| HDR PEAK BRIGHTNESS | menu `hdr_max_nits` | nat-menu (the native program reads `DARNER_HDR_MAX_NITS` at its start; the row has to hand it over) |
| Sync interval | `sync_interval` | works |
| TEARING (NO VSYNC) | menu `tearing` | nat-menu (the native program reads `DARNER_NO_TEARING` at its start; the row has to hand it over) |
| FRAME PACING | menu `pace` | works |

### Start

| Row | Setting key | Native program |
| --- | --- | --- |
| Skip intro videos | menu `skip_intro` | works |
| SKIP START SCREEN | menu `skip_start` | works |
| Dark title bar | menu `dark_title` | works |

### Power

| Row | Setting key | Native program |
| --- | --- | --- |
| KEEP SCREEN ON | menu `keep_awake` | works |
| IDLE POWER SAVER | menu `pause_idle` | works: fewer frames, nothing of the card's is touched |
| RENDER THREAD PRIORITY BOOST | menu `record_side` | works |

### Achievements

| Row | Setting key | Native program |
| --- | --- | --- |
| ACHIEVEMENTS | menu `achievements` | nat-ext |
| PAUSE MENU ENTRIES | menu `pause_entries` | nat-ext (named as missing there) |

### SCREENSHOTS

| Row | Setting key | Native program |
| --- | --- | --- |
| SCREENSHOT FOLDER | menu `screenshot_folder` | works |

### Sound

| Row | Setting key | Native program |
| --- | --- | --- |
| WORLD SPEAKER VOLUME | menu `dsp_gain` | works |

## Stats panel (F3)

### Performance panels

| Row | Setting key | Native program |
| --- | --- | --- |
| Panel shown | menu `panel_shown` | nat-f3 draws it; the row is nat-menu's |
| Performance panel at start (F9) | menu `perf_overlay` | nat-menu (the native program reads `DARNER_PERF_OVERLAY` at its start; the row has to hand it over) |
| SEE-THROUGH | menu `stats_see` | nat-f3 draws it; the row is nat-menu's |
| FPS AND FRAME TIME | menu `stats_fps` | nat-f3 draws it; the row is nat-menu's |
| CONSOLE AND BUILD | menu `stats_game` | nat-f3 draws it; the row is nat-menu's |
| RESOLUTION, DLSS, RAYS | menu `stats_picture` | nat-f3 draws it; the row is nat-menu's |
| GPU TIME AND DRAWS | menu `stats_gpu` | nat-f3 draws it; the row is nat-menu's |
| GPU TEMPERATURE | menu `stats_gpu_temp` | works, NVIDIA cards only (as in Darner) |
| GAME RAM AND VRAM | menu `stats_memory` | nat-f3 draws it; the row is nat-menu's |
| CPU USE AND FREE RAM | menu `stats_cpu` | nat-f3 draws it; the row is nat-menu's |
| PC SPECS (CPU, RAM, GPU) | menu `stats_specs` | nat-f3 draws it; the row is nat-menu's |
| GRAPHS | menu `stats_graphs` | nat-f3 draws it; the row is nat-menu's |
| WHAT THE PANEL COSTS | menu `stats_cost` | nat-f3 draws it; the row is nat-menu's |
| Panels size | menu `panel_scale` | works for the F9 panel; nat-f3 for F3 |
| Panel background | menu `panel_opacity` | nat-f3 draws it; the row is nat-menu's |
| Panel colour | menu `panel_color` | nat-f3 draws it; the row is nat-menu's |

### Small panel

| Row | Setting key | Native program |
| --- | --- | --- |
| Frame time and 1% low | menu `panel_small_detail` | nat-f3 draws it; the row is nat-menu's |

## Controls

### Input

| Row | Setting key | Native program |
| --- | --- | --- |
| Input mode | menu `controls` | nat-menu (the native program reads `DARNER_MNK` at its start; the row has to hand it over) |
| Mouse and keyboard | controls.ini `enabled` | nat-keys |
| Keyboard and mouse controls | menu `pc_controls` | works, from the next start: TrueKeys (`native/truekeys`) or Darner's own. With TrueKeys the rows of Darner's own controls (key bindings, map, wheel, trigger strength of keys, prompts) are left out of the page, and a search finds them dim; sensitivity, up and down swapped, and the camera in vehicles change `truekeys.ini` |
| Keyboard in the game | menu `game_keyboard` | nat-keys (to be asked) |
| Mouse capture | menu `mouse_capture` | nat-keys (to be asked) |
| English keyboard | menu `english_keyboard` | nat-keys (to be asked) |

### Mouse

| Row | Setting key | Native program |
| --- | --- | --- |
| Mouse sensitivity | menu `sensitivity` | works (bindings.ini `AimSensitivity`) |
| Direct mouse aim | menu `native_mouse` | nat-keys (bindings.ini `NativeAim` is read; no function sets it) |
| INVERT MOUSE Y | menu `invert_y` | works (bindings.ini) |
| Unarmed left click | menu `lmb_melee` | nat-keys (to be asked) |
| Mouse in game menus | menu `menu_mouse` | nat-keys (bindings.ini `MenuMouse` is read; no function sets it) |
| Invert mouse wheel | menu `wheel_invert` | nat-keys (to be asked) |
| No stick acceleration for mouse | menu `mouse_linear_look` | nat-keys (to be asked) |
| Radial wheel sensitivity | menu `wheel_sensitivity` | nat-keys (to be asked) |
| Invert map drag | menu `map_drag_invert` | nat-keys (to be asked) |
| Map drag sensitivity | menu `map_drag_sensitivity` | nat-keys (to be asked) |
| Map key speed | menu `map_key_speed` | nat-keys (to be asked) |

### Camera

| Row | Setting key | Native program |
| --- | --- | --- |
| First-person view | `first_person` | works |
| VIEW CHANGE NOTICE | menu `view_notice` | works |
| VEHICLE AUTO-CENTER | menu `vehicle_auto_center` | works (bindings.ini) |

### Vehicle

| Row | Setting key | Native program |
| --- | --- | --- |
| Keyboard driving | controls.ini | works (bindings.ini) |
| Hold radio wheel while driving | menu `wheel_hold` | nat-keys (to be asked) |

### Binding options

| Row | Setting key | Native program |
| --- | --- | --- |
| Use assigned bindings only | menu `bindings_only` | nat-keys (to be asked) |

### Controller

| Row | Setting key | Native program |
| --- | --- | --- |
| BUTTON PROMPTS | menu `prompts` | works (bindings.ini, next start) |
| PlayStation pads | menu `dualsense` | nat-menu (the native program reads `DARNER_DUALSENSE` at its start; the row has to hand it over) |
| Controller connection | menu `ds_link` | works at once (`darner-input/src/dualsense.rs`) |
| Other controllers | menu `generic_pads` | nobody |
| Map controller buttons | controls.ini | nobody |
| Stadia controller | menu `hid_pads` | nobody |

### DualSense

| Row | Setting key | Native program |
| --- | --- | --- |
| Adaptive triggers | menu `ds_triggers` | works (`DARNER_DS_TRIGGERS`, handed over at the start) |
| DualSense haptics | menu `ds_haptics` | works at once while the mixer hook is in place, else at the next start |
| Haptics boost | menu `ds_haptics_boost` | works at once (`darner-input/src/dualsense.rs`) |
| Trigger strength | menu `ds_trigger_strength` | works at once (`darner-input/src/dualsense.rs`) |
| Aim, shoot, brake and gas trigger | menu `ds_aim_trigger` `ds_shoot_trigger` `ds_brake_trigger` `ds_gas_trigger` | works at once (`darner-input/src/dualsense.rs`) |
| Steady trigger resistance | menu `ds_stiffness` | works at once (`darner-input/src/dualsense.rs`) |
| Controller speaker | menu `ds_speaker` | works at once (`darner-input/src/dualsense.rs`) |
| Controller speaker volume | menu `ds_speaker_volume` | works at once (`darner-input/src/dualsense.rs`) |
| Phone and GPS on the controller | menu `ds_phone` | works at once (`darner-input/src/dualsense.rs`) |
| Police radio on the controller | menu `ds_police_radio` | works at once (`darner-input/src/dualsense.rs`) |
| Mute button | menu `ds_mute_button` | works at once (`darner-input/src/dualsense.rs`) |
| DualSense light bar | menu `ds_lightbar` | works at once (`darner-input/src/dualsense.rs`) |
| Light bar: first and second character | menu `ds_lightbar_first` `ds_lightbar_second` | works at once (`darner-input/src/dualsense.rs`) |
| Police lights on the light bar | menu `ds_police_lights` | works at once (`darner-input/src/dualsense.rs`) |
| Wanted stars on the player lights | menu `ds_wanted_stars` | works at once (`darner-input/src/dualsense.rs`) |

### Touchpad

| Row | Setting key | Native program |
| --- | --- | --- |
| Touchpad | menu `ds_touchpad` | works at once (`darner-input/src/dualsense.rs`) |
| Touchpad sensitivity | menu `ds_touch_speed` | works at once (`darner-input/src/dualsense.rs`) |
| Invert the map on the touchpad | menu `ds_touch_invert` | works at once (`darner-input/src/dualsense.rs`) |
| Swipe up, down, left, right | menu `ds_swipe_up` `ds_swipe_down` `ds_swipe_left` `ds_swipe_right` | works at once (`darner-input/src/dualsense.rs`) |
| Swipe and hold | menu `ds_swipe_up_hold` `ds_swipe_down_hold` `ds_swipe_left_hold` `ds_swipe_right_hold` | works at once (`darner-input/src/dualsense.rs`) |

### Vibration

| Row | Setting key | Native program |
| --- | --- | --- |
| Vibration strength | menu `vibration_strength` | nobody |
| Trigger vibration strength | menu `trigger_vibration_strength` | nobody |
| Game rumble | menu `vibration_game` | nobody |
| Vehicle feedback: braking | menu `vibration_braking` | nobody |
| Vehicle feedback: wheel spin and drifts | menu `vibration_traction` | nobody |
| Vehicle feedback: gear shifts | menu `vibration_shifts` | nobody |
| Vehicle feedback: engine damage | menu `vibration_damage` | nobody |
| Vehicle feedback: crashes | menu `vibration_crashes` | nobody |
| Vehicle feedback: landings | menu `vibration_landings` | nobody |

### Key press strength

| Row | Setting key | Native program |
| --- | --- | --- |
| Left trigger key strength (aim / brake) | menu `lt_strength` | nobody |
| Right trigger key strength (shoot / gas) | menu `rt_strength` | nobody |
| Key strength step | menu `strength_step` | nobody |

## Tools

### Menu

| Row | Setting key | Native program |
| --- | --- | --- |
| Menu background transparency | menu `see` | nat-menu |
| Interface text size | menu `text` | nat-menu |
| Menu layout | menu `menu_layout` | nat-menu |
| Graphs | menu `menu_graphs` | nat-menu |

### Folders

| Row | Setting key | Native program |
| --- | --- | --- |
| Darner folder | `DARNER_HOME` | nat-menu (the native program reads `DARNER_DATA_DIR` at its start; the row has to hand it over) |
| Shader cache folder | `DARNER_CACHE_DIR` | nat-menu (the native program reads `DARNER_CACHE_DIR` at its start; the row has to hand it over) |

### Shaders

| Row | Setting key | Native program |
| --- | --- | --- |
| PRECOMPILE WORKERS | menu `preload_workers` | works, from the next start |

## Advanced (for tests)

### Your copy

| Row | Setting key | Native program |
| --- | --- | --- |
| Console add-ons owned | menu `dlc_owned` | nat-menu (the native program reads `DARNER_OWNED` at its start; the row has to hand it over) |

### Renderer

| Row | Setting key | Native program |
| --- | --- | --- |
| Early depth test | menu `early_depth` | nothing to change: the programs are finished before the game runs |
| Relay (speed, triangles) | menu `relay` | always so, nothing to change: the engine's own threads record the card's lists |
| Card steps | menu `card_steps` | always so, nothing to change: queues wait for each other on the card |
| Constants after placed copies | menu `placed_fills` | always so, nothing to change: constants and copies run on the card in the engine's order |
| Narrow GPU barriers | menu `narrow_barriers` | nothing to change: layout changes name what they wait for; the engine does not say it of memory, so that waits for everything |
| Indirect batch | menu `indirect_batch` | nothing to change: each indirect draw goes to the card by itself, nothing is translated that could be shared |
| Card compares from (KB) | menu `card_buffers_min_kb` | nothing to change: memory is not compared |
| Constants heap in place | menu `port_constants` | always so, nothing to change: constants are read where the engine wrote them |
| Thin lists | menu `thin` | always so, nothing to change: there is only the list the engine records |
| Join parts | menu `join_parts` | nothing to change: lists are not cut into parts |
| ASYNC SUBMIT (FRAME GEN WITHOUT THIN) | menu `async_submit` | always so, nothing to change: the engine's own thread hands the lists over |
| Recording threads | menu `recording_threads` | nat-menu (the native program reads `DARNER_SUBRENDER_WORKERS` at its start; the row has to hand it over) |
| Narrow bake waits | menu `bake_flush_narrow` | always so, nothing to change: such work waits for its own textures only |

### Fixes of the game's code

| Row | Setting key | Native program |
| --- | --- | --- |
| Rain fog fix | menu `rain_range` | nat-menu (the native program reads `DARNER_RAIN_FIX` at its start; the row has to hand it over) |
| Record set guard | menu `record_guard` | nat-menu (the native program reads `DARNER_RECORD_GUARD` at its start; the row has to hand it over) |
| Step over game checks | menu `skip_title_asserts` | works (`rows::set`, at once): `DARNER_SKIP_TITLE_ASSERTS`, `darner-loader/src/crash.rs` |

## Trainer

Cards, one a section; Enter opens its page. Each option can have a hotkey (keys or pad). 111 options in all; the engine part is missing in the native program as a whole (`trainer.rs`, `trainer/`, `scripthook.rs`).

| Row | Setting key | Native program |
| --- | --- | --- |
| Player | `invincible`, `heal` (action), `infinite_stamina`, `ragdoll` (action), `no_ragdoll`, `no_fall_damage`, `infinite_focus`, `fast_regen`, `proofs` (action), `bulletproof`, `fireproof`, `explosion_proof`, `stagger_proof`, `never_drown`, `super_strength`, `visibility` (action), `see_through`, `invisible`, `noclip`, `fly`, `all_off` (action) | nobody |
| Weapons | `infinite_ammo`, `damage` (action), `one_hit_kill`, `more_damage`, `fire_ammo`, `explosive_ammo`, `no_weapon_wear`, `clean_weapon` (action) | nobody |
| Vehicle | `fix_vehicle` (action), `flip` (action), `auto_flip`, `boost` (action), `stop_vehicle` (action), `freeze_vehicle`, `refuel` (action), `make_filthy` (action), `invincible_vehicle`, `auto_repair`, `no_dents`, `tyres_never_burst`, `always_clean`, `infinite_fuel`, `unlimited_nitrous`, `engine` (action), `lights` (action), `doors` (action), `hazards` (action), `sirens` (action), `lock_vehicle` (action), `neon`, `invisible_vehicle`, `seatbelt`, `radio_next` (action), `remove_tracker` (action) | nobody |
| Police | `clear_wanted` (action), `wanted` (action), `wanted_up` (action), `max_wanted` (action), `never_wanted`, `police_ignore`, `everyone_ignores`, `no_random_police`, `suspect` (action), `suspect_up` (action), `suspect_down` (action), `lock_suspect_stars` | nobody |
| World | `time_of_day` (action), `sync_clock`, `weather` (action), `weather_rain` (action), `wind` (action), `weather_cycle` (action), `waves` (action), `sea_level` (action), `area_clear` (action), `no_people`, `no_traffic`, `keep_area_clear`, `reveal_map` (action), `nuke_waypoint` (action) | nobody |
| Teleport | `waypoint` (action), `auto_waypoint`, `objective` (action), `nearest_road` (action), `nearest_vehicle` (action), `forward_5` (action), `go_back` (action), `save_position` (action), `load_position` (action) | nobody |
| Money | `add_cash` (action), `add_cash_10k` (action), `add_cash_100k` (action), `add_cash_1m` (action) | nobody |
| Character | `switch_character` (action), `jason_profile` (action), `lucia_profile` (action), `wetness` (action), `wet_all` (action), `wet_skin` (action), `wet_hair` (action), `wet_clothes` (action), `dry_off` (action), `hide_me` | nobody |
| Camera & HUD | `fly_camera` (action), `free_camera`, `hide_hud`, `night_vision`, `screen_look_next` (action) | nobody |
| Story | `skip_cutscenes`, `auto_skip_fail` | nobody |
| Spawn | 22 classes of vehicle | nobody |
| Weapons to give | 11 classes and 4 loadouts | nobody |
| Bound hotkeys | every option with a hotkey | nobody |
| Don't tempt me | trainer.ini | nobody |

## Online

Needs `darner-coop`, `darner-mp` in the native program. Settings: `online\menyooConfig.ini`.

| Row | Setting key | Native program |
| --- | --- | --- |
| The session's state, shown while one is on | Status, Mission, TpHost, VoteSkip, Error, FarAway | nobody |
| Hosting and joining | HostStory, PartySize, HostFreeRoam, CopyInvite, CopyLan, Leave, JoinCode, JoinPassword, Open | nobody |
| Players & teleport | NoSession, TpFriend, Ride, TpObjective, SummonAll, SendInvite, AcceptInvite, Player | nobody |
| A player's page | PlayerInfo, Partner, TpTo, Board, Kick, Ban | nobody |
| Session options | Name, Uid, CopyUid, Public, LobbyName, Password, MaxPlayers, FriendlyFire, Passive, SharedWanted, AcceptSummons, Traffic | nobody |
| Chat | Say, Quick | nobody |
| Party modes | Chaos, Race, Tag, Spooner | nobody |
| Advanced network | Transport, Nat, Upnp, Ipv6, Stun, Region, Probe, Relay, Recent, ClearRecent, FairPlay, AutoTp, VehCap, NpcCap, LocalRelay, LocalRoom, DirectHost, CopyV6, JoinAddr, PasteJoin, ScanLan, Lan | nobody |
| Public & lan lobbies | Refresh, Browser, Room | nobody |

## The bar under every tab and its menus

| Row | Setting key | Native program |
| --- | --- | --- |
| Profile: the profiles, add a profile, switch | profiles in the data folder | works; a restart with the other profile |
| Settings: import, export | `share.rs` | nat-menu |
| Settings: import and export controls | `share.rs` | nat-menu |
| Settings: auto-detect run again, with its list and UNDO | `rig` | nat-menu (needs the card and processor facts of `rig`) |
| Settings: reset all to play defaults | all rows | nat-menu |
| Save data: import a save (list), export the save | data folder | works (`src/player/`) |
| Shaders: preload and restart | `look.preload` | works: looks for what is missing at the next start |
| Shaders: clear and restart | `look.clear_shaders` | works: compiled pipelines only |
| Zip logs for a bug report | `darner zip-logs` | works; on the bar, and a row under Folders in both views |
| Close |  | nat-menu |
| Save changes |  | nat-menu |
| Save and restart, save and close the game |  | works |

## Tools (T; More actions)

| Row | Setting key | Native program |
| --- | --- | --- |
| Quick tools: undo, redo, pin, revert, reset section, menu scale, original toolbar, return |  | nat-menu |
| Hold V: the menu hidden; hold B: compare with the last edit |  | nat-menu |
| Settings advisor: 7 goals, apply now |  | nat-menu |
| Settings advisor: 7 goals, run benchmark; plan page; results page | `optimise`, `route`, `bench_run.rs` | the run works (`scene::bench::ready` and `results`): measured at three places instead of along a flight, the winner is not saved as a slot. The menu's pages: nat-menu |
| Profiles: 6 slots (save, load, rename, duplicate, restore session, before a test, earlier session, import, export) | `GraphicsProfiles\profile-N.ini` | nat-menu |
| Changed settings: each with its opening value |  | nat-menu |
| About |  | nat-menu |

## The menu itself

| Row | Setting key | Native program |
| --- | --- | --- |
| Tabs (Q, E; LB, RB), mouse, wheel, search (/), Expert switch, value lists, reset row and reset tab with its question, notes |  | nat-menu |
| Text box with its own keyboard |  | nat-menu |
| Now card: fps, card use, memory; Restart card |  | nat-menu |
| Live scene window in the menu | the overlay's hole over the game | nat-menu |
| Move the menu (Ctrl + arrows, View + cross), left or right column | menu `menu_position` | nat-menu |
| 12 languages | `locales/*.json` | nat-menu (the texts are Darner's files; the native program has no language code yet) |
