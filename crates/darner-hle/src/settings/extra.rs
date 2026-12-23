//! The new look's rows for what the layer reads at its start from
//! elsewhere than the settings file: the start options kept in the menu's
//! own file (read by `darner run` before the title starts, the environment
//! and the command line going first), the mouse and camera lines of
//! `controls.ini` (read by `crate::modules::gameinput`), and NVIDIA's
//! shader heap (read at the start, set by `darner nv-profile` as
//! Administrator).

use std::sync::Mutex;

use super::State;
use super::menu;
use crate::modules::gameinput::mouse;

/// Where a start option is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Store {
    /// The menu's own file, by its key.
    Menu,
    /// `controls.ini`, by its key.
    Controls,
}

/// A row the layer takes at its next start.
pub(super) struct Start {
    pub(super) key: &'static str,
    pub(super) store: Store,
    /// Its values as kept and the message key of each one's name (or the
    /// name itself when it has no key); the first is the default.
    pub(super) values: &'static [(&'static str, &'static str)],
    /// The variable or option of the command line that goes first.
    pub(super) first: Option<&'static str>,
}

const OFF_ON: &[(&str, &str)] = &[("0", "menu.choice.off"), ("1", "menu.choice.on")];

/// The preload's worker counts the menu offers, auto first.
pub const PRELOAD_WORKERS: &[(&str, &str)] = &[
    ("", "menu.choice.auto"),
    ("1", "1"),
    ("2", "2"),
    ("4", "4"),
    ("6", "6"),
    ("8", "8"),
    ("12", "12"),
    ("16", "16"),
    ("24", "24"),
    ("32", "32"),
];
const ON_OFF: &[(&str, &str)] = &[("1", "menu.choice.on"), ("0", "menu.choice.off")];

/// A part of the stats panel: shown (the default) or hidden.
const SHOWN_HIDDEN: &[(&str, &str)] = &[("1", "look.value.shown"), ("0", "look.value.hidden")];
/// Darner's stages of a renderer switch (F1 > Advanced): 2 first, its default.
const STAGES: &[(&str, &str)] = &[("2", "2"), ("1", "1"), ("0", "look.advanced.stage_off")];

/// MAP KEY SPEED's values (`DARNER_KEY_STICK_MENU`): the default (0.5) first.
pub const MAP_KEY_SPEEDS: &[(&str, &str)] = &[
    ("", "look.map_key_speed.default"),
    ("0.25", "0.25"),
    ("0.4", "0.4"),
    ("0.75", "0.75"),
    ("1", "look.map_key_speed.full"),
];

/// KEY PRESS STRENGTH's values for LT and RT (`gameinput::strength`, percent): every
/// whole percent, full (100, as before) first.
const KEY_STRENGTHS: &[(&str, &str)] = &[
    ("100", "100%"), ("99", "99%"), ("98", "98%"), ("97", "97%"), ("96", "96%"), ("95", "95%"), ("94", "94%"), ("93", "93%"), ("92", "92%"), ("91", "91%"),
    ("90", "90%"), ("89", "89%"), ("88", "88%"), ("87", "87%"), ("86", "86%"), ("85", "85%"), ("84", "84%"), ("83", "83%"), ("82", "82%"), ("81", "81%"),
    ("80", "80%"), ("79", "79%"), ("78", "78%"), ("77", "77%"), ("76", "76%"), ("75", "75%"), ("74", "74%"), ("73", "73%"), ("72", "72%"), ("71", "71%"),
    ("70", "70%"), ("69", "69%"), ("68", "68%"), ("67", "67%"), ("66", "66%"), ("65", "65%"), ("64", "64%"), ("63", "63%"), ("62", "62%"), ("61", "61%"),
    ("60", "60%"), ("59", "59%"), ("58", "58%"), ("57", "57%"), ("56", "56%"), ("55", "55%"), ("54", "54%"), ("53", "53%"), ("52", "52%"), ("51", "51%"),
    ("50", "50%"), ("49", "49%"), ("48", "48%"), ("47", "47%"), ("46", "46%"), ("45", "45%"), ("44", "44%"), ("43", "43%"), ("42", "42%"), ("41", "41%"),
    ("40", "40%"), ("39", "39%"), ("38", "38%"), ("37", "37%"), ("36", "36%"), ("35", "35%"), ("34", "34%"), ("33", "33%"), ("32", "32%"), ("31", "31%"),
    ("30", "30%"), ("29", "29%"), ("28", "28%"), ("27", "27%"), ("26", "26%"), ("25", "25%"), ("24", "24%"), ("23", "23%"), ("22", "22%"), ("21", "21%"),
    ("20", "20%"), ("19", "19%"), ("18", "18%"), ("17", "17%"), ("16", "16%"), ("15", "15%"), ("14", "14%"), ("13", "13%"), ("12", "12%"), ("11", "11%"),
    ("10", "10%"), ("9", "9%"), ("8", "8%"), ("7", "7%"), ("6", "6%"), ("5", "5%"), ("4", "4%"), ("3", "3%"), ("2", "2%"), ("1", "1%"),
];

/// VIBRATION's strengths (`gameinput::vibration`, percent): every whole percent,
/// full (100, as before) first, down to 0 (none).
const VIBRATION_STRENGTHS: &[(&str, &str)] = &[
    ("100", "100%"), ("99", "99%"), ("98", "98%"), ("97", "97%"), ("96", "96%"), ("95", "95%"), ("94", "94%"), ("93", "93%"), ("92", "92%"), ("91", "91%"),
    ("90", "90%"), ("89", "89%"), ("88", "88%"), ("87", "87%"), ("86", "86%"), ("85", "85%"), ("84", "84%"), ("83", "83%"), ("82", "82%"), ("81", "81%"),
    ("80", "80%"), ("79", "79%"), ("78", "78%"), ("77", "77%"), ("76", "76%"), ("75", "75%"), ("74", "74%"), ("73", "73%"), ("72", "72%"), ("71", "71%"),
    ("70", "70%"), ("69", "69%"), ("68", "68%"), ("67", "67%"), ("66", "66%"), ("65", "65%"), ("64", "64%"), ("63", "63%"), ("62", "62%"), ("61", "61%"),
    ("60", "60%"), ("59", "59%"), ("58", "58%"), ("57", "57%"), ("56", "56%"), ("55", "55%"), ("54", "54%"), ("53", "53%"), ("52", "52%"), ("51", "51%"),
    ("50", "50%"), ("49", "49%"), ("48", "48%"), ("47", "47%"), ("46", "46%"), ("45", "45%"), ("44", "44%"), ("43", "43%"), ("42", "42%"), ("41", "41%"),
    ("40", "40%"), ("39", "39%"), ("38", "38%"), ("37", "37%"), ("36", "36%"), ("35", "35%"), ("34", "34%"), ("33", "33%"), ("32", "32%"), ("31", "31%"),
    ("30", "30%"), ("29", "29%"), ("28", "28%"), ("27", "27%"), ("26", "26%"), ("25", "25%"), ("24", "24%"), ("23", "23%"), ("22", "22%"), ("21", "21%"),
    ("20", "20%"), ("19", "19%"), ("18", "18%"), ("17", "17%"), ("16", "16%"), ("15", "15%"), ("14", "14%"), ("13", "13%"), ("12", "12%"), ("11", "11%"),
    ("10", "10%"), ("9", "9%"), ("8", "8%"), ("7", "7%"), ("6", "6%"), ("5", "5%"), ("4", "4%"), ("3", "3%"), ("2", "2%"), ("1", "1%"),
    ("0", "0%"),
];

/// The step keys' steps: 5 % (the default) first.
const STRENGTH_STEPS: &[(&str, &str)] = &[("5", "5%"), ("1", "1%"), ("2", "2%"), ("10", "10%"), ("20", "20%"), ("25", "25%")];

/// Darner's PRESETS row (`super::picture`): CUSTOM, then from the most
/// frames to the best picture.
const PICTURE_PRESETS: &[(&str, &str)] = &[
    ("custom", "look.start.picture_preset.custom"),
    ("ultra", "look.start.picture_preset.ultra"),
    ("low", "look.start.picture_preset.low"),
    ("medium", "look.start.picture_preset.medium"),
    ("high", "look.start.picture_preset.high"),
    ("veryhigh", "look.start.picture_preset.veryhigh"),
    ("max", "look.start.picture_preset.max"),
];

/// Darner's TEXTURE LOD BIAS values (`darner_gpu::mip_bias`): off (the
/// title's own), NVIDIA's advice for the upscaler, its softer form, or an
/// offset.
const MIP_BIASES: &[(&str, &str)] = &[
    ("", "menu.choice.off"),
    ("auto", "look.start.mip_bias.auto"),
    ("auto-soft", "look.start.mip_bias.auto_soft"),
    ("-3", "-3.00"),
    ("-2.75", "-2.75"),
    ("-2.5", "-2.50"),
    ("-2.25", "-2.25"),
    ("-2", "-2.00"),
    ("-1.75", "-1.75"),
    ("-1.5", "-1.50"),
    ("-1.25", "-1.25"),
    ("-1", "-1.00"),
    ("-0.75", "-0.75"),
    ("-0.5", "-0.50"),
    ("-0.25", "-0.25"),
    ("0", "0.00"),
    ("0.25", "+0.25"),
    ("0.5", "+0.50"),
    ("0.75", "+0.75"),
    ("1", "+1.00"),
];

/// Darner's SCREEN EFFECTS rows: the effect shown (`1`) or left out (`0`,
/// as Darner's play defaults have each); `darner run` sets the effect's
/// `DARNER_NO_...` switch from it.
const EFFECT: &[(&str, &str)] = &[("0", "menu.choice.off"), ("1", "menu.choice.on")];

/// Every start option, by its key in `LAYOUT` (`+key`).
pub(super) const STARTS: &[Start] = &[
    Start {
        key: "vehicle_auto_center",
        store: Store::Controls,
        values: &[("1", "menu.choice.on"), ("auto", "menu.choice.auto"), ("0", "menu.choice.off")],
        first: Some("DARNER_VEHICLE_AUTO_CENTER"),
    },
    Start {
        key: "sensitivity",
        store: Store::Controls,
        values: &[("1", "1"), ("0.25", "0.25"), ("0.5", "0.5"), ("0.75", "0.75"), ("1.25", "1.25"), ("1.5", "1.5"), ("2", "2"), ("3", "3")],
        first: Some("DARNER_MOUSE_SENS"),
    },
    Start { key: "invert_y", store: Store::Controls, values: OFF_ON, first: Some("DARNER_MOUSE_INVERT_Y") },
    // KEY PRESS STRENGTH (live, kept in `controls.ini`): how hard keys press LT and RT.
    Start { key: "lt_strength", store: Store::Controls, values: KEY_STRENGTHS, first: None },
    Start { key: "rt_strength", store: Store::Controls, values: KEY_STRENGTHS, first: None },
    Start { key: "strength_step", store: Store::Controls, values: STRENGTH_STEPS, first: None },
    // VIBRATION (live, kept in `controls.ini`): the motors' strengths and the
    // switches of what makes the pads vibrate (`gameinput::vibration`).
    Start { key: "vibration_strength", store: Store::Controls, values: VIBRATION_STRENGTHS, first: None },
    Start { key: "trigger_vibration_strength", store: Store::Controls, values: VIBRATION_STRENGTHS, first: None },
    Start { key: "vibration_game", store: Store::Controls, values: ON_OFF, first: None },
    Start { key: "vibration_braking", store: Store::Controls, values: ON_OFF, first: None },
    Start { key: "vibration_traction", store: Store::Controls, values: ON_OFF, first: None },
    Start { key: "vibration_shifts", store: Store::Controls, values: ON_OFF, first: None },
    Start { key: "vibration_damage", store: Store::Controls, values: ON_OFF, first: None },
    Start { key: "vibration_crashes", store: Store::Controls, values: ON_OFF, first: None },
    Start { key: "vibration_landings", store: Store::Controls, values: ON_OFF, first: None },
    Start { key: "wheel_invert", store: Store::Controls, values: OFF_ON, first: Some("DARNER_WHEEL_SCROLL_INVERT") },
    // No stick acceleration for mouse (live): `crate::mousehook::linearlook`.
    Start { key: "mouse_linear_look", store: Store::Controls, values: ON_OFF, first: Some("DARNER_MOUSE_LINEAR_LOOK") },
    Start {
        key: "lmb_melee",
        store: Store::Controls,
        values: &[("0", "menu.choice.off"), ("b", "B"), ("x", "X"), ("1", "X + RT")],
        first: Some("DARNER_LMB_MELEE"),
    },
    Start {
        key: "controls",
        store: Store::Menu,
        values: &[
            ("auto", "menu.choice.auto"),
            ("mnk", "look.controls.mnk"),
            ("pad", "look.controls.pad"),
            // Darner's DUALSENSE (NATIVE): pads only, PlayStation pads read
            // beside XInput's and their prompts (`darner run`).
            ("dualsense", "look.controls.dualsense"),
        ],
        first: Some("DARNER_CONTROLS"),
    },
    Start {
        key: "prompts",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("xbox", "Xbox"), ("playstation", "PlayStation"), ("keys", "look.prompts.keys")],
        first: Some("DARNER_PROMPTS"),
    },
    Start {
        key: "ds_triggers",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("DARNER_DS_TRIGGERS"),
    },
    Start {
        key: "ds_trigger_strength",
        store: Store::Menu,
        values: &[
            ("strong", "look.intensity.strong"),
            ("medium", "look.intensity.medium"),
            ("weak", "look.intensity.weak"),
            ("off", "menu.choice.off"),
        ],
        first: Some("DARNER_DS_TRIGGER_STRENGTH"),
    },
    Start {
        key: "ds_trigger_strength_left",
        store: Store::Menu,
        values: &[
            ("same", "look.intensity.same"),
            ("strong", "look.intensity.strong"),
            ("medium", "look.intensity.medium"),
            ("weak", "look.intensity.weak"),
            ("off", "menu.choice.off"),
        ],
        first: Some("DARNER_DS_TRIGGER_STRENGTH_LEFT"),
    },
    Start {
        key: "ds_trigger_strength_right",
        store: Store::Menu,
        values: &[
            ("same", "look.intensity.same"),
            ("strong", "look.intensity.strong"),
            ("medium", "look.intensity.medium"),
            ("weak", "look.intensity.weak"),
            ("off", "menu.choice.off"),
        ],
        first: Some("DARNER_DS_TRIGGER_STRENGTH_RIGHT"),
    },
    Start {
        key: "ds_lightbar",
        store: Store::Menu,
        values: &[
            ("dynamic", "look.lightbar.dynamic"),
            ("off", "menu.choice.off"),
            ("blue", "look.lightbar.blue"),
            ("red", "look.lightbar.red"),
            ("amber", "look.lightbar.amber"),
            ("magenta", "look.lightbar.magenta"),
            ("white", "look.lightbar.white"),
        ],
        first: Some("DARNER_DS_LIGHTBAR"),
    },
    Start {
        key: "ds_haptics",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("DARNER_DS_HAPTICS"),
    },
    Start {
        key: "haptics_gain",
        store: Store::Menu,
        values: &[
            ("8", "+8 dB"),
            ("0", "0 dB"),
            ("4", "+4 dB"),
            ("6", "+6 dB"),
            ("10", "+10 dB"),
            ("12", "+12 dB"),
            ("14", "+14 dB"),
        ],
        first: Some("DARNER_HAPTICS_GAIN_DB"),
    },
    Start { key: "mfg_unlocker", store: Store::Menu, values: OFF_ON, first: Some("DARNER_MFG_UNLOCKER") },
    // Automatic (nothing kept): `darner_gpu::slfg` picks, Streamline on Windows when its files
    // are complete, else Darner's own path. Darner's path is kept as `darner`, not as the
    // variable's `ngx`: older builds showed and exported `ngx` as the row's default while the
    // automatic pick ran (`super::share`).
    Start {
        key: "fg_backend",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("darner", "look.fg_backend.darner"), ("streamline", "Streamline")],
        first: Some("DARNER_FG_BACKEND"),
    },
    Start {
        key: "perf_overlay",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("mini", "look.perf.small"), ("1", "look.perf.medium")],
        first: Some("DARNER_PERF_OVERLAY"),
    },
    Start { key: "advisor", store: Store::Menu, values: ON_OFF, first: Some("DARNER_NO_ADVISOR") },
    Start {
        key: "panel_shown",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("mini", "look.perf.small"), ("1", "look.perf.medium")],
        first: None,
    },
    Start {
        key: "panel_scale",
        store: Store::Menu,
        values: &[("50", "50%"), ("60", "60%"), ("70", "70%"), ("80", "80%"), ("90", "90%"), ("100", "100%"), ("110", "110%"), ("120", "120%"), ("130", "130%"), ("140", "140%"), ("150", "150%")],
        first: Some("DARNER_PANEL_SCALE"),
    },
    Start {
        key: "panel_corner",
        store: Store::Menu,
        values: &[
            ("top-left", "look.corner.top_left"),
            ("top-right", "look.corner.top_right"),
            ("bottom-left", "look.corner.bottom_left"),
            ("bottom-right", "look.corner.bottom_right"),
        ],
        first: Some("DARNER_PANEL_CORNER"),
    },
    Start {
        key: "panel_opacity",
        store: Store::Menu,
        values: &[("50", "50%"), ("0", "0%"), ("25", "25%"), ("75", "75%"), ("100", "100%")],
        first: Some("DARNER_PANEL_OPACITY"),
    },
    Start {
        key: "panel_color",
        store: Store::Menu,
        values: &[("black", "look.color.black"), ("plum", "look.color.plum"), ("graphite", "look.color.graphite"), ("navy", "look.color.navy"), ("petrol", "look.color.petrol"), ("forest", "look.color.forest"), ("wine", "look.color.wine"), ("violet", "look.color.violet"), ("brown", "look.color.brown"), ("midnight", "look.color.midnight")],
        first: Some("DARNER_PANEL_COLOR"),
    },
    Start { key: "panel_small_detail", store: Store::Menu, values: ON_OFF, first: Some("DARNER_PANEL_SMALL_DETAIL") },
    Start {
        key: "display_mode",
        store: Store::Menu,
        values: &[("windowed", "look.display.windowed"), ("borderless", "look.display.borderless")],
        first: Some("DARNER_DISPLAY_MODE"),
    },
    Start { key: "stretch", store: Store::Menu, values: OFF_ON, first: Some("DARNER_STRETCH") },
    // F1 > Display and info > Output: the black bars beside the pause menu and map on a wide
    // output (`darner_gpu::planes`), at once.
    Start { key: "pause_bars", store: Store::Menu, values: ON_OFF, first: Some("DARNER_PAUSE_BARS") },
    // The title's own bars above and below cutscenes (`crate::mousehook::cutscene_bars_tick`).
    Start { key: "cutscene_bars", store: Store::Menu, values: ON_OFF, first: Some("DARNER_CUTSCENE_BARS") },
    // Darner F1 rows whose code the base already has.
    Start {
        key: "dlss_preset",
        store: Store::Menu,
        values: &[("default", "look.dlss_preset.default"), ("k", "K"), ("j", "J"), ("m", "M"), ("l", "L")],
        first: Some("DARNER_DLSS_PRESET"),
    },
    Start { key: "hdr", store: Store::Menu, values: OFF_ON, first: Some("DARNER_HDR") },
    // F1 > Display and info > Output: HDR's paper white (menus and HUD) and peak brightness,
    // `DARNER_HDR_PAPER_WHITE` / `DARNER_HDR_MAX_NITS` (`darner_gpu::hdr`), from the next start.
    Start {
        key: "hdr_paper_white",
        store: Store::Menu,
        values: &[("150", "look.nits.150"), ("80", "look.nits.80"), ("100", "look.nits.100"), ("200", "look.nits.200"), ("250", "look.nits.250"), ("300", "look.nits.300"), ("400", "look.nits.400"), ("500", "look.nits.500")],
        first: Some("DARNER_HDR_PAPER_WHITE"),
    },
    Start {
        key: "hdr_max_nits",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("400", "look.nits.400"), ("600", "look.nits.600"), ("800", "look.nits.800"), ("1000", "look.nits.1000"), ("1500", "look.nits.1500"), ("2000", "look.nits.2000"), ("4000", "look.nits.4000")],
        first: Some("DARNER_HDR_MAX_NITS"),
    },
    // ReBAR: card memory the CPU writes straight into (`GPU_UPLOAD` heaps or
    // NVAPI CPU-visible memory). On by default (owner 2026-12-16).
    Start { key: "rebar", store: Store::Menu, values: ON_OFF, first: Some("DARNER_GPU_UPLOAD") },
    // Reverse ReBAR: past a line under the budget, memory goes to the PC's (`darner_gpu::rrb`). Off by
    // default; for cards well under 8 GB, holding the card under its budget (owner 2026-12-21).
    Start { key: "rrb", store: Store::Menu, values: OFF_ON, first: Some("DARNER_RRB") },
    Start {
        key: "skip_intro",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("1", "look.skip_intro.once"), ("all", "look.skip_intro.all")],
        first: Some("DARNER_SKIP_BINK"),
    },
    Start {
        key: "dark_title",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("DARNER_DARK_TITLE"),
    },
    Start { key: "map_drag_invert", store: Store::Menu, values: OFF_ON, first: Some("DARNER_MAP_DRAG_INVERT") },
    Start {
        key: "dualsense",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("1", "menu.choice.on"), ("0", "menu.choice.off")],
        first: Some("DARNER_DUALSENSE"),
    },
    Start {
        key: "stream_budget",
        store: Store::Menu,
        values: &[
            ("", "menu.value.default"),
            ("2000", "2000 MB"),
            ("2200", "2200 MB"),
            ("2500", "2500 MB"),
            ("3000", "3000 MB"),
            ("4000", "4000 MB"),
            ("5000", "5000 MB"),
            ("6000", "6000 MB"),
        ],
        first: Some("--stream-budget"),
    },
    Start {
        key: "card_budget",
        store: Store::Menu,
        values: &[("", "menu.value.default"), ("4096", "4096 MB"), ("6144", "6144 MB"), ("8192", "8192 MB"), ("10240", "10240 MB"), ("12288", "12288 MB")],
        first: Some("--card-budget"),
    },
    // Darner's F1 > Memory rows (CARRY.md row 2 and the Memory tab). Each
    // keeps Darner's variable and default; `apps/darner` `run::menu_choices`
    // hands a kept value on. Rows in [`NOT_IN_BUILD`] are shown dimmed.
    Start { key: "wc_no_back", store: Store::Menu, values: ON_OFF, first: Some("DARNER_WC_NO_BACK") },
    Start {
        key: "inplace_view",
        store: Store::Menu,
        values: &[("0", "look.inplace_view.off"), ("1", "look.inplace_view.part"), ("2", "look.inplace_view.buffers")],
        first: Some("DARNER_INPLACE_VIEW"),
    },
    Start { key: "soft_views", store: Store::Menu, values: ON_OFF, first: Some("DARNER_SOFT_VIEWS") },
    Start { key: "texture_no_wait", store: Store::Menu, values: ON_OFF, first: Some("DARNER_TEXTURE_NO_WAIT") },
    Start {
        key: "texture_pass_budget",
        store: Store::Menu,
        values: &[("auto", "menu.choice.auto"), ("8", "8 ms"), ("16", "16 ms")],
        first: Some("DARNER_TEXSPK_PASS_MS"),
    },
    Start {
        key: "ram_trim",
        store: Store::Menu,
        values: &[
            ("driver-cache", "look.ram_trim.driver_cache"),
            ("soft", "look.ram_trim.soft"),
            ("whole", "look.ram_trim.whole"),
            ("off", "menu.choice.off"),
        ],
        first: Some("DARNER_RAM_TRIM"),
    },
    Start { key: "pipeline_release", store: Store::Menu, values: ON_OFF, first: Some("DARNER_PIPELINE_RELEASE") },
    Start { key: "audio_heap_lock", store: Store::Menu, values: OFF_ON, first: Some("DARNER_AUDIO_HEAP_LOCK") },
    // Which program the game is at the next start: a Windows program of its own (`native/`), or the console's in this one.
    // `darner` reads it before anything else (`apps/darner/src/native.rs`).
    Start {
        key: "engine",
        store: Store::Menu,
        values: &[("native", "look.start.engine.native"), ("classic", "look.start.engine.classic")],
        first: Some("DARNER_ENGINE"),
    },
    // Darner's PRECOMPILE WORKERS (Tools): the workers of the next shader preload
    // (`darner preload`, `DARNER_PRELOAD_JOBS`); auto is each step's own default.
    Start { key: "preload_workers", store: Store::Menu, values: PRELOAD_WORKERS, first: Some("DARNER_PRELOAD_JOBS") },
    // Darner's F1 Lighting rows and its ray tracing rows (`super::lighting`).
    Start { key: "light_estimate", store: Store::Menu, values: super::lighting::LIGHT_ESTIMATE, first: Some("DARNER_AMBIENT") },
    Start { key: "shadow_lift", store: Store::Menu, values: super::lighting::SHADOW_LIFT, first: Some("DARNER_SHADOW_LIFT") },
    Start { key: "neutral_probe", store: Store::Menu, values: super::lighting::NEUTRAL_PROBE, first: Some("DARNER_PROBE_NEUTRAL") },
    Start { key: "reflection_estimate", store: Store::Menu, values: OFF_ON, first: Some("DARNER_AMBIENT_SPECULAR") },
    Start { key: "fog_cap", store: Store::Menu, values: super::lighting::FOG_CAP, first: Some("DARNER_AMBIENT_AIR") },
    Start { key: "water_light", store: Store::Menu, values: ON_OFF, first: Some("DARNER_WATER_LIGHT") },
    Start { key: "leave_out", store: Store::Menu, values: super::lighting::LEAVE_OUT, first: Some("DARNER_LEAVE_OUT") },
    Start { key: "distant_rt_shadows", store: Store::Menu, values: ON_OFF, first: Some("DARNER_DISTANT_RT_SHADOWS") },
    Start { key: "repainted_textures", store: Store::Menu, values: super::lighting::REPAINTED, first: None },
    Start { key: "chroma_scrub", store: Store::Menu, values: OFF_ON, first: Some("DARNER_AMBIENT_CHROMA_SCRUB") },
    Start { key: "mirror_light", store: Store::Menu, values: super::lighting::MIRROR_LIGHT, first: Some("DARNER_MIRROR_AMBIENT") },
    Start { key: "ray_tracing", store: Store::Menu, values: super::lighting::RAY_TRACING, first: Some("DARNER_MENU_RT") },
    Start { key: "hw_rt_host", store: Store::Menu, values: super::lighting::HW_RT_HOST, first: None },
    Start { key: "hw_rt_positions", store: Store::Menu, values: super::lighting::HW_RT_POSITIONS, first: None },
    Start { key: "hw_rt_compact", store: Store::Menu, values: super::lighting::HW_RT_COMPACT, first: None },
    // Darner's F1 > Frame generation and Display and info rows the base had not
    // (`darner run` sets their variables: `apps/darner/src/display_rows.rs`).
    Start { key: "fsr4_int8", store: Store::Menu, values: OFF_ON, first: Some("DARNER_FSR4_INT8") },
    Start { key: "movie_gate", store: Store::Menu, values: OFF_ON, first: Some("DARNER_MOVIE_GATE") },
    Start { key: "cutscene_gate", store: Store::Menu, values: OFF_ON, first: Some("DARNER_CUTSCENE_GATE") },
    Start { key: "force_mfg_rtx40", store: Store::Menu, values: OFF_ON, first: Some("DARNER_FORCE_MFG_RTX40") },
    Start { key: "what_limits_fps", store: Store::Menu, values: OFF_ON, first: Some("DARNER_ADVISOR") },
    Start { key: "fps_line", store: Store::Menu, values: ON_OFF, first: Some("DARNER_FPS_LINE") },
    // Darner's Stats rows: what the panel (F3) shows, at once (`DARNER_PANEL_*`).
    Start {
        key: "stats_see",
        store: Store::Menu,
        values: &[("", "look.stats_see.default"), ("25", "25%"), ("50", "50%"), ("75", "75%"), ("100", "100%")],
        first: Some("DARNER_PANEL_SEE"),
    },
    Start { key: "stats_fps", store: Store::Menu, values: SHOWN_HIDDEN, first: Some("DARNER_PANEL_FPS") },
    Start { key: "stats_game", store: Store::Menu, values: SHOWN_HIDDEN, first: Some("DARNER_PANEL_GAME") },
    Start { key: "stats_picture", store: Store::Menu, values: SHOWN_HIDDEN, first: Some("DARNER_PANEL_PICTURE") },
    Start { key: "stats_gpu", store: Store::Menu, values: SHOWN_HIDDEN, first: Some("DARNER_PANEL_GPU") },
    Start { key: "stats_gpu_temp", store: Store::Menu, values: OFF_ON, first: Some("DARNER_PANEL_GPU_TEMP") },
    Start { key: "stats_memory", store: Store::Menu, values: SHOWN_HIDDEN, first: Some("DARNER_PANEL_MEMORY") },
    Start { key: "stats_cpu", store: Store::Menu, values: SHOWN_HIDDEN, first: Some("DARNER_PANEL_CPU") },
    Start { key: "stats_specs", store: Store::Menu, values: SHOWN_HIDDEN, first: Some("DARNER_PANEL_SPECS") },
    Start { key: "stats_graphs", store: Store::Menu, values: SHOWN_HIDDEN, first: Some("DARNER_PANEL_GRAPHS") },
    Start { key: "stats_cost", store: Store::Menu, values: OFF_ON, first: Some("DARNER_PANEL_COST") },
    Start { key: "tearing", store: Store::Menu, values: ON_OFF, first: Some("DARNER_TEARING") },
    Start {
        key: "pace",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("auto", "menu.choice.auto"), ("1", "look.pace.1"), ("2", "look.pace.2"), ("4", "look.pace.4")],
        first: Some("DARNER_PACE"),
    },
    Start { key: "keep_awake", store: Store::Menu, values: ON_OFF, first: Some("DARNER_KEEP_AWAKE") },
    // F1 > Display and info > Power: the render and recording threads held at highest
    // priority (`crate::modules::recordside`); off by default (it can starve the sound threads).
    Start { key: "record_side", store: Store::Menu, values: OFF_ON, first: Some("DARNER_RECORD_SIDE") },
    // F1 > Display and info > Achievements: off, none are kept or shown and the
    // pause menu has no Achievements entry (`crate::achievements::enabled`), from the next start.
    Start { key: "achievements", store: Store::Menu, values: ON_OFF, first: Some("DARNER_ACHIEVEMENTS") },
    Start { key: "pause_entries", store: Store::Menu, values: ON_OFF, first: Some("DARNER_PAUSE_ENTRIES") },
    // F1 > Display and info > Screenshots: where the screenshot key saves
    // (`crate::modules::display`, read at each shot).
    Start {
        key: "screenshot_folder",
        store: Store::Menu,
        values: &[("darner", "look.shot_folder.darner"), ("pictures", "look.shot_folder.pictures"), ("captures", "look.shot_folder.captures")],
        first: Some("DARNER_SCREENSHOT_DIR"),
    },
    Start {
        key: "pause_idle",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("60", "look.pause_idle.60"), ("300", "look.pause_idle.300")],
        first: Some("DARNER_PAUSE_IDLE_SECS"),
    },
    Start { key: "skip_start", store: Store::Menu, values: OFF_ON, first: Some("DARNER_SKIP_START") },
    Start {
        key: "dsp_gain",
        store: Store::Menu,
        values: &[("1", "look.dsp_gain.default"), ("1.5", "1.5"), ("2", "2"), ("3", "3"), ("4", "4")],
        first: Some("DARNER_DSP_GAIN"),
    },
    // Darner's Controls rows (its F1 menu): MOUSE CAPTURE, DIRECT MOUSE AIM,
    // MAP KEY SPEED (live), ENGLISH KEYBOARD, OTHER CONTROLLERS and STADIA
    // CONTROLLER. `darner run` hands each to the next start as its variable.
    Start { key: "mouse_capture", store: Store::Menu, values: ON_OFF, first: Some("DARNER_MOUSE_CAPTURE") },
    Start { key: "menu_mouse", store: Store::Menu, values: ON_OFF, first: Some("DARNER_MENU_MOUSE") },
    // F1 as a box in the middle, or a column down the left edge (anth_iv, 12-17).
    Start { key: "menu_layout", store: Store::Menu, values: &[("middle", "look.menu_layout.middle"), ("left", "look.menu_layout.left"), ("right", "look.menu_layout.right")], first: Some("DARNER_MENU_LAYOUT") },
    Start { key: "menu_graphs", store: Store::Menu, values: ON_OFF, first: Some("DARNER_MENU_GRAPHS") },
    Start { key: "bindings_only", store: Store::Menu, values: OFF_ON, first: Some("DARNER_BINDINGS_ONLY") },
    Start { key: "wheel_hold", store: Store::Menu, values: OFF_ON, first: Some("DARNER_WHEEL_HOLD") },
    Start { key: "wheel_sensitivity", store: Store::Menu,
        values: &[("0.008", "0.008"), ("0.004", "0.004"), ("0.012", "0.012"), ("0.016", "0.016"), ("0.024", "0.024")],
        first: Some("DARNER_WHEEL_SENS") },
    Start { key: "map_drag_sensitivity", store: Store::Menu,
        values: &[("2.5", "2.5"), ("0.5", "0.5"), ("1", "1"), ("5", "5"), ("10", "10")],
        first: Some("DARNER_MAP_DRAG_SENS") },
    Start { key: "native_mouse", store: Store::Menu, values: ON_OFF, first: Some("DARNER_NATIVE_MOUSE") },
    Start { key: "map_key_speed", store: Store::Menu, values: MAP_KEY_SPEEDS, first: Some("DARNER_KEY_STICK_MENU") },
    Start { key: "english_keyboard", store: Store::Menu, values: OFF_ON, first: Some("DARNER_IME_ENGLISH") },
    Start { key: "game_keyboard", store: Store::Menu, values: ON_OFF, first: Some("DARNER_GAME_KEYBOARD") },
    Start { key: "generic_pads", store: Store::Menu, values: ON_OFF, first: Some("DARNER_GENERIC_PADS") },
    Start { key: "hid_pads", store: Store::Menu, values: ON_OFF, first: Some("DARNER_HID_PADS") },
    // Darner's Picture rows (`super::picture`).
    Start { key: "picture_preset", store: Store::Menu, values: PICTURE_PRESETS, first: None },
    Start {
        key: "aspect_ratio",
        store: Store::Menu,
        values: &[
            ("16:9", "16:9"),
            ("16:10", "16:10 (2304 × 1440)"),
            ("21:9", "21:9 (3440 × 1440)"),
            ("32:9", "32:9 (5120 × 1440)"),
            ("4:3", "4:3 (1920 × 1440)"),
        ],
        first: Some("DARNER_ASPECT"),
    },
    // Supersampling (`darner_core::supersample`): the title's output at the Resolution times the
    // factor, filtered down to the window at the present.
    Start {
        key: "supersampling",
        store: Store::Menu,
        values: &[("0", "menu.choice.off"), ("1.25", "1.25x"), ("1.5", "1.5x"), ("2", "2x")],
        first: Some("DARNER_SUPERSAMPLING"),
    },
    Start {
        key: "adapter",
        store: Store::Menu,
        values: &[
            ("", "menu.choice.auto"),
            ("#1", "look.start.adapter.card1"),
            ("#2", "look.start.adapter.card2"),
            ("#3", "look.start.adapter.card3"),
            ("#4", "look.start.adapter.card4"),
        ],
        first: Some("DARNER_ADAPTER"),
    },
    Start {
        key: "sharpener",
        store: Store::Menu,
        values: &[("nis", "NIS"), ("cas", "CAS"), ("rcas", "RCAS")],
        first: Some("DARNER_SHARPENER"),
    },
    Start { key: "mip_bias", store: Store::Menu, values: MIP_BIASES, first: Some("DARNER_MIP_BIAS") },
    Start {
        key: "aniso",
        store: Store::Menu,
        values: &[("", "menu.choice.off"), ("2", "2x"), ("4", "4x"), ("8", "8x"), ("16", "16x")],
        first: Some("DARNER_ANISO"),
    },
    // Darner's Screen effects rows (`darner_loader::title_patch`, `darner_loader::weather`,
    // `darner_shader::emit` postfx).
    Start { key: "vignette", store: Store::Menu, values: EFFECT, first: Some("DARNER_NO_VIGNETTE") },
    Start { key: "aim_vignette", store: Store::Menu, values: EFFECT, first: Some("DARNER_NO_AIM_VIGNETTE") },
    Start {
        key: "darkening_strength",
        store: Store::Menu,
        values: &[("custom", "look.start.darkening_strength.custom"), ("0", "0%"), ("25", "25%"), ("50", "50%"), ("75", "75%"), ("100", "100%")],
        first: Some("DARNER_DARKENING_STRENGTH"),
    },
    Start { key: "screen_gradient", store: Store::Menu, values: EFFECT, first: Some("DARNER_NO_SCREEN_GRADIENT") },
    Start { key: "screen_overlay", store: Store::Menu, values: EFFECT, first: Some("DARNER_NO_SCREEN_OVERLAY") },
    Start { key: "lens_flare", store: Store::Menu, values: EFFECT, first: Some("DARNER_NO_LENS_FLARE") },
    Start { key: "depth_of_field", store: Store::Menu, values: EFFECT, first: Some("DARNER_NO_DOF") },
    // Shown by default, unlike the rows above: off (`DARNER_NO_HEAT_HAZE=1`) leaves out the
    // shimmer alone, where the Lighting tab's `leave_out` also skips the heap defrag.
    Start { key: "heat_haze", store: Store::Menu, values: ON_OFF, first: Some("DARNER_NO_HEAT_HAZE") },
    // DLSS Ray Reconstruction (`DARNER_RR=1`): off by default, at the next start.
    Start { key: "ray_reconstruction", store: Store::Menu, values: OFF_ON, first: Some("DARNER_RR") },
    // Its model (`DARNER_RR_PRESET`): NGX's own pick by default, shown as F (what it picks on a
    // current driver; E on one older than 580), or the transformer presets D and E.
    Start {
        key: "rr_preset",
        store: Store::Menu,
        values: &[("", "Auto (F)"), ("d", "D"), ("e", "E")],
        first: Some("DARNER_RR_PRESET"),
    },
    Start {
        key: "weather",
        store: Store::Menu,
        values: &[("game", "look.start.weather.game"), ("rain", "look.start.weather.rain"), ("classic", "look.start.weather.varied")],
        first: Some("DARNER_WEATHER"),
    },
    Start {
        key: "graphics_preset",
        store: Store::Menu,
        values: &[
            ("performance", "menu.choice.performance"),
            ("restore", "look.preset.performance.restore"),
        ],
        first: None,
    },
    // Darner's F1 > Advanced (for tests), in its order; `super::advanced` says
    // which work in this build and which wait for their feature (dimmed).
    // The add-ons the player owns on their console (`xstore`): off by default.
    Start { key: "dlc_owned", store: Store::Menu, values: OFF_ON, first: Some("DARNER_DLC_OWNED") },
    Start { key: "early_depth", store: Store::Menu, values: ON_OFF, first: Some("DARNER_EARLY_DEPTH") },
    Start { key: "relay", store: Store::Menu, values: STAGES, first: Some("DARNER_RELAY") },
    Start { key: "card_steps", store: Store::Menu, values: STAGES, first: Some("DARNER_CARD_STEPS") },
    Start { key: "placed_fills", store: Store::Menu, values: OFF_ON, first: Some("DARNER_PLACED_FILLS") },
    Start { key: "narrow_barriers", store: Store::Menu, values: OFF_ON, first: Some("DARNER_NARROW_BARRIERS") },
    Start { key: "indirect_batch", store: Store::Menu, values: STAGES, first: Some("DARNER_INDIRECT_BATCH") },
    // The base's card copies start at 1 MiB: its default stays (Darner's launcher sets 64).
    Start { key: "card_buffers_min_kb", store: Store::Menu, values: &[("1024", "1024"), ("64", "64")], first: Some("DARNER_CARD_BUFFERS_MIN_KB") },
    Start {
        key: "port_constants",
        store: Store::Menu,
        values: &[("", "menu.choice.auto"), ("0", "menu.choice.off"), ("1", "menu.choice.on")],
        first: Some("DARNER_PORT_CONSTANTS"),
    },
    Start { key: "thin", store: Store::Menu, values: ON_OFF, first: Some("DARNER_THIN") },
    Start { key: "join_parts", store: Store::Menu, values: &[("8", "8"), ("1", "look.advanced.join_parts_off")], first: Some("DARNER_JOIN_PARTS") },
    Start { key: "async_submit", store: Store::Menu, values: OFF_ON, first: Some("DARNER_ASYNC_SUBMIT") },
    // The base's added recording threads: its default (the most the build allows) stays.
    Start {
        key: "recording_threads",
        store: Store::Menu,
        values: &[("", "look.advanced.threads_most"), ("title", "look.advanced.threads_title"), ("6", "6"), ("7", "7"), ("8", "8")],
        first: Some("DARNER_RECORDING_THREADS"),
    },
    Start { key: "bake_flush_narrow", store: Store::Menu, values: ON_OFF, first: Some("DARNER_BAKE_FLUSH_NARROW") },
    Start { key: "rain_range", store: Store::Menu, values: ON_OFF, first: Some("DARNER_RAIN_RANGE") },
    Start { key: "record_guard", store: Store::Menu, values: ON_OFF, first: Some("DARNER_RECORD_GUARD") },
    Start { key: "skip_title_asserts", store: Store::Menu, values: OFF_ON, first: Some("DARNER_SKIP_TITLE_ASSERTS") },
];

/// Darner's rows whose feature this build does not have yet: shown dimmed,
/// not changed, with the note (a message key) that says why. PARITY.md
/// lists them.
pub(super) const NOT_IN_BUILD: &[(&str, &str)] = &[
    ("inplace_view", "look.start.inplace_view.missing"),
    ("soft_views", "look.start.soft_views.missing"),
    ("texture_pass_budget", "look.start.texture_pass_budget.missing"),
];

/// The note of a row [`NOT_IN_BUILD`] holds.
pub(super) fn not_in_build(key: &str) -> Option<&'static str> {
    NOT_IN_BUILD.iter().find(|(k, _)| *k == key).map(|(_, note)| *note)
}

pub(super) fn start(key: &str) -> Option<usize> {
    STARTS.iter().position(|s| s.key == key)
}

/// A value's name as shown.
pub(super) fn name(text: &'static str) -> &'static str {
    darner_core::i18n::lookup(text).unwrap_or(text)
}

/// A row of the menu's own file as `darner run`'s tests see it.
pub struct StartRow {
    pub key: &'static str,
    /// The values the menu can keep: every one but the row's default.
    pub kept: Vec<&'static str>,
    pub default: &'static str,
}

/// The rows of the menu's own file that set a variable at the start and can be changed in
/// this build: `darner run` must hand on every value of `kept`, or the row shows a choice
/// the run does not make (its tests go through them).
pub fn start_rows() -> Vec<StartRow> {
    STARTS
        .iter()
        .enumerate()
        .filter(|(i, o)| {
            o.store == Store::Menu
                && o.first.is_some()
                && !super::advanced::waiting(*i)
                && not_in_build(o.key).is_none()
                && !super::lighting::locked(o.key)
        })
        .map(|(_, o)| {
            let default = o.values[default_of(o)].0;
            StartRow { key: o.key, kept: o.values.iter().map(|(v, _)| *v).filter(|v| *v != default).collect(), default }
        })
        .collect()
}

/// The index of a start option's value as kept (0, the default, when not kept).
pub(super) fn current(s: &State, i: usize) -> usize {
    if STARTS[i].key == "graphics_preset" {
        return usize::from(performance_backup_available(s));
    }
    let o = &STARTS[i];
    if o.key == "panel_shown" {
        // (What shows now: F9 changes it too.)
        return darner_gpu::overlay::perf::size() as usize;
    }
    if o.key == "ray_tracing" && menu::value(s, o.key).is_none() {
        // Kept nothing: the card's default is what runs (off on AMD RX 6000 and on
        // 8 GB cards), so the row shows that and not "hardware".
        let run = if darner_gpu::ray_tracing_off() { "off" } else { "hardware" };
        return o.values.iter().position(|(v, _)| *v == run).unwrap_or(0);
    }
    let kept = match o.store {
        Store::Menu => menu::value(s, o.key),
        Store::Controls => match o.key {
            "sensitivity" => {
                let current = mouse::look_sensitivity();
                return o.values.iter().enumerate().min_by(|(_, a), (_, b)| {
                    let distance = |v: &str| (current - v.parse::<f32>().unwrap_or(1.0)).abs();
                    distance(a.0).total_cmp(&distance(b.0))
                }).map_or(0, |(idx, _)| idx);
            }
            "invert_y" => return usize::from(mouse::look_invert_y()),
            "lt_strength" | "rt_strength" | "strength_step" => return nearest(o, strength_now(o.key)),
            key if key.starts_with("vibration_") || key == "trigger_vibration_strength" => {
                return vibration_now(o, key);
            }
            "wheel_invert" => return usize::from(mouse::wheel_invert()),
            "mouse_linear_look" => return usize::from(!mouse::linear_look()),
            "lmb_melee" => Some(mouse::lmb_melee().ini_value().to_owned()),
            "vehicle_auto_center" => Some(mouse::vehicle_auto_center_mode().ini_value().to_owned()),
            _ => None,
        },
    };
    kept.and_then(|k| o.values.iter().position(|(v, _)| *v == k)).unwrap_or_else(|| default_of(o))
}

/// What a KEY PRESS STRENGTH row has now (percent).
fn strength_now(key: &str) -> f32 {
    use crate::modules::gameinput::strength;
    let _ = mouse::look_sensitivity(); // reads controls.ini the first time
    match key {
        "lt_strength" => strength::lt(),
        "rt_strength" => strength::rt(),
        _ => strength::step(),
    }
}

/// The value a VIBRATION row has now.
fn vibration_now(o: &Start, key: &str) -> usize {
    use crate::modules::gameinput::vibration;
    let _ = mouse::look_sensitivity(); // reads controls.ini the first time
    match vibration::source_of(key) {
        Some(source) => usize::from(!vibration::on(source)),
        None if key == vibration::TRIGGER_KEY => nearest(o, vibration::trigger_strength()),
        None => nearest(o, vibration::strength()),
    }
}

/// The value of `o` nearest to `now` (a number).
fn nearest(o: &Start, now: f32) -> usize {
    o.values
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let distance = |v: &str| (now - v.parse::<f32>().unwrap_or(f32::MAX)).abs();
            distance(a.0).total_cmp(&distance(b.0))
        })
        .map_or(0, |(i, _)| i)
}

/// The value an option has when the file has none: the first, but for the panels' size, whose
/// default (100 %) is in the middle so that smaller sizes come before it.
fn default_of(o: &Start) -> usize {
    if o.key == "panel_scale" { o.values.iter().position(|(v, _)| *v == "100").unwrap_or(0) } else { 0 }
}

/// Whether what goes first (the environment, the command line) fixes the option.
pub(super) fn fixed(i: usize) -> bool {
    if STARTS[i].store == Store::Controls {
        // These environment values supply defaults. The controls file wins.
        return false;
    }
    match STARTS[i].first {
        Some(first) if first.starts_with("--") => std::env::args().any(|a| a == first || a.starts_with(&format!("{first}="))),
        // Set by the user, or because of the Controls choice (a DualSense picked
        // fixes its pads and prompts), not from the menu's own row.
        Some(var) => std::env::var_os(var).is_some_and(|v| !v.is_empty()) && (!by_menu(var) || follows_var(var)),
        None => false,
    }
}

/// The index of the value row `i` shows: while its variable fixes it
/// ([`fixed`]), the variable's value when the row offers it, so that a
/// launcher's `DARNER_RR=1` reads On whatever the menu's file keeps (it
/// read Off, the file's value, dimmed); else the kept value
/// (`super::picture::current`).
pub(super) fn shown(s: &State, i: usize) -> usize {
    let kept = super::picture::current(s, i);
    let o = &STARTS[i];
    let var = o.first.filter(|first| !first.starts_with("--"));
    let value = var.filter(|_| fixed(i)).and_then(|var| std::env::var(var).ok());
    shown_of(o, value.as_deref(), kept)
}

/// [`shown`] of the variable's `value` (`None` when the row is not fixed by
/// one) and the row's `kept` value: the value is first read the way the
/// feature reads it ([`token_of`]); one that means no choice the row offers
/// leaves the kept one.
fn shown_of(o: &Start, value: Option<&str>, kept: usize) -> usize {
    value
        .and_then(|value| token_of(o, value))
        .and_then(|token| o.values.iter().position(|(v, _)| *v == token))
        .unwrap_or(kept)
}

/// The row token a launcher's `value` for the row's variable means.
///
/// Why not compare the text: several variables are read in ways the row's
/// tokens do not spell. The screen effect switches are `DARNER_NO_...`, so
/// `1` leaves the effect out (the row's Off) and the readers (`darner_shader`
/// postfx, `darner` picture) take nothing else as `1`, not even ` 1 `. The
/// others go through their own readers, so a spelling the run takes shows
/// the choice the run makes. `None` when it means no row the menu offers.
fn token_of(o: &Start, value: &str) -> Option<String> {
    const NO_SWITCHES: &[&str] = &[
        "DARNER_NO_VIGNETTE",
        "DARNER_NO_AIM_VIGNETTE",
        "DARNER_NO_SCREEN_GRADIENT",
        "DARNER_NO_SCREEN_OVERLAY",
        "DARNER_NO_LENS_FLARE",
        "DARNER_NO_DOF",
        "DARNER_NO_HEAT_HAZE",
    ];
    let var = o.first?;
    if NO_SWITCHES.contains(&var) {
        return Some(if value == "1" { "0" } else { "1" }.to_owned());
    }
    let v = value.trim();
    match var {
        "DARNER_DLSS_PRESET" => Some(darner_gpu::dlss::preset_label(v).to_ascii_lowercase()),
        // NGX's default (0) is the row's Auto; an unknown preset also asks the default.
        "DARNER_RR_PRESET" => match darner_gpu::dlss::rr_preset_of(Some(v)).unwrap_or(0) {
            0 => Some(String::new()),
            4 => Some("d".to_owned()),
            5 => Some("e".to_owned()),
            _ => None,
        },
        // The variable's words (`darner_gpu::slfg`) as the row's.
        "DARNER_FG_BACKEND" => match v.to_ascii_lowercase().as_str() {
            "ngx" => Some("darner".to_owned()),
            "streamline" | "sl" => Some("streamline".to_owned()),
            _ => None,
        },
        "DARNER_ADAPTER" => adapter_token(darner_gpu::adapter::cards(), v, darner_gpu::adapter::active_name()),
        "DARNER_SUPERSAMPLING" => {
            if darner_core::supersample::is_off(v) {
                return Some("0".to_owned());
            }
            let f = darner_core::supersample::factor_of(v)?;
            o.values.iter().find(|(t, _)| t.parse::<f32>().ok() == Some(f)).map(|(t, _)| (*t).to_owned())
        }
        _ => Some(v.to_owned()),
    }
}

/// The host orders matching cards by GPU preference and may fall back on device
/// creation failure, while F1 numbers cards in enumeration order.
fn adapter_token(cards: &[String], requested: &str, active: Option<&str>) -> Option<String> {
    let card = match active {
        Some(active) => cards.iter().position(|name| name.eq_ignore_ascii_case(active.trim())),
        None => cards.iter().position(|name| darner_gpu::adapter::matches(name, requested)),
    };
    card.map(|n| format!("#{}", n + 1))
}

/// Whether a start option's variable, of the value `value`, chooses for it:
/// set and not blank (cmd keeps the space of `set DARNER_CONTROLS= && ...`).
pub fn env_chooses(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| !v.to_string_lossy().trim().is_empty())
}

/// The variables `darner run` set from the menu's file (not fixed by the user).
static SET_BY_MENU: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Notes that `var` was set from the menu's file at the start.
pub fn set_by_menu(var: &'static str) {
    SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).push(var);
}

/// The variables `darner run` set because of the Controls choice (a DualSense picked:
/// PlayStation prompts), not by the user.
static SET_BY_CONTROLLER: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Notes that `var` follows the Controls choice.
pub fn set_by_controller(var: &'static str) {
    SET_BY_CONTROLLER.lock().unwrap_or_else(|e| e.into_inner()).push(var);
}

/// Whether `var` was set from the menu (its file at the start, or a row since),
/// not by the user.
pub fn by_menu(var: &str) -> bool {
    SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|v| *v == var)
}

/// Rows whose feature reads its variable again when F1 sets it
/// (`darner_core::live`): they change at once ([`set_live_row`]).
pub(super) const LIVE_ROWS: &[&str] = &[
    "controls",
    "menu_layout",
    "menu_graphs",
    "prompts",
    "dualsense",
    "ds_triggers",
    "mouse_capture",
    "menu_mouse",
    "bindings_only",
    "wheel_hold",
    "wheel_sensitivity",
    "map_drag_invert",
    "map_drag_sensitivity",
    "native_mouse",
    "english_keyboard",
    "game_keyboard",
    "generic_pads",
    "hid_pads",
    // Display and info, audio, Memory: read per frame, per present or per poll.
    "stretch",
    "pause_bars",
    "cutscene_bars",
    "pace",
    "hdr_paper_white",
    "screenshot_folder",
    "pause_idle",
    "skip_start",
    "keep_awake",
    "dark_title",
    "dsp_gain",
    "texture_no_wait",
    "ram_trim",
];

/// Whether row `key` changes at once (see [`LIVE_ROWS`]); the trigger row only
/// once its hooks are in.
pub(super) fn live_row(key: &str) -> bool {
    LIVE_ROWS.contains(&key) && (key != "ds_triggers" || crate::modules::gameinput::dualsense_triggers_live())
}

/// The variable's value for row `o` at its value `to`, as `darner run` sets it
/// at the start: none for the row's default (the feature's own default).
fn live_value(o: &Start, to: usize) -> Option<&'static str> {
    let value = o.values[to].0;
    (to != default_of(o) && !value.is_empty()).then_some(value)
}

/// Sets `var` from the menu at once (`darner_core::live`).
fn set_live_var(var: &'static str, value: Option<&str>) {
    darner_core::live::set(var, value);
    if !by_menu(var) {
        set_by_menu(var);
    }
}

/// Row `o` (one of [`LIVE_ROWS`], not fixed by the user's variable) set to its
/// value `to`: its variable at once, and what follows it.
fn set_live_row(s: &State, o: &Start, to: usize) {
    let Some(var) = o.first else { return };
    set_live_var(var, live_value(o, to));
    match o.key {
        "controls" => {
            // A DualSense picked shows PlayStation prompts and reads the
            // PlayStation pads; another choice gives both rows back to the
            // menu. Variables the user set stay as they are.
            let dualsense = o.values[to].0 == "dualsense";
            for (row, forced) in [("dualsense", "1"), ("prompts", "playstation")] {
                let Some(r) = start(row) else { continue };
                let var = STARTS[r].first.unwrap_or_default();
                let user_set = std::env::var_os(var).is_some() && !by_menu(var) && !follows_var(var);
                if user_set {
                    continue;
                }
                if dualsense {
                    darner_core::live::set(var, Some(forced));
                    if !follows_var(var) {
                        set_by_controller(var);
                    }
                } else {
                    SET_BY_CONTROLLER.lock().unwrap_or_else(|e| e.into_inner()).retain(|v| *v != var);
                    set_live_var(var, live_value(&STARTS[r], current(s, r)));
                }
            }
            crate::modules::gameinput::mouse::controls_changed();
            crate::modules::gameinput::dualsense_settings_changed();
        }
        "dualsense" | "ds_triggers" => {
            crate::modules::gameinput::dualsense_settings_changed();
        }
        "english_keyboard" => crate::modules::ime::changed(),
        "keep_awake" => crate::awake::set_live(),
        #[cfg(windows)]
        "dark_title" => crate::modules::theme::reapply(),
        _ => {}
    }
}

/// Whether `var` was set because of the Controls choice.
fn follows_var(var: &str) -> bool {
    SET_BY_CONTROLLER.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|v| *v == var)
}

/// Whether row `i` is fixed because of the Controls choice ([`set_by_controller`]).
pub(super) fn follows_controller(i: usize) -> bool {
    STARTS[i].first.is_some_and(|v| SET_BY_CONTROLLER.lock().unwrap_or_else(|e| e.into_inner()).contains(&v))
}

/// A start option set to its value `to` and kept.
pub(super) fn set(s: &mut State, i: usize, to: usize) {
    let o = &STARTS[i];
    let value = o.values[to].0;
    if o.key == "panel_shown" {
        // At once and not kept: the panel at the start is `perf_overlay`'s.
        darner_gpu::overlay::perf::set_size(darner_gpu::overlay::perf::Size::of(to as u32));
        println!("settings       menu: panel_shown -> {}", name(o.values[to].1));
        return;
    }
    match o.store {
        // Ray tracing keeps every pick, its first one too: where it keeps none the card's
        // default runs, which is off on AMD RX 6000 and on 8 GB cards, so "hardware"
        // picked there was lost at the next start.
        Store::Menu => menu::set_value(
            s,
            o.key,
            ((to != default_of(o) || o.key == "ray_tracing") && !value.is_empty()).then_some(value),
        ),
        Store::Controls => {
            let saved = match o.key {
                "sensitivity" => mouse::set_sensitivity(value.parse().unwrap_or(1.0)),
                "invert_y" => mouse::set_invert_y(value == "1"),
                "wheel_invert" => mouse::set_wheel_invert(value == "1"),
                "mouse_linear_look" => mouse::set_linear_look(value == "1"),
                "lt_strength" | "rt_strength" | "strength_step" => mouse::set_strength_option(o.key, value.parse().unwrap_or(100.0)),
                key if key.starts_with("vibration_") || key == "trigger_vibration_strength" => {
                    mouse::set_vibration_option(key, value)
                }
                "lmb_melee" => mouse::set_lmb_melee(mouse::LmbMelee::parse(value).unwrap_or_default()),
                "vehicle_auto_center" => mouse::set_vehicle_auto_center_mode(
                    mouse::AutoCenterMode::parse(value).unwrap_or(mouse::AutoCenterMode::On)),
                _ => return,
            };
            if let Err(e) = saved {
                println!("settings       menu: controls.ini not written ({e})");
            }
            return;
        }
    }
    if super::lighting::set_live(o.key, value) {
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if o.key.starts_with("panel_") {
        // At once: the panels read it at their next painting.
        darner_gpu::overlay::panels::set(o.key, value);
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if let Some(var) = o.key.strip_prefix("stats_").and_then(|_| o.first) {
        // At once, as in Darner: the panel reads its `DARNER_PANEL_*` switches
        // each time it is drawn.
        // SAFETY: the panel reads them through `std::env`, which holds the same
        // lock as this write; nothing outside Rust reads these variables.
        unsafe {
            if value.is_empty() {
                std::env::remove_var(var);
            } else {
                std::env::set_var(var, value);
            }
        }
        set_by_menu(var);
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if o.key == "fps_line" || o.key == "what_limits_fps" {
        // At once, as in Darner (F2 toggles the advisor too).
        let on = value == "1";
        if o.key == "fps_line" {
            darner_gpu::overlay::display::set_fps_line(on);
        } else {
            darner_gpu::overlay::display::set_advisor(on);
        }
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if o.key == "display_mode" {
        // Also at once, as Alt+Enter does.
        let now = darner_gpu::set_borderless(value == "borderless");
        println!("settings       menu: display_mode -> {}{}", name(o.values[to].1), if now { "" } else { " at the next start" });
        return;
    }
    if o.key == "perf_overlay" {
        // At once, as PANEL SHOWN and F9 do, and kept for the next start.
        darner_gpu::overlay::perf::set_size(darner_gpu::overlay::perf::Size::of(to as u32));
        println!("settings       menu: perf_overlay -> {}", name(o.values[to].1));
        return;
    }
    if live_row(o.key) {
        set_live_row(s, o, to);
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if o.key == "ds_trigger_strength" {
        crate::modules::gameinput::set_dualsense_trigger_intensity(value);
        println!("settings       menu: ds_trigger_strength -> {}", name(o.values[to].1));
        return;
    }
    if let Some(right) = match o.key {
        "ds_trigger_strength_left" => Some(false),
        "ds_trigger_strength_right" => Some(true),
        _ => None,
    } {
        crate::modules::gameinput::set_dualsense_trigger_side_intensity(right, value);
        println!("settings       menu: {} -> {}", o.key, name(o.values[to].1));
        return;
    }
    if o.key == "ds_lightbar" {
        crate::modules::gameinput::set_dualsense_lightbar((value != "dynamic").then_some(value));
        println!("settings       menu: ds_lightbar -> {}", name(o.values[to].1));
        return;
    }
    if o.key == "ds_haptics" {
        let now = crate::modules::gameinput::set_dualsense_haptics(value);
        println!(
            "settings       menu: ds_haptics -> {}{}",
            name(o.values[to].1),
            if now { "" } else { " at the next start" }
        );
        return;
    }
    if o.key == "map_key_speed" {
        // At once, as in Darner.
        crate::modules::gameinput::set_key_stick_menu(value);
        println!("settings       menu: map_key_speed -> {}", name(o.values[to].1));
        return;
    }
    if o.key == "haptics_gain" {
        if let Ok(db) = value.parse::<f32>() {
            crate::modules::gameinput::set_dualsense_haptics_gain_db(db);
        }
        println!("settings       menu: haptics_gain -> {}", name(o.values[to].1));
        return;
    }
    println!("settings       menu: {} at the next start -> {}", o.key, name(o.values[to].1));
}

/// Alt+Enter switched the window (`darner_gpu::on_alt_enter`): the display
/// mode is kept as the menu's row keeps it, so the row shows what is on the
/// screen and the next start opens in it. Nothing is kept while the
/// environment or the command line fixes the option, as it goes first at the
/// next start anyway.
pub(super) fn alt_enter_switched(s: &mut State, borderless: bool) {
    let Some(i) = STARTS.iter().position(|o| o.key == "display_mode") else {
        return;
    };
    if fixed(i) {
        return;
    }
    let o = &STARTS[i];
    let wanted = if borderless { "borderless" } else { "windowed" };
    let to = o.values.iter().position(|(v, _)| *v == wanted).unwrap_or(0);
    if current(s, i) == to {
        return;
    }
    menu::set_value(s, o.key, (to != 0).then_some(o.values[to].0));
    println!("settings       Alt+Enter: display_mode -> {} (kept for the next start)", name(o.values[to].1));
}

const PERFORMANCE_SETTINGS: &[(&str, &str)] = &[
    ("upscaler_mode", "ultra performance"),
    ("texture_detail", "2 levels down"),
];
const PERFORMANCE_BACKUP_MARKER: &str = "performance_preset_backup";

fn performance_backup_key(key: &str) -> String {
    format!("{PERFORMANCE_BACKUP_MARKER}_{key}")
}

pub(super) fn performance_backup_available(s: &State) -> bool {
    menu::value(s, PERFORMANCE_BACKUP_MARKER).as_deref() == Some("1")
}

/// Apply only the two graphics options with a documented, direct performance
/// trade-off. Save their previous values in menu_style.ini for later restore.
pub(super) fn apply_performance_preset(s: &mut State) {
    let had_backup = performance_backup_available(s);
    let targets: Vec<(usize, &str, super::Pick)> = PERFORMANCE_SETTINGS
        .iter()
        .filter_map(|&(key, value)| {
            let index = s.opts.iter().position(|o| o.def.key == key)?;
            let opt = &s.opts[index];
            if opt.env.is_some() {
                return None;
            }
            Some((index, key, super::parse(opt.def, value)?))
        })
        .collect();

    if targets.is_empty() {
        s.menu.note = Some(darner_core::i18n::text("look.preset.performance.fixed").to_owned());
        return;
    }

    if !had_backup {
        for &(index, key, _) in &targets {
            let opt = &s.opts[index];
            let previous = opt.wanted.map_or_else(
                || "default".to_owned(),
                |i| opt.def.choices[i].text.to_owned(),
            );
            menu::set_value(s, &performance_backup_key(key), Some(&previous));
        }
        menu::set_value(s, PERFORMANCE_BACKUP_MARKER, Some("1"));
    }

    for (index, _, value) in targets {
        menu::change(s, index, value);
    }
    s.menu.note = Some(darner_core::i18n::text("look.preset.performance.applied").to_owned());
}

/// Restore the exact values captured before the first preset application.
pub(super) fn restore_performance_preset(s: &mut State) {
    if !performance_backup_available(s) {
        s.menu.note = Some(darner_core::i18n::text("look.preset.performance.no_backup").to_owned());
        return;
    }

    let previous: Vec<(usize, super::Pick)> = PERFORMANCE_SETTINGS
        .iter()
        .filter_map(|&(key, _)| {
            let value = menu::value(s, &performance_backup_key(key))?;
            let index = s.opts.iter().position(|o| o.def.key == key)?;
            Some((index, super::parse(s.opts[index].def, &value)?))
        })
        .collect();

    for (index, value) in previous {
        menu::change(s, index, value);
    }
    for &(key, _) in PERFORMANCE_SETTINGS {
        menu::set_value(s, &performance_backup_key(key), None);
    }
    menu::set_value(s, PERFORMANCE_BACKUP_MARKER, None);
    s.menu.note = Some(darner_core::i18n::text("look.preset.performance.restored").to_owned());
}

pub(super) fn toggle_performance_preset(s: &mut State) {
    if performance_backup_available(s) {
        restore_performance_preset(s);
    } else {
        apply_performance_preset(s);
    }
}

// ---------------------------------------------------------------- restart

/// Starts darner again with the same command line and ends this run. The
/// variables `darner run` set from the menu's file are left out, so the new
/// run reads that file again. False if the new run could not be started.
pub(super) fn restart() -> bool {
    restart_then(None)
}

/// F1's PRELOAD SHADERS (Darner's Tools action): keeps the list of the
/// title's pipelines, ends this run and starts darner again with
/// `DARNER_PRELOAD=1` for that start alone, which preloads every shader
/// before the title (`darner preload`, the app's `preload/start.rs`). False if
/// the new run could not be started.
pub fn restart_to_preload() -> bool {
    restart_then(Some("DARNER_PRELOAD"))
}

/// F1's CLEAR SHADER CACHE (Darner's Tools action): ends this run and starts
/// darner again with `DARNER_CLEAR_SHADERS=1` for that start alone, which
/// deletes the shaders and pipelines made so far before the title
/// (`darner clear-shaders`). False if the new run could not be started.
pub fn restart_to_clear_shaders() -> bool {
    restart_then(Some("DARNER_CLEAR_SHADERS"))
}

/// [`restart`], with `switch` set to `1` for the new start. With a switch
/// the list of the title's pipelines and the blobs still queued are written
/// first, so that the new start's preload has every pipeline of this run.
/// F1's SWITCH PROFILE: ends this run and starts darner again without the profile this run
/// plays as (`DARNER_PROFILE`), so that the start asks who plays (`crate::profiles`). False
/// if the new run could not be started.
pub fn restart_to_profiles() -> bool {
    restart_with(None, Some("DARNER_PROFILE"))
}

fn restart_then(switch: Option<&str>) -> bool {
    restart_with(switch, None)
}

/// F1's benchmark (`crate::optimise`): ends this run and starts darner again as profile `id`
/// (`DARNER_PROFILE`), the Benchmark profile or the player's own to go back to. False if the
/// new run could not be started.
pub(super) fn restart_as_profile(id: &str) -> bool {
    restart_full(None, None, Some(id))
}

/// [`restart_then`], and with `forget` that variable is not handed to the new start.
fn restart_with(switch: Option<&str>, forget: Option<&str>) -> bool {
    restart_full(switch, forget, None)
}

/// [`restart_with`], and with `profile` the new start plays as that profile.
fn restart_full(switch: Option<&str>, forget: Option<&str>, profile: Option<&str>) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1));
    if let Some(forget) = forget {
        cmd.env_remove(forget);
    }
    for var in SET_BY_MENU.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        cmd.env_remove(var);
    }
    // Set because of the Controls choice (a DualSense: PlayStation prompts): the new start
    // decides again from the menu, so a changed Controls row is not overruled.
    for var in SET_BY_CONTROLLER.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        cmd.env_remove(var);
    }
    if let Some(profile) = profile {
        cmd.env("DARNER_PROFILE", profile);
    }
    if let Some(switch) = switch {
        cmd.env(switch, "1");
        darner_gpu::pipeline::save_pipeline_cache();
    }
    // The new process waits for this one to be gone, and this one ends without running exit
    // handlers beside the title's threads: `exit` crashed there on some PCs, leaving a crash
    // window and both games open.
    crate::modules::lifecycle::wait_for_us(&mut cmd);
    match cmd.spawn() {
        Ok(_) => {
            println!("settings       menu: restarting{}", switch.map(|s| format!(" with {s}=1")).unwrap_or_default());
            crate::modules::gameinput::shutdown();
            darner_gpu::flush_frame_csv_on_exit();
            crate::modules::lifecycle::end_for_restart();
        }
        Err(e) => {
            println!("settings       menu: restart not started ({e})");
            false
        }
    }
}

// ------------------------------------------------------------ shader heap

/// NVIDIA's shader heap for darner.exe as read at the start: none if it
/// could not be read (no NVIDIA driver), else the profile's size in MiB
/// (none: the driver's default, 512).
static HEAP: Mutex<Option<Option<u32>>> = Mutex::new(None);

/// The shader heap as `darner run` read it at the start; said in the log, as
/// device-removed reports need it (the driver's 512 MiB default is a known
/// cause of 0x887A0005, #2925).
pub fn shader_heap_is(read: Option<Option<u32>>) {
    if let Some(line) = heap_line(read) {
        println!("nvidia         {line}");
    }
    *HEAP.lock().unwrap_or_else(|e| e.into_inner()) = read;
}

/// The log's line for the heap read at the start (`None`: no NVIDIA driver,
/// nothing to say).
fn heap_line(read: Option<Option<u32>>) -> Option<String> {
    Some(match read? {
        None => "shader heap: 512 MiB, the driver's default".to_owned(),
        Some(mb) => format!("shader heap: {mb} MiB, from the driver profile"),
    })
}

pub(super) fn heap() -> Option<Option<u32>> {
    *HEAP.lock().unwrap_or_else(|e| e.into_inner())
}

/// The sizes `darner nv-profile` sets.
pub(super) const HEAPS: [u32; 2] = [1024, 2048];

/// The heap's size asked of `darner nv-profile` in this run, if any.
static ASKED: Mutex<Option<u32>> = Mutex::new(None);

pub(super) fn asked() -> Option<u32> {
    *ASKED.lock().unwrap_or_else(|e| e.into_inner())
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        hwnd: *mut std::ffi::c_void,
        verb: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> isize;
}

/// Runs `darner nv-profile --mb <mb>` as Administrator (Windows asks first)
/// for darner.exe and the title's executable. True if it was started.
pub(super) fn set_heap(mb: u32) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut params = format!("nv-profile --mb {mb}");
    // `darner run <title exe> ...`: the title's executable by its name.
    if let Some(title) = std::env::args().nth(2).as_deref().and_then(|a| std::path::Path::new(a).file_name().map(|n| n.to_string_lossy().into_owned()))
        && title.to_ascii_lowercase().ends_with(".exe")
    {
        params.push_str(&format!(" --exe \"{title}\""));
    }
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(&params));
    // SAFETY: zero-ended strings that live through the call; no window.
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), 0) };
    let started = r > 32;
    if started {
        *ASKED.lock().unwrap_or_else(|e| e.into_inner()) = Some(mb);
    }
    println!("settings       menu: shader heap {mb} MiB {}", if started { "asked as Administrator" } else { "not asked (refused)" });
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A launcher's `DARNER_RR=1` fixes the Ray Reconstruction row: it shows
    /// On whatever the menu's file keeps, `DARNER_RR=0` shows Off, and a
    /// value the row does not offer as written, or no variable, shows the
    /// kept value.
    #[test]
    fn a_row_fixed_by_its_variable_shows_the_variables_value() {
        let o = &STARTS[start("ray_reconstruction").expect("the row")];
        assert_eq!(o.first, Some("DARNER_RR"));
        let (off, on) = (0, 1);
        assert_eq!(o.values[on].0, "1");
        assert_eq!(shown_of(o, Some("1"), off), on, "kept Off, set On by the launcher");
        assert_eq!(shown_of(o, Some(" 1 "), off), on);
        assert_eq!(shown_of(o, Some("0"), on), off);
        assert_eq!(shown_of(o, Some("yes"), off), off, "not a value the row offers");
        assert_eq!(shown_of(o, None, on), on, "not fixed: the kept value");
    }

    /// A launcher's `DARNER_NO_...=1` leaves the effect out, so its row shows
    /// Off; any other value keeps the effect, so On. Heat haze too, though its
    /// row lists On first.
    #[test]
    fn a_fixed_screen_effect_row_shows_what_its_no_switch_does() {
        for key in ["vignette", "aim_vignette", "screen_gradient", "screen_overlay", "lens_flare", "depth_of_field", "heat_haze"] {
            let o = &STARTS[start(key).expect("the row")];
            assert!(o.first.is_some_and(|v| v.starts_with("DARNER_NO_")), "{key}");
            let at = |token: &str| o.values.iter().position(|(v, _)| *v == token).expect("a token");
            let (off, on) = (at("0"), at("1"));
            assert_eq!(o.values[off].1, "menu.choice.off", "{key}");
            assert_eq!(shown_of(o, Some("1"), on), off, "{key}=1 leaves it out");
            assert_eq!(shown_of(o, Some("0"), off), on, "{key}=0 keeps it");
            assert_eq!(shown_of(o, Some(" 1 "), off), on, "{key}: the readers take only 1");
        }
    }

    #[test]
    fn a_fixed_dlss_preset_shows_the_value_the_runtime_requests() {
        let o = &STARTS[start("dlss_preset").expect("the row")];
        let at = |token: &str| o.values.iter().position(|(v, _)| *v == token).expect("a token");
        let (j, k, m) = (at("j"), at("k"), at("m"));
        assert_eq!(shown_of(o, Some("10"), m), j);
        assert_eq!(shown_of(o, Some(" 11 "), j), k);
        assert_eq!(shown_of(o, Some("unknown"), k), m);
        assert_eq!(shown_of(o, Some("0"), j), j, "NGX default has no row token");
    }

    /// `DARNER_RR_PRESET` in any spelling its reader takes: D and E as letters
    /// or numbers, in any case, show D and E; 0 or a preset NGX lacks asks
    /// its default, Auto; one it has but the row lacks leaves the kept value.
    #[test]
    fn a_fixed_rr_preset_row_reads_the_value_as_ngx_does() {
        let o = &STARTS[start("rr_preset").expect("the row")];
        let at = |token: &str| o.values.iter().position(|(v, _)| *v == token).expect("a token");
        let (auto, d, e) = (at(""), at("d"), at("e"));
        for value in ["E", "e", "5", " E "] {
            assert_eq!(shown_of(o, Some(value), auto), e, "{value:?}");
        }
        for value in ["D", "4"] {
            assert_eq!(shown_of(o, Some(value), auto), d, "{value:?}");
        }
        assert_eq!(shown_of(o, Some("0"), e), auto);
        assert_eq!(shown_of(o, Some("Z"), e), auto, "unknown: NGX's default");
        assert_eq!(shown_of(o, Some("F"), d), d, "a preset the row lacks");
    }

    /// `DARNER_SUPERSAMPLING`'s off spellings show Off, and a factor in any
    /// spelling its reader takes shows that factor.
    #[test]
    fn a_fixed_supersampling_row_reads_the_value_as_the_run_does() {
        let o = &STARTS[start("supersampling").expect("the row")];
        let at = |token: &str| o.values.iter().position(|(v, _)| *v == token).expect("a token");
        let (off, x2) = (at("0"), at("2"));
        for value in ["off", "OFF", "0", "1", "1x"] {
            assert_eq!(shown_of(o, Some(value), x2), off, "{value:?}");
        }
        assert_eq!(shown_of(o, Some("1.5x"), off), at("1.5"));
        assert_eq!(shown_of(o, Some("2X"), off), x2);
        assert_eq!(shown_of(o, Some("1.75"), x2), x2, "a factor the row lacks");
    }

    #[test]
    fn a_fixed_adapter_row_prefers_the_host_card_to_the_first_matching_menu_entry() {
        let cards = ["NVIDIA RTX 4060", "NVIDIA RTX 5090"].map(str::to_owned);
        assert_eq!(adapter_token(&cards, "nvidia", None).as_deref(), Some("#1"));
        assert_eq!(adapter_token(&cards, "nvidia", Some("NVIDIA RTX 5090")).as_deref(), Some("#2"));
        assert_eq!(adapter_token(&cards, "5090", Some("NVIDIA RTX 4060")).as_deref(), Some("#1"));
        assert_eq!(adapter_token(&cards, "no card is called this", None), None);
    }

    /// The rows that change at once: each a menu row with its variable, whose
    /// default leaves the variable unset as `darner run` does at the start, and
    /// whose other values are the variable's words.
    #[test]
    fn live_rows_set_their_variable_as_the_start_does() {
        for key in LIVE_ROWS {
            let i = start(key).unwrap_or_else(|| panic!("{key} is a start row"));
            let o = &STARTS[i];
            assert_eq!(o.store, Store::Menu, "{key}");
            assert!(o.first.is_some_and(|v| v.starts_with("DARNER_")), "{key}");
            assert_eq!(live_value(o, default_of(o)), None, "{key}");
            for to in (0..o.values.len()).filter(|&to| to != default_of(o)) {
                assert_eq!(live_value(o, to), Some(o.values[to].0), "{key}");
            }
        }
        assert_eq!(live_value(&STARTS[start("controls").unwrap()], 3), Some("dualsense"));
    }

    /// KEY PRESS STRENGTH's rows: kept in `controls.ini`, full (and the 5 % step) first,
    /// every value one the file reads back as itself, and the row shows the value
    /// nearest to what the step keys set.
    #[test]
    fn the_key_strength_rows_offer_full_first_and_values_the_file_reads_back() {
        use crate::modules::gameinput::strength;
        for key in ["lt_strength", "rt_strength", "strength_step"] {
            let o = STARTS.iter().find(|o| o.key == key).expect("a row");
            assert_eq!(o.store, Store::Controls, "{key}");
            assert!(o.first.is_none(), "{key}: no variable");
            let read: fn(&str) -> Option<f32> = if key == "strength_step" { strength::parse_step } else { strength::parse };
            for (v, name) in o.values {
                let n = read(v).unwrap_or_else(|| panic!("{key} = {v}"));
                assert_eq!(strength::text(n), *v);
                assert_eq!(strength::shown(n), *name);
            }
            for name in ["label", "about"] {
                let text = format!("look.start.{key}.{name}");
                assert!(darner_core::i18n::lookup(&text).is_some(), "{text} has no text");
            }
        }
        let lt = STARTS.iter().find(|o| o.key == "lt_strength").unwrap();
        assert_eq!(lt.values[0].0, "100");
        assert_eq!(lt.values[nearest(lt, 60.0)].0, "60");
        assert_eq!(lt.values[nearest(lt, 1.0)].0, "1");
        assert_eq!(lt.values[nearest(lt, 46.2)].0, "46");
        assert_eq!(lt.values.len(), 100);
        let step = STARTS.iter().find(|o| o.key == "strength_step").unwrap();
        assert_eq!(step.values[0].0, "5");
        assert_eq!(step.values[nearest(step, 10.0)].0, "10");
        assert!(darner_core::i18n::lookup("look.section.key_strength").is_some());
        assert!(darner_core::i18n::format("look.strength.note", &[&"60%", &"75%"]).contains("60%"));
    }

    /// VIBRATION's rows: kept in `controls.ini` with no variable, the defaults
    /// (100 %, on) first, every strength one the file reads back as itself, and
    /// a switch row for each switch `gameinput::vibration` has.
    #[test]
    fn the_vibration_rows_offer_the_defaults_first_and_values_the_file_reads_back() {
        use crate::modules::gameinput::vibration;
        for key in [vibration::STRENGTH_KEY, vibration::TRIGGER_KEY] {
            let o = STARTS.iter().find(|o| o.key == key).expect("a row");
            assert_eq!(o.store, Store::Controls, "{key}");
            assert!(o.first.is_none(), "{key}: no variable");
            assert_eq!(o.values[0].0, "100");
            assert_eq!(o.values.len(), 101, "{key}: 0 to 100 in steps of 1");
            for (v, name) in o.values {
                let n = vibration::parse(v).unwrap_or_else(|| panic!("{key} = {v}"));
                assert_eq!(vibration::text(n), *v);
                assert_eq!(format!("{v}%"), *name);
            }
            assert_eq!(o.values[nearest(o, 0.0)].0, "0");
            assert_eq!(o.values[nearest(o, 37.0)].0, "37");
        }
        for (_, key) in vibration::SOURCES {
            let o = STARTS.iter().find(|o| o.key == key).unwrap_or_else(|| panic!("{key}: a row"));
            assert_eq!(o.store, Store::Controls, "{key}");
            assert!(o.first.is_none(), "{key}: no variable");
            assert_eq!(o.values, ON_OFF, "{key}: on (as before) first");
            assert_eq!(vibration::parse_switch(o.values[1].0), Some(false));
        }
        let keys = [vibration::STRENGTH_KEY, vibration::TRIGGER_KEY].into_iter().chain(vibration::SOURCES.iter().map(|(_, k)| *k));
        for key in keys {
            for name in ["label", "about"] {
                let text = format!("look.start.{key}.{name}");
                assert!(darner_core::i18n::lookup(&text).is_some(), "{text} has no text");
            }
        }
        assert!(darner_core::i18n::lookup("look.section.vibration").is_some());
    }

    /// The heap's size reaches the log at the start (#2925), and nothing is
    /// said without an NVIDIA driver.
    #[test]
    fn heap_line_says_the_size_and_nothing_without_an_nvidia_driver() {
        assert_eq!(heap_line(None), None);
        assert_eq!(
            heap_line(Some(None)).as_deref(),
            Some("shader heap: 512 MiB, the driver's default")
        );
        assert_eq!(heap_line(Some(Some(2048))).as_deref(), Some("shader heap: 2048 MiB, from the driver profile"));
    }

    #[test]
    fn performance_preset_only_uses_known_picture_settings() {
        for &(key, value) in PERFORMANCE_SETTINGS {
            let setting = darner_game::settings::SETTINGS
                .iter()
                .find(|setting| setting.key == key)
                .unwrap();
            assert_eq!(
                setting.page,
                darner_game::settings::Page::Picture,
                "{key} must remain a tested picture setting"
            );
            assert!(super::super::parse(setting, value).is_some(), "{key} must offer {value}");
        }
    }

    /// Alt+Enter keeps the mode it switched to in the menu's file, the way
    /// the menu's row does: borderless written, windowed (the default) taken
    /// out, and a switch to what is already kept writes nothing.
    #[test]
    fn alt_enter_keeps_the_display_mode_for_the_next_start() {
        if fixed(STARTS.iter().position(|o| o.key == "display_mode").expect("display_mode")) {
            return; // DARNER_DISPLAY_MODE set where the tests run: the option is fixed
        }
        let dir = std::env::temp_dir().join(format!("darner-extra-alt-enter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = State {
            path: dir.join("settings.ini"),
            file: super::super::file::File::parse(""),
            opts: Vec::new(),
            menu: super::super::menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        };
        let kept = |s: &State| menu::value(s, "display_mode");
        alt_enter_switched(&mut s, true);
        let after_on = kept(&s);
        let file_on = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        alt_enter_switched(&mut s, true);
        let after_again = kept(&s);
        alt_enter_switched(&mut s, false);
        let after_off = kept(&s);
        let file_off = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after_on.as_deref(), Some("borderless"));
        assert!(file_on.contains("display_mode = borderless"), "{file_on:?}");
        assert_eq!(after_again.as_deref(), Some("borderless"));
        assert_eq!(after_off, None);
        assert!(!file_off.contains("display_mode"), "{file_off:?}");
    }


    /// The value each row shows while nothing is kept is what the run does with its variable
    /// unset, as its reader has it (read there, 2026-12-22). A row whose default depends on
    /// the card or the system shows "auto" (`fg_backend`: it showed Darner's own path while
    /// Streamline ran, and a pick of that path was dropped as the default) or, `ray_tracing`,
    /// what runs (`current`). A new row needs its line here.
    #[test]
    fn every_rows_default_is_what_runs_with_nothing_kept() {
        const RUNS: &[(&str, &str)] = &[
            ("achievements", "1"), ("adapter", ""), ("advisor", "1"), ("aim_vignette", "0"), ("aniso", ""),
            ("aspect_ratio", "16:9"), ("audio_heap_lock", "0"), ("bindings_only", "0"), ("card_budget", ""),
            ("card_buffers_min_kb", "1024"), ("chroma_scrub", "0"), ("controls", "auto"), ("cutscene_bars", "1"), ("cutscene_gate", "0"),
            ("dark_title", "auto"), ("darkening_strength", "custom"), ("depth_of_field", "0"), ("display_mode", "windowed"),
            ("distant_rt_shadows", "1"), ("dlc_owned", "0"), ("dlss_preset", "default"), ("ds_haptics", "auto"),
            ("ds_lightbar", "dynamic"), ("ds_trigger_strength", "strong"), ("ds_trigger_strength_left", "same"),
            ("ds_trigger_strength_right", "same"), ("ds_triggers", "auto"), ("dsp_gain", "1"), ("dualsense", "auto"),
            ("early_depth", "1"), ("engine", "native"), ("english_keyboard", "0"), ("fg_backend", "auto"), ("fog_cap", "1"),
            ("force_mfg_rtx40", "0"), ("fps_line", "1"), ("fsr4_int8", "0"), ("game_keyboard", "1"), ("generic_pads", "1"), ("haptics_gain", "8"),
            ("hdr", "0"), ("hdr_max_nits", "auto"), ("hdr_paper_white", "150"), ("heat_haze", "1"), ("hid_pads", "1"),
            ("keep_awake", "1"), ("leave_out", ""), ("lens_flare", "0"), ("light_estimate", "0.8"), ("map_drag_invert", "0"),
            ("map_drag_sensitivity", "2.5"), ("map_key_speed", ""), ("menu_graphs", "1"), ("menu_layout", "middle"),
            ("menu_mouse", "1"), ("mfg_unlocker", "0"), ("mip_bias", ""), ("mirror_light", ""), ("mouse_capture", "1"),
            ("movie_gate", "0"), ("native_mouse", "1"), ("neutral_probe", "0"), ("pace", "0"), ("panel_color", "black"),
            ("panel_corner", "top-left"), ("panel_opacity", "50"), ("panel_scale", "100"), ("panel_small_detail", "1"),
            ("pause_bars", "1"), ("pause_entries", "1"), ("pause_idle", "0"), ("perf_overlay", "0"), ("pipeline_release", "1"),
            ("preload_workers", ""), ("prompts", "auto"), ("rain_range", "1"), ("ram_trim", "driver-cache"),
            ("ray_reconstruction", "0"), ("ray_tracing", "hardware"), ("rebar", "1"), ("record_guard", "1"),
            ("record_side", "0"), ("recording_threads", ""), ("reflection_estimate", "0"), ("rr_preset", ""), ("rrb", "0"),
            ("screen_gradient", "0"), ("screen_overlay", "0"), ("screenshot_folder", "darner"), ("shadow_lift", "0"),
            ("sharpener", "nis"), ("skip_intro", "0"), ("skip_start", "0"), ("skip_title_asserts", "0"), ("stats_cost", "0"),
            ("stats_cpu", "1"), ("stats_fps", "1"), ("stats_game", "1"), ("stats_gpu", "1"), ("stats_gpu_temp", "0"),
            ("stats_graphs", "1"), ("stats_memory", "1"), ("stats_picture", "1"), ("stats_see", ""), ("stats_specs", "1"),
            ("stream_budget", ""), ("stretch", "0"), ("supersampling", "0"), ("tearing", "1"), ("texture_no_wait", "1"),
            ("vignette", "0"), ("water_light", "1"), ("wc_no_back", "1"), ("weather", "game"), ("what_limits_fps", "0"),
            ("wheel_hold", "0"), ("wheel_sensitivity", "0.008"),
        ];
        for row in start_rows() {
            let runs = RUNS.iter().find(|(k, _)| *k == row.key).unwrap_or_else(|| panic!("{}: what runs with nothing kept?", row.key)).1;
            assert_eq!(row.default, runs, "{}", row.key);
        }
    }

    /// Frame generation pacing, pick by pick: automatic keeps nothing, Darner's path and
    /// Streamline are kept, going back to automatic takes the line out. (Darner's path was
    /// the first value: it was dropped, and Streamline ran at the next start.)
    #[test]
    fn frame_generation_pacing_keeps_every_pick_but_automatic() {
        let i = start("fg_backend").expect("the row");
        let dir = std::env::temp_dir().join(format!("darner-fg-backend-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let mut s = State {
            path: dir.join("settings.ini"),
            file: super::super::file::File::parse(""),
            opts: Vec::new(),
            menu: Default::default(),
            manager: None,
            live: false,
            applied: false,
        };
        let mut seen = Vec::new();
        for pick in ["darner", "streamline", "auto", "darner"] {
            let to = STARTS[i].values.iter().position(|(v, _)| *v == pick).expect("a value");
            set(&mut s, i, to);
            seen.push((current(&s, i) == to, menu::value(&s, "fg_backend")));
        }
        let file = std::fs::read_to_string(dir.join("menu_style.ini")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        let kept = |v: &str| (true, Some(v.to_owned()));
        assert_eq!(seen, [kept("darner"), kept("streamline"), (true, None), kept("darner")]);
        assert!(file.contains("fg_backend = darner"), "{file:?}");
    }

    /// `DARNER_FG_BACKEND` from outside shows the choice the run makes.
    #[test]
    fn a_fixed_pacing_row_reads_the_variables_words() {
        let o = &STARTS[start("fg_backend").expect("the row")];
        for (value, token) in [("ngx", "darner"), (" NGX ", "darner"), ("sl", "streamline"), ("Streamline", "streamline"), ("x", "auto")] {
            assert_eq!(o.values[shown_of(o, Some(value), 0)].0, token, "{value:?}");
        }
    }

    #[test]
    fn every_start_option_has_a_default_first_and_distinct_values() {
        for o in STARTS {
            let mut seen: Vec<&str> = Vec::new();
            for (v, _) in o.values {
                assert!(!seen.contains(v), "{}: {v} twice", o.key);
                seen.push(v);
            }
        }
    }

    /// Darner's Memory rows: Darner's defaults first, every dimmed one a
    /// row of its own.
    #[test]
    fn darners_memory_rows_start_at_darners_defaults() {
        let first = |key: &str| STARTS[start(key).unwrap_or_else(|| panic!("{key}"))].values[0].0;
        assert_eq!(first("wc_no_back"), "1");
        assert_eq!(first("texture_no_wait"), "1");
        assert_eq!(first("pipeline_release"), "1");
        assert_eq!(first("soft_views"), "1");
        assert_eq!(first("ram_trim"), "driver-cache");
        assert_eq!(first("audio_heap_lock"), "0");
        assert_eq!(first("inplace_view"), "0");
        assert_eq!(first("texture_pass_budget"), "auto");
        for (key, note) in NOT_IN_BUILD {
            assert!(start(key).is_some(), "{key}");
            assert_eq!(not_in_build(key), Some(*note));
        }
        assert_eq!(not_in_build("ram_trim"), None);
    }

    /// The preload's workers row offers auto first and counts the app's
    /// `DARNER_PRELOAD_JOBS` reads as numbers.
    #[test]
    fn the_preload_workers_row_is_auto_then_counts() {
        let i = start("preload_workers").expect("preload_workers");
        assert_eq!(STARTS[i].first, Some("DARNER_PRELOAD_JOBS"));
        assert_eq!(STARTS[i].values[0], ("", "menu.choice.auto"));
        assert!(STARTS[i].values[1..].iter().all(|(v, _)| v.parse::<usize>().is_ok_and(|n| n > 0)));
    }

    #[test]
    fn stream_budget_offers_mid_6gb_options() {
        let i = start("stream_budget").expect("stream_budget");
        let vals: Vec<&str> = STARTS[i].values.iter().map(|&(v, _)| v).collect();
        assert_eq!(vals, ["", "2000", "2200", "2500", "3000", "4000", "5000", "6000"]);
    }
}
