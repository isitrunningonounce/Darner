# Notices and credits

Darner is free software under the **GNU General Public License, version 3 or later** ([LICENSE](LICENSE)). This file is the one place where the projects Darner's code comes from are named. Elsewhere in the code and docs they are called "the original base", "an earlier fork" or "an earlier project".

## Where the code comes from

- **The original base:** the `larp` source by CNF, commit `1c2a608` (GPL-3.0-or-later).
- **The new base (branch `base-next`):** LarpCity, `github.com/larpcity/larp`, branch `main` at commit `0fb659f67` (GPL-3.0-or-later), which was built on the original base. Darner renamed it (crates, program, folders and `DARNER_*` switches) and carries its own changes on top.
- **The water transmission safeguards** (`shaders/replace/6871d6e4b3ac9a10.compute.hlsl`: non-finite sums skipped, slice writes guarded, the extrema vote limited to marching lanes): by GCSC666 (Water Test W1), taking selected numerical safeguards by GIMZZY from funk-larp v1.5.2 (`github.com/funkyraptorzz/funk-larp`, GPL-3.0-or-later).
- **Earlier Darner:** the Darner `main` line on git.gtahub.st/TrustNo1/Darner (GPL-3.0-or-later). Its features are ported onto the new base as listed in [CARRY.md](CARRY.md).
- **Earlier forks named by commit in code comments:**
  - VIctory by Marvisak and contributors, `github.com/Marvisak/VIctory` (GPL-3.0-or-later), and these forks of it:
    - VIctory-xmem (lobomfz)
    - victory-8gb (CuteBooty)
    - VIctory-Hydra (ToLIManl)
    - ReVIctory (staticman256)
    - DexNom's VIctory
    - VIctory-RTX
    - longroad
  - Commits by cool_fox and Bruno Magalhães in VIctory.
  - FoxHound.
- The **empty record pool guard** (`heap_events::record_rebuilt`: a 48-byte record rebuild waits while the title's record pool has no free record, instead of writing at address 0) follows a mitigation by LinkoArts (commit e0d4488) and Jaxe, from a larp issue report (#6419); ported by GCSC666 (PR #1132).
- **Vodka** by skuza, `git.gtahub.st/skuza/vodka` (GPL-3.0-or-later), another fork of the new base on the same game build: the crowd and traffic density hooks and their scaling (`darner_hle::population`); the draw distance that scales object detail distance, grass detail distance and small object cull size together (`darner_game::settings::draw_distance_value`); the heat haze left out on its own, the early composites' and scattering programs' patterns (`darner_shader::emit::postfx`); the RCAS sharpener after DLSS (`darner_gpu::sharpen`); the AVX2 in-place copy path and `rep movsq` bulk copy (`darner_gpu::safecopy`, `DARNER_SAFECOPY_AVX2`); the four-part split of large indirect dispatches that covers the final gather at native 4K (`darner_gpu::indirect::SPLIT`); the thick 3D texture layout where each depth slab holds the whole mip chain, as addrlib lays it out (`darner_formats::texture`), from its pull request 991 by oVolkra (`github.com/skuza-oss/vodka`), itself after LarpCity pull request 4123.
  - **Frame Warp** (`darner_gpu::dlss::framewarp`: the camera prediction, the mirrored edge margin, the DLSS frame generation pairing with its bidirectional distortion field, the guards and resets, the reach setting and the status) and the **Reflex** changes (`darner_gpu::reflex`: Reflex on while DLSS frame generation runs, NVAPI only on an NVIDIA card, the presenting frame cleared after each present): ported from Vodka by skuza, `git.gtahub.st/skuza/vodka` (also `github.com/skuza-oss/vodka`, GPL-3.0-or-later). Its Frame Warp is adapted from **tomk134's vodka-fw**, <https://github.com/tomk134/vodka-fw> (GPL-3.0-or-later): Build 21, commit `0ede3b2` (<https://github.com/tomk134/vodka-fw/blob/0ede3b2/patches/vodka-v0.7.3-framewarp.patch>: the stick velocity predictor, the mouse slow-pan smoother, warp timing normalization, the slow-turn fade, the eased calibrator weight and the enabled-mode defaults) and the fw4 patch at `02792df` (<https://github.com/tomk134/vodka-fw/tree/02792df2492a711c77b4903384f251dcb30741f6>: the camera controls, mirrored margins and field). Thanks to tomk134 (`tomgks#1371` on Fluxer). The online axis calibrator and trust gate come, by Vodka's credits, from `chasmlol/reflex2-framewarp-reshade`.
  - The **ray-traced local shadow** fix at medium and above (`shaders/replace`: the seven programs of the shadow-mask atlas; `darner_shader` `by_hash/code.rs`, `whole.rs`, `tests/shadow_atlas.rs`): the atlas layout the lighting reads, and the tile classifier in lane pairs (megafist-dragon's report there; the paired route is nerofrizzy's, Whiskey).
  - The **mirror makeup** fix (`darner_shader` `emit/lower.rs`: `color_outputs`, `by_hash/bounded_scalar_reads.rs`): compact pixel exports go to the enabled render targets, and the decoration blur's table reads stop at their view (iPixzl's, larp #3260 and #3261).
  - Console sampling and tile rules (`darner_shader` `emit/by_hash/`): far lamp profiles as **cube arrays** (`cube_arrays.rs`, PandaChanMan), **rounded point samples** of the sun shadow's pyramid (`rounded_point_samples.rs`, larp-more-better PR #4426 through recompdev/tequila), the sun's tiled shadows in lane pairs (nerofrizzy/Whiskey), the fog tile bounds (`fog_tile_bounds.rs`, geektechniquestudios, larp #2998), the water reflections' resolve at full resolution (Nerr/larp-nerr), the reflections' wider texel cache (`lds_bytes.rs`), and four idle group-memory reads (larp #3531, #4059).
  - The thick 3D address tests in `darner-formats` (`thick_3d_full_chain_matches_gfx10_slab_addresses`, `thick_3d_bc_blocks_match_gfx10_at_the_far_corner`), ported with Vodka 0.7.1's slab layout by GCSC666 (PR #1122): the slab addresses from larp issue #3845 and Altroo's compiled addrlib case from larp issue #4123.
  - The **DLSS 5 neural rendering HDR10 bridge** (`darner_gpu::dlss::neural`, `neural.hlsl`: PQ/BT.2020 encoded to an 8-bit proxy around paper white, the model's change resolved back into the HDR10 picture, capped at 2x lift), from Vodka 0.7.5, ported by GCSC666 (PR #1124).
  - Five **faster replacement programs** (`shaders/replace`): the tiled cascade shadows (`191ecaed66eea3b1`: jstBRA, larpcity/larp #5603, and ly05010419, Vodka #939), the final gather's two forms, the lighting history and the material masks (`2dc364df5d3278b8`, `940c2635dc1312f4`, `34fb51b8a0312e82`, `f0c91b4d2578f5bf`: Vodka 0.7.2, with nerofrizzy's Whiskey), the last four with their views read from the descriptor heap and the third with Darner's reflection history test.
  - **Tables' constants as root constant buffers** (`darner_shader` `HostShader::rooted`, `darner_gpu::draw`): the idea, the choice of views and the shares of the root signature are those of Vodka 0.7.2's promoted bindings, with nerofrizzy's Whiskey; the binding through Darner's table lists is our own.
  - **Textures moved out of nearly empty heaps** (`darner_gpu::mips` `compact`, `darner_gpu::texheap` `sparse` and `relocate`, `d3d12ma/shim.cpp`): after LarpCity pull request 5691 (`github.com/larpcity/larp`, GPL-3.0-or-later) as Vodka carries it; the pass here is a smaller one of our own.
  - **Rain in free roam** (`apps/darner` `rain.rs`, `DARNER_WEATHER=rain`): the rain fix of Enlil (GPL-3.0-or-later), based on KetcappDev's Universal Rain Fix (MIT), in kGierek's rebase, from Vodka 0.8.1.
  - **Script calls on a missing object** (`darner_loader` `script_null.rs`, `DARNER_SCRIPT_NULL`): the place, the stack's layout and the way back in are those of Vodka 0.8.1's `parachute_guard.rs`; made to cover every call whose answer is tested next.
  - **Legacy multiplies without their rule where no class test reads them** (`darner_shader` `emit/bitcode/fastfp.rs` `relax_products`, `DARNER_CLASS_CONE`): Vodka 0.8.1's `relax_class_products` and one-sided products.
  - **The idle upscaler given back under Ray Reconstruction** (`darner_gpu::dlss` `sr_idle.rs`, `DARNER_DLSS_KEEP_SR`): after Vodka 0.8.1's `release_idle`.
  - The **AMD ray query and branch guards**: a ray query's committed triangle is read only behind a committed hit, in the translator (`darner_shader::emit::rayquery`) and in thirteen replacement shaders (Vodka 0.8.0, #2060 by slashkeyvalue and ddxsuperman, ported there by FrancescoGrazioso; #3699 by Vados2343 with LiquidChrist's analysis), and on AMD cards branches are written on the plain condition (`emit/bitcode/opt.rs`, `branch_on_plain_conditions`: iceboerg00, LeagueRaINi and VGLALALA, for every shader by silverspell03 in #3969).
- **Shader translator speedups** (`darner_shader`): ported from DropItLikeItsHot's larp line (`RicerBoy/DropItLikeItsHot`, GPL-3.0-or-later). The fast float lowering (`DARNER_FAST_FP`: `emit/bitcode/fastfp.rs`, its hooks in `emit/lower.rs`) is its hand port of Vodka 0.6.1 by skuza (`github.com/skuza-oss/vodka`, commit `a3afc7a`, GPL-3.0-or-later: the `fast` flags outside the strict cone, with Vodka's water foam fix and its strict position and depth cone); the clip and cull distances in the strict cone are DropItLikeItsHot's. The extra clean-up passes (`DARNER_OPT_MORE`: `emit/bitcode/opt/more.rs` and `more/`, their tests and the interpreter of random programs) are its hand port of ten of Vodka 0.6.1's translator passes (`collapse_invariant_wave_waterfalls`, `coalesce_raw_loads`, `rewrite_interval_scan_loops`, `hoist_heap_handles`, `fold_uniform_wave_reads` with `wave_uniform_set`, `narrow_raw_loads`, `fold_simple_diamonds` (after OceanDrive `73a5cfdb78`), `merge_linear_blocks`, `simplify_select_trees`, `dedup_barriers`), with DropItLikeItsHot's stricter conditions (loops that lanes leave apart, heap handles moved only on an index alike there, address bounds proved without the host's tables, the lookup loop shared over the lanes that run); the bounds they use (`upper_bound`) come there from LarpCity pull request 272 by uwutaube. The wide scalar and global loads (`DARNER_SMEM_VEC`: `emit/lower.rs` `raw_load_dwords`, and its card test) are by sozialamt, from pull request 354 on `RicerBoy/DropItLikeItsHot` (GPL-3.0-or-later).
- **The camera's turn limit** (`darner_game::hooks::Hooks::turn_limit`, fast-turn motion vectors): found by SASKOMANDO in SAS CNF LARP LAUNCHER 1.4.2 (GPL-3.0, its `sas` branch, `3c3ed03`); taken as the patch in LarpCity pull request 3362 by moistman7 (`github.com/larpcity/larp`, GPL-3.0-or-later).
- **Xbox impulse triggers** (`darner_hle::impulse`): ImpulseTriggersVI by okone1995, `github.com/okone1995/ImpulseTriggersVI`, commit `5256d9d` (GPL-3.0): the vehicle feedback model and its defaults, the script functions it reads and the way their handlers are recognised; its call context layout is adapted there from gta6master (MIT, Copyright (c) 2026 gta6master contributors).
- **The trainer** (`darner_hle::trainer`, F1 > Trainer): **worldsmith by worldsmithh** and the worldsmith contributors, WorldSmithTrainerVI, `git.gtahub.st/WorldSmith/WorldSmithTrainerVI` (GPL-3.0-or-later): its options, the script functions each one calls with their arguments, flags and values, and the script-function hashes it names (each matched against build 1.0.2.1 here). Its attribution notice, kept as its section 7(b) additional term asks:
  > worldsmith (this menu, its features, its loader, its installer scripts, and the addresses, signatures and methods worked out for it) is by **worldsmithh and the worldsmith contributors** (<https://git.gtahub.st/WorldSmith/WorldSmithTrainerVI>). Banner, logo and menu theme art by **Cavs**. Licence: GPL-3.0-or-later. Code and facts it takes from other projects keep their own credits and licences, named in the code and in the README.
  >
  > Additional term (GPL-3.0 section 7(b): preservation of author attributions): every copy, fork, port, translation, adaptation or other work that takes code, addresses, signatures, methods or texts from this source must keep this notice and must visibly credit **"worldsmith by worldsmithh"** (and **Cavs** where the art is used) in its documentation and in its about / credits text, including any in-game credits screen.

  No art of it is used. The script-function hashes it lists come, by its own data file, from the VISE project's published natives list for build 1.0.2.1.
- **The trainer's weapon list** (`darner_hle::trainer::weapons`, F1 > Trainer > Weapons): the weapons' names, their ids and their classes are taken from the `names.json` catalogue and weapon cards shipped with **Menyoo DX12** by joeplenty (<https://github.com/joeplenty/menyoo-dx12>, release v4.1.3); Menyoo's source (`src/hook.rs`) showed the route a weapon is given by: the weapon inventory's add with the weapon id (weapons the title refuses to add are left out). Its address and arguments in this build were found on the title for Darner, and no Menyoo code is included.
- **Online** (`darner_mp`, `darner_mp_relay`, `darner_coop`, F1 > Online): **Menyoo DX12** by joeplenty, <https://github.com/joeplenty/menyoo-dx12>, release v4.3.2 (MIT, Copyright (c) 2026 joeplenty; the licence is in each crate's `LICENSE-MIT`). `crates/darner-mp` is its `menyoo-mp-proto` crate and `crates/darner-mp-relay` its `menyoo-relay` crate (the MYCP v3 and MYRL v1 wire protocol, room codes and relay), renamed. `crates/darner-coop` is its multiplayer as its zero-cheats Online build (`coop-standalone`) has it: `src/coop.rs` whole (one of its tests marked to be skipped in the Online build, which has no cheats for it to turn on), and the items of `src/hook.rs`, `src/trainer.rs`, `src/config.rs` and `src/names.rs` that the multiplayer reaches, unchanged, with `build.rs`'s address-table packing and that release's address table for build 1.0.2.1 (`rvas-1.0.2.1.json`, decoded from its `dxgi.dll`). Darner's own parts are `darner_tick.rs` (the multiplayer's game-thread step, run from Darner's script update instead of a patched call), `darner_config.rs`, `src/shim.rs` (stand-ins for Menyoo's menu, overlay, plugins and scripts, which are left out) and the F1 tab. A Darner player and a Menyoo DX12 player can be in one session; the room-code host uses Menyoo DX12's public relays.
- **Achievements** (`darner_hle::achievements`, `darner_gpu::overlay::hub`): **Meritline** by SumoNoir (iamdopamine), <https://github.com/iamdopamine/Meritline>, commit `5659723` (MIT, Copyright (c) 2026 SumoNoir): reading the title's achievement progress updates on their way to its HTTP library, and the JSON reader for them; the pause menu entries (the addresses of the title's menu code, cloning its Settings entry and the checks on it, the text lookup for the new entries and how a confirm on them is recognised); the achievements page's layout; the progress file's format; the gamerscore of each achievement and the short names in its catalogues. The descriptions are written for Darner. The achievements' pictures are its icons, used with its owner's permission: they are not in this repository (it holds no binary files). Get `1.png` to `54.png` from <https://github.com/iamdopamine/Meritline/tree/main/icons> and see `docs/achievements.md` for where they go. The page's background picture is its `src/pause-hub-background.rgb` (kept outside the repository the same way, as `background.png`), and the page's Xbox and PlayStation button pictures are its `prompts/xb_*.rle` and `ps_*.rle` (A, B, LB, RB), kept as text in `darner_gpu::overlay::hub_glyphs`. The pause menu entry's trophy (its `src/trophy_normal.rgba` and `trophy_focus.rgba`, kept as text) and how it is made and shown (the title's texture factory, a dictionary of its own registered in the title's texture store, the icon widget's dictionary and key) are its as well, in `darner_hle::achievements::pause::trophy`.
- **Behavioural reference:** XCL by ivall and contributors, `github.com/ivall/xcl` (GPL-2.0-only). It was used as a reference for behaviour; no XCL code is included.
- **Other forks of the base credited upstream:** larp-amd (iceboerg00, Bov3rs), VIda-LARP (Zelbrad), larp-amd-linux (StormicK, MrStuffnStuff).

## Contributors credited by the new base

- **Core reviewers, GPU, shaders, memory and stability:**
  - vanya890, ZerefDragnee1l, Kal0s-design, weidana678-star, snakeed, erdtreefaithful, yyc160
  - kadiratesdev, ambrosia-works, Lakanya, smacket-dev, prikhi, SteamEngineAmur, ExzoTikStyle
  - unluckiestly, mikakod, az1111mb, HolyRoses, DriifterSelf, Logan1h, iws322112, rtho782, kirksw
- **AMD RDNA debugging:** Dyll-Dot, Skilletz-ttv, Spo7ty.
- **Linux, SteamOS and Proton:** cadae, r32601366.
- **Controls, input, ultrawide, UI and localisation:**
  - greedtv92, IndianStalker, Kassadd, 860776819, Logard0, Lynat1k
  - Wraithstalker90, H-Bole, Magn-coder, SheppardX, Omnicrash, compl3xity1337
- **AmericasLauncher runner entry:** u/xI_AM_AFRICAx.

## Protocol references

- **DualSense haptics over Bluetooth** (`gameinput/playstation.rs`, `bt_haptics_report`): the
  output report layout follows SAxense by Sdore (https://apps.sdore.me/SAxense, MPL-2.0). No
  code was copied; the report is written from its description.
- **NVIDIA Reflex Frame Warp** (`darner_gpu::dlss::framewarp`): the runtime's NGX feature
  number, its parameter names and the order of its two cameras follow reflex2-framewarp-reshade
  by chasmlol (`github.com/chasmlol/reflex2-framewarp-reshade`, MIT, Copyright (c) 2026
  chasmlol). No code was copied; Darner's pass is its own.

Darner's own contributors are in the git history.

## Third-party files not in this repository

These are redistributable SDK files that a release package supplies; each stays under its own licence:
- the D3D12 Agility SDK
- NVIDIA DLSS and Streamline
- AMD FidelityFX (FSR)
- SDL3 (zlib licence; the official libsdl-org Windows build, `SDL3.dll` beside `darner.exe` in the release package)

NVIDIA's Frame Warp runtime (`nvngx_latewarp.dll`) is in no package: it is in no public NVIDIA
SDK yet, so Darner neither ships nor downloads it. A player who wants Frame Warp supplies their
own copy.

The repository holds no game files, code or assets.
