//! The settings menu's look, as Darner's F1 menu draws it (`darner_gpu::overlay::dmenu`, from
//! Darner's own menu): the tabs along the top, the rows of the tab on the left, what the row
//! picked does and the values it takes on the right. The rows, their values and what
//! changing them does are the menu's (`super::menu`); this file says which tab and section a
//! row is in and hands what the box shows to Darner's painter, which paints a picture the
//! size of the box only when something changes; the overlay blends it over the middle of the
//! game's picture. M switches to the classic panel; if the picture cannot be painted the
//! classic panel is shown instead.

use std::sync::Arc;
#[path = "studio.rs"]
pub(super) mod studio;

use darner_game::settings::{Page, When};

use darner_gpu::overlay::dmenu::{self, BarSpot};

use crate::modules::gameinput::bindings::{self, Action};
use crate::modules::gameinput::mouse;

use super::{State, neural, online, textbox};
use super::menu::{self, BACK, CONFIRM, DOWN, LEFT, NEXT_PAGE, PREV_PAGE, RESET, RESET_ALL, RIGHT, UP};

/// Where the cursor is in the new look.
#[derive(Default)]
pub(super) struct Place {
    pub(super) shortcut: Option<dmenu::Hit>,
    studio: studio::Studio,
    pub(super) expert: bool,
    /// A bar menu (Profile, or the save button's chevron) opened from the simple view's
    /// footer: it is drawn over the footer, and closing it gives the footer its focus back.
    footer_menu: bool,
    tab: usize,
    /// Per tab: the row picked (an index into the tab's rows).
    row: Vec<usize>,
    /// Asking whether to reset the tab's options to their defaults.
    ask_reset: bool,
    /// Asking whether to turn Don't tempt me on.
    ask_tempt: bool,
    /// Choosing a value of the row from its list (Enter opened it): the
    /// value the cursor is on.
    pub(super) choosing: Option<usize>,
    /// The last input came from a pad: its buttons are shown at the foot.
    pub(super) pad: bool,
    /// Where the mouse was at the last poll: hover picks a row only when it moved.
    last_cursor: Option<(u32, u32)>,
    /// The tab under the mouse (lit).
    hover_tab: Option<usize>,
    /// The list's first row on a tab, as last painted or as the wheel put it, and whether the
    /// picked row may be off it (the wheel moved the page): `dmenu::MenuView::top`.
    top: Option<(usize, usize, bool)>,
    /// The search box: the words typed while it is open ('/' opens it, Esc closes it), and
    /// the tab it was opened from (the results are a tab of their own, the last).
    search: Option<String>,
    search_from: usize,
    /// When the live card was last read (it is read again every second while F1 shows).
    pub(super) live_at: Option<std::time::Instant>,
    /// A QUICK card taken with Enter / A / Cross: left and right change its value until
    /// Enter or back lets it go (the arrows otherwise move between the cards).
    pub(super) editing: bool,
    /// The action bar under the list has the focus: the place on it (none: the list).
    pub(super) bar: Option<BarSpot>,
    /// The bar's menu that is open (from which place) and its entry with the focus, an
    /// index into [`entries`].
    pub(super) open: Option<(BarSpot, usize)>,
    /// CONTROLLER BINDINGS' FIND A BUTTON is waiting for a pad button ([`find_poll`]):
    /// whether for everything to be let go first, and since when.
    finding: Option<(bool, std::time::Instant)>,
    /// The Trainer tab's Set hotkey is waiting for a combination ([`capture_poll`]).
    capture: Option<Capture>,
    /// MAP CONTROLLER BUTTONS is asking for a generic pad's buttons one by one ([`map_poll`]).
    mapping: Option<Mapping>,
    /// The text box is open ([`text_poll`]): a row needed words.
    typing: Option<textbox::TextBox>,
}

/// MAP CONTROLLER BUTTONS under way: the step (an index into [`MAP_STEPS`]), the
/// button numbers taken so far (0 none), whether it waits for everything to be let
/// go, and since when the step waits for a press.
#[derive(Clone, Copy, Debug)]
pub(super) struct Mapping {
    step: usize,
    taken: [u16; 20],
    wait: bool,
    since: std::time::Instant,
    /// The pad's D-pad is a hat (read as the D-pad already): its four steps are left out.
    skip_dpad: bool,
}

/// MAP_STEPS' D-pad steps.
const MAP_DPAD: std::ops::Range<usize> = 12..16;

/// What MAP CONTROLLER BUTTONS asks for, in `DARNER_PAD_BUTTONS`' order.
const MAP_STEPS: [&str; 20] = [
    "A", "B", "X", "Y", "LB", "RB", "LT", "RT", "View / Back / Select", "Menu / Start", "LS (left stick click)",
    "RS (right stick click)", "D-pad up", "D-pad down", "D-pad left", "D-pad right", "R4 / right back paddle",
    "L4 / left back paddle", "PR / second right paddle", "PL / second left paddle",
];

/// How long a step waits for a press before it is left empty.
const MAP_SKIP_AFTER: std::time::Duration = std::time::Duration::from_secs(8);

/// A trainer option's hotkey: a pad combination or a key combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hotkey {
    Pad(bindings::Combo),
    Key(u16),
}

/// Set hotkey, waiting: for which option, since when, whether for everything
/// to be let go first, what was down at the last poll, and a combination
/// already in use that a second press of takes over.
#[derive(Clone, Debug)]
struct Capture {
    option: usize,
    since: std::time::Instant,
    wait: bool,
    pad: u32,
    keys: Vec<u8>,
    replace: Option<Hotkey>,
}

/// How long Set hotkey waits.
const CAPTURE_FOR: std::time::Duration = std::time::Duration::from_secs(15);

/// The rows changed while the game runs, oldest first: QUICK's CHANGED THIS SESSION.
static RECENT: std::sync::Mutex<Vec<Item>> = std::sync::Mutex::new(Vec::new());
const RECENT_MAX: usize = 6;

/// A row was changed: it joins CHANGED THIS SESSION (where it stays put, so the cursor on
/// it does not jump).
fn note_recent(item: Item) {
    let setting = matches!(
        item,
        Item::Opt(_) | Item::Start(_) | Item::Text | Item::Heap | Item::See | Item::Console | Item::KeyboardDriving | Item::Mnk | Item::Profile
    );
    let mut recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    if setting && !recent.contains(&item) {
        recent.push(item);
        if recent.len() > RECENT_MAX {
            recent.remove(0);
        }
    }
}

/// A row of a tab: an option (an index into the state's) or the menu's style.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Item {
    Opt(usize),
    Console,
    See,
    /// The size of the new look's text.
    Text,
    /// NVIDIA's shader heap.
    Heap,
    Neural(&'static str),
    /// A row of the Online tab (`super::online`).
    Online(online::Row),
    /// One of `super::extra::STARTS`.
    Start(usize),
    /// Writes every F10 setting to a shareable `.ini` (`super::share`).
    Export,
    /// Reads such a file, chosen in a dialog, and applies it.
    Import,
    /// Writes only the key bindings and the controller's bindings and macros (`super::share`).
    ExportControls,
    /// Reads such a file (or a whole settings export) and applies only those.
    ImportControls,
    /// Starts the game again (two presses): at once (`look.restart`), after
    /// preloading the shaders (`look.preload`) or after clearing them
    /// (`look.clear_shaders`); the text keys' prefix.
    Restart(&'static str),
    /// Keyboard driving (takes effect after a restart).
    KeyboardDriving,
    /// Darner's DARNER FOLDER (`false`) and SHADER CACHE FOLDER (`true`) rows
    /// (`super::tools`, `darner_core::folders`).
    Folder(bool),
    /// Darner's Tools actions (`super::tools`): reset all to play defaults,
    /// export and import the game's save, auto-detect run again, zip logs
    /// for a bug report, close, save and close the game, save.
    ResetAll,
    ExportSave,
    ImportSave,
    AutoDetect,
    ZipLogs,
    /// Player profiles (`crate::profiles`): add one, and restart to choose who plays.
    AddPlayer,
    SwitchPlayer,
    Close,
    SaveQuit,
    SaveNow,
    /// Darner's MOUSE AND KEYBOARD: `enabled` in `controls.ini`, at once.
    Mnk,
    /// One of Darner's KEY BINDINGS: a control of `mouse::CONTROLS`; Enter,
    /// then a key or mouse button puts it on it.
    Bind(usize),
    /// The key layout (`mouse::Profile`: classic, modern, custom), at once.
    Profile,
    /// KEYBIND PRESETS: Enter lists the saved and shared presets (`super::keybinds`).
    KeybindPresets,
    /// An action: every key, the mouse's sensitivity and its switches back to
    /// their defaults (`mouse::reset_defaults`), on a second press.
    ResetControls,
    /// One of the trainer's options (`super::trainer`, an index into
    /// `crate::trainer::ACTIONS`): a switch, or an action Enter runs.
    Trainer(usize),
    /// One of the Trainer tab's sections (`crate::trainer::Section::ALL`' index, or Bound
    /// hotkeys), a card: Enter opens its page, back returns to the cards.
    TrainerFold(usize),
    /// Spawn's row of a class of vehicle (`crate::trainer::VEHICLE_CLASSES`' index): left and
    /// right pick one, Enter lists them and spawns the one taken.
    TrainerVehicle(usize),
    /// Don't tempt me: on (asked first) takes the Trainer tab away until `trainer.ini` has
    /// it off again.
    TrainerTempt,
    /// CONTROLLER BINDINGS: Enter, then a pad button takes the cursor to its row.
    PadFind,
    /// OTHER CONTROLLERS' MAP CONTROLLER BUTTONS: Enter asks for a generic pad's buttons
    /// one by one (kept in `controls.ini`); reset goes back to the pad's own layout.
    PadMap,
    /// A pad button's binding (`bindings::BUTTONS`' index): what it does, one of
    /// `bindings::ACTIONS`, kept in `settings.ini`'s `[controller]`.
    PadBind(usize),
}

struct Section {
    title: &'static str,
    items: Vec<Item>,
}

struct Tab {
    name: &'static str,
    sections: Vec<Section>,
}

/// The tested options' places: tab, then its sections and their keys. A
/// key that is not an option is passed over; `*style` is the menu's style.
const LAYOUT: &[(&str, &[(&str, &[&str])])] = &[
    // QUICK: the rows players change most, drawn as cards (each still in its own tab), then
    // the rows changed this session (`tabs`).
    (
        QUICK,
        &[("look.section.quick", &["+picture_preset", "resolution", "frame_rate", "upscaler", "upscaler_mode", "frame_generation", "+ray_tracing", "reflex"])],
    ),
    // Darner's F1 order: picture, screen effects, lighting, memory, frame
    // generation, display and info, stats panel, controls, tools.
    (
        "look.tab.picture",
        // Darner's Picture rows in Darner's order (`super::picture`): PRESETS (the
        // base's reversible performance preset beside it), RESOLUTION, CONSOLE, ASPECT
        // RATIO, DLSS, FRAME RATE CAP, REFLEX, GPU, DLSS MODEL, SHARPEN AMOUNT,
        // SHARPENER, TEXTURE LOD BIAS; the base's own beside the Darner row
        // nearest them.
        &[
            ("look.section.presets", &["+picture_preset", "+graphics_preset"]),
            (
                "look.section.output",
                &["resolution", "*console", "+aspect_ratio", "+supersampling", "+stretch", "+pause_bars", "+cutscene_bars", "upscaler", "upscaler_mode", "scaling_mode", "frame_rate", "reflex", "frame_warp", "frame_warp_reach", "+adapter"],
            ),
            ("look.section.upscaler", &["+dlss_preset", "upscaler_sharpening", "+sharpener"]),
            ("look.section.detail", &["+mip_bias", "+aniso", "taa", "draw_distance"]),
            ("look.section.world", &["crowd_density", "traffic_density"]),
            ("look.section.ray_tracing", &["+ray_tracing", "+ray_reconstruction", "+rr_preset", "reflection_quality", "+hw_rt_host", "+hw_rt_positions", "+hw_rt_compact"]),
        ],
    ),
    (
        "look.tab.effects",
        &[
            (
                "look.section.effects",
                &["+vignette", "+aim_vignette", "+darkening_strength", "+screen_gradient", "+screen_overlay", "+lens_flare", "+depth_of_field", "+heat_haze", "+weather"],
            ),
            ("look.section.blur", &["motion_blur", "motion_blur_limit", "motion_blur_scale"]),
        ],
    ),
    (
        "look.tab.lighting",
        &[(
            "look.section.image",
            &[
                "+light_estimate",
                "+shadow_lift",
                "exposure",
                "gamma",
                "+neutral_probe",
                "+reflection_estimate",
                "+fog_cap",
                "+water_light",
                "+leave_out",
                "+repainted_textures",
                "+chroma_scrub",
                "+mirror_light",
            ],
        )],
    ),
    // Shadows: the ray-traced ones here, the title's own shadow settings (untested) under them.
    ("look.tab.shadows", &[("look.section.rt_shadows", &["+distant_rt_shadows"])]),
    (
        "look.tab.memory",
        &[
            ("look.section.memory", &["+card_budget", "+stream_budget", "*heap", "+rebar", "+rrb", "nvapi_cvv"]),
            // Darner's Memory rows: its texture quality is the base's texture
            // detail (one row); the rest from `extra::STARTS`.
            ("look.section.copies", &["+wc_no_back", "+inplace_view", "+soft_views", "+texture_no_wait"]),
            ("look.section.texture_memory", &["texture_detail", "+texture_pass_budget"]),
            ("look.section.ram", &["+ram_trim", "+pipeline_release", "+audio_heap_lock"]),
        ],
    ),
    (
        "look.tab.frames",
        &[
            ("look.section.generation", &["frame_generation", "frame_generator", "+fg_backend", "+fsr4_int8", "+cutscene_gate", "+movie_gate"]),
            ("look.section.compat", &["+mfg_unlocker", "+force_mfg_rtx40"]),
        ],
    ),
    (
        "look.tab.display",
        &[
            // Darner's order: what is on the screen, then the window, the start and the rest.
            ("look.section.indicators", &["+what_limits_fps", "+fps_line", "+panel_corner", "+advisor"]),
            ("look.section.hud", &["hud_placement", "hud_scale"]),
            ("look.section.language", &["language"]),
            ("look.section.output", &["+display_mode", "+hdr", "+hdr_paper_white", "+hdr_max_nits", "sync_interval", "+tearing", "+pace"]),
            ("look.section.start", &["+skip_intro", "+skip_start", "+dark_title"]),
            ("look.section.power", &["+keep_awake", "+pause_idle", "+record_side"]),
            ("look.section.achievements", &["+achievements", "+pause_entries"]),
            ("look.section.screenshots", &["+screenshot_folder"]),
            ("look.section.sound", &["+dsp_gain"]),
        ],
    ),
    (
        "look.tab.stats",
        &[
            (
                "look.section.panels",
                &[
                    "+panel_shown",
                    "+perf_overlay",
                    "+stats_see",
                    "+stats_fps",
                    "+stats_game",
                    "+stats_picture",
                    "+stats_gpu",
                    "+stats_gpu_temp",
                    "+stats_memory",
                    "+stats_cpu",
                    "+stats_specs",
                    "+stats_graphs",
                    "+stats_cost",
                    "+panel_scale",
                    "+panel_opacity",
                    "+panel_color",
                ],
            ),
            ("look.section.panel_small", &["+panel_small_detail"]),
        ],
    ),
    (
        "look.tab.controls",
        &[
            // Darner's Controls page: CONTROLS, MOUSE AND KEYBOARD, MOUSE CAPTURE,
            // ENGLISH KEYBOARD; the mouse's rows with DIRECT MOUSE AIM and MAP KEY
            // SPEED; the pads' with OTHER CONTROLLERS and STADIA CONTROLLER; and
            // KEY BINDINGS' list (`fill_bindings`).
            (SHARE_CONTROLS, &[]),
            ("look.section.input", &["+controls", "*mnk", "+game_keyboard", "+mouse_capture", "+english_keyboard"]),
            (
                "look.section.mouse",
                &["+sensitivity", "+native_mouse", "+invert_y", "+lmb_melee", "+menu_mouse", "+wheel_invert",
                    "+mouse_linear_look", "+wheel_sensitivity", "+map_drag_invert", "+map_drag_sensitivity", "+map_key_speed"],
            ),
            ("look.section.camera", &["first_person", "+vehicle_auto_center"]),
            ("look.section.vehicle", &["*keyboard_driving", "+wheel_hold"]),
            ("look.section.binding_options", &["+bindings_only"]),
            (
                "look.section.pad",
                &[
                    "+prompts",
                    "+dualsense",
                    "+ds_triggers",
                    "+ds_trigger_strength",
                    "+ds_trigger_strength_left",
                    "+ds_trigger_strength_right",
                    "+ds_lightbar",
                    "+ds_haptics",
                    "+haptics_gain",
                    "+generic_pads",
                    "*pad_map",
                    "+hid_pads",
                ],
            ),
            (
                "look.section.vibration",
                &[
                    "+vibration_strength",
                    "+trigger_vibration_strength",
                    "+vibration_game",
                    "+vibration_braking",
                    "+vibration_traction",
                    "+vibration_shifts",
                    "+vibration_damage",
                    "+vibration_crashes",
                    "+vibration_landings",
                ],
            ),
            (PAD_BINDINGS, &[]),
            ("look.section.key_strength", &["+lt_strength", "+rt_strength", "+strength_step"]),
            (BINDINGS, &[]),
        ],
    ),
    (
        "look.tab.tools",
        // What the menu does (profiles, export, preload, save...) is on the action bar under
        // every tab ([`entries`]), not here.
        &[
            ("look.section.menu", &["*see", "*text", "+menu_layout", "+menu_graphs"]),
            ("look.section.folders", &["*home_folder", "*cache_folder", "*zip_logs"]),
            ("look.section.shaders", &["+preload_workers", "+engine"]),
        ],
    ),
    // Darner's last tab (`super::advanced`), its rows in Darner's order.
    (
        "look.tab.advanced",
        &[
            ("look.section.ownership", &["+dlc_owned"]),
            (
                "look.section.renderer",
                &[
                    "+early_depth",
                    "+relay",
                    "+card_steps",
                    "+placed_fills",
                    "+narrow_barriers",
                    "+indirect_batch",
                    "+card_buffers_min_kb",
                    "+port_constants",
                    "+thin",
                    "+join_parts",
                    "+async_submit",
                    "+recording_threads",
                    "+bake_flush_narrow",
                ],
            ),
            ("look.section.title_fixes", &["+rain_range", "+record_guard", "+skip_title_asserts"]),
        ],
    ),
];

/// The section of KEY BINDINGS (Darner's): a row per control of
/// `mouse::CONTROLS`, filled in by [`fill_bindings`].
const BINDINGS: &str = "look.section.bindings";

/// CONTROLLER BINDINGS: FIND A BUTTON, then a row per pad button
/// (`bindings::BUTTONS`), filled in by [`fill_pad_bindings`].
const PAD_BINDINGS: &str = "look.section.pad_bindings";
/// The Controls page's first section: Import controls and Export controls (key bindings and
/// the controller's bindings and macros only), filled in by [`fill_share_controls`].
const SHARE_CONTROLS: &str = "look.section.share_controls";

fn fill_share_controls(tabs: &mut [Tab]) {
    for section in tabs.iter_mut().flat_map(|t| t.sections.iter_mut()).filter(|s| s.title == SHARE_CONTROLS) {
        section.items = vec![Item::ImportControls, Item::ExportControls];
    }
}

/// The Trainer tab's one section: the cards (a section each) and Don't tempt me; or, with a
/// section's page open, its rows under the section's name.
const TRAINER_OPTIONS: &str = "trainer.section.options";

fn trainer_rows() -> Vec<Item> {
    match super::trainer::page() {
        None => (0..=super::trainer::BOUND).map(Item::TrainerFold).chain(std::iter::once(Item::TrainerTempt)).collect(),
        Some(k) if super::trainer::is_spawn(k) => (0..super::trainer::vehicle_classes()).map(Item::TrainerVehicle).collect(),
        Some(k) if super::trainer::is_weapons(k) => super::trainer::weapon_classes()
            .chain(std::iter::once(super::trainer::loadout_row()))
            .map(Item::TrainerVehicle)
            .chain(super::trainer::fold_items(k).into_iter().map(Item::Trainer))
            .collect(),
        Some(k) => super::trainer::fold_items(k).into_iter().map(Item::Trainer).collect(),
    }
}

/// How many of the Trainer tab's rows are cards (the cards page; none on a section's).
fn trainer_cards() -> usize {
    if super::trainer::page().is_none() { super::trainer::BOUND + 1 } else { 0 }
}

fn fill_pad_bindings(tabs: &mut [Tab]) {
    for section in tabs.iter_mut().flat_map(|t| t.sections.iter_mut()).filter(|s| s.title == PAD_BINDINGS) {
        section.items = std::iter::once(Item::PadFind).chain((0..bindings::BUTTONS.len()).map(Item::PadBind)).collect();
    }
}

/// How long FIND A BUTTON waits for a press.
const FIND_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// A pad button's name in the language shown.
fn pad_button_name(i: usize) -> String {
    t(&format!("look.padbind.button.{}", bindings::BUTTONS[i].key)).to_owned()
}

/// An action's name in the language shown.
fn pad_action_name(a: Action) -> String {
    match a {
        Action::Title => t("look.padbind.action.default").to_owned(),
        Action::Off => t("look.padbind.action.none").to_owned(),
        Action::Menu => t("look.padbind.action.menu").to_owned(),
        Action::StatsPanel => t("look.padbind.action.stats_panel").to_owned(),
        Action::FirstPerson => t("look.padbind.action.first_person").to_owned(),
        Action::Screenshot => t("look.padbind.action.screenshot").to_owned(),
        Action::Macro(m) => darner_core::i18n::format("look.padbind.action.macro", &[&(m + 1)]),
        Action::Pad(bit) => {
            let name = bindings::BUTTONS.iter().position(|b| b.bit == bit).map(pad_button_name).unwrap_or_default();
            darner_core::i18n::format("look.padbind.action.pad", &[&name])
        }
        Action::Trainer(k) => darner_core::i18n::format("look.padbind.action.trainer", &[&super::trainer::label(k)]),
    }
}

/// The index in `bindings::ACTIONS` of what button `i` is bound to.
fn pad_action_index(i: usize) -> usize {
    let now = bindings::binding(i);
    bindings::ACTIONS.iter().position(|&a| a == now).unwrap_or(0)
}

/// Button `i` bound to `bindings::ACTIONS[to]`: at once, and kept in `settings.ini`.
fn set_pad_binding(s: &mut State, i: usize, to: usize) {
    let Some(&action) = bindings::ACTIONS.get(to) else { return };
    if bindings::binding(i) == action {
        return;
    }
    bindings::set_binding(i, action);
    s.file.set_in(&bindings::key_of(i), &action.text(), bindings::SECTION);
    match super::save(&s.path, &s.file.text()) {
        Ok(()) => println!(
            "settings       menu: controller {} -> {} ({})",
            bindings::key_of(i),
            action.text(),
            s.path.display()
        ),
        Err(e) => s.menu.note = Some(darner_core::i18n::format("look.padbind.not_saved", &[&e])),
    }
}

/// Option `i`'s hotkeys as its row shows them: its pad combinations, then its key.
fn hotkey_shown(i: usize, playstation: bool) -> String {
    let pad = bindings::combos_of(Action::Trainer(i)).into_iter().map(|c| c.shown(playstation));
    let key = Some(crate::trainer::key(i)).filter(|&k| k != 0).map(|k| super::trainer::key_name(k).to_uppercase());
    pad.chain(key).collect::<Vec<_>>().join("  /  ")
}

/// What a hotkey is shown as.
fn hotkey_name(h: Hotkey) -> String {
    match h {
        Hotkey::Pad(c) => c.shown(crate::modules::gameinput::playstation_pad_present()),
        Hotkey::Key(k) => super::trainer::key_name(k),
    }
}

/// Darner's own keys: the menus and panels they open, never a trainer key.
const DARNERS_KEYS: [u8; 6] = [0x1B, 0x70, 0x72, 0x76, 0x79, 0x7A];

/// Who has `h` now, but option `i` (a locale-ready name), or why it cannot be had (`Err`).
fn hotkey_owner(h: Hotkey, i: usize) -> Result<Option<String>, String> {
    match h {
        Hotkey::Pad(c) => {
            if let Some(why) = bindings::refusal(c) {
                return Err(t(why).to_owned());
            }
            Ok(match bindings::bound_at(c) {
                Action::Title => None,
                Action::Trainer(j) if j == i => None,
                Action::Trainer(j) => Some(super::trainer::label(j)),
                other => Some(pad_action_name(other)),
            })
        }
        Hotkey::Key(k) if k & 0xFF00 == 0 && DARNERS_KEYS.contains(&(k as u8)) => Err(t("trainer.combo.darner_key").to_owned()),
        Hotkey::Key(k) => Ok(crate::trainer::key_owner(k, i).map(super::trainer::label)),
    }
}

/// The Trainer tab's Set hotkey for option `i` (Triangle / Y, F or H on its row).
pub(super) fn start_capture(s: &mut State, i: usize) {
    s.menu.look.capture =
        Some(Capture { option: i, since: std::time::Instant::now(), wait: true, pad: 0, keys: Vec::new(), replace: None });
    // The menu's own pad bindings do not act while it listens.
    bindings::finding(true);
    s.menu.note = Some(darner_core::i18n::format("trainer.hotkey.prompt", &[&super::trainer::label(i)]));
}

fn stop_capture(s: &mut State, note: String) {
    s.menu.look.capture = None;
    bindings::finding(false);
    s.menu.note = Some(note);
}

/// Option `i`'s pad combinations all unbound (in force and in the file).
fn clear_pad_hotkeys(s: &mut State, i: usize) {
    for c in bindings::combos_of(Action::Trainer(i)) {
        bindings::set_combo(c, Action::Title);
        s.file.set_in(&c.key(), "default", bindings::SECTION);
    }
}

/// `h` given to option `i` (its old one of the same kind let go), and saved: the note.
fn bind_hotkey(s: &mut State, i: usize, h: Hotkey) -> String {
    match h {
        Hotkey::Pad(c) => {
            clear_pad_hotkeys(s, i);
            let action = Action::Trainer(i);
            bindings::set_combo(c, action);
            s.file.set_in(&c.key(), &action.text(), bindings::SECTION);
            if let Err(e) = super::save(&s.path, &s.file.text()) {
                return darner_core::i18n::format("look.padbind.not_saved", &[&e]);
            }
            println!("settings       trainer: {} = {}", c.key(), action.text());
        }
        Hotkey::Key(k) => {
            if let Err(e) = super::trainer::bind_key(&s.path, i, k) {
                return e;
            }
        }
    }
    darner_core::i18n::format("trainer.hotkey.bound", &[&super::trainer::label(i), &hotkey_name(h)])
}

/// What a poll's newly pressed input asks of Set hotkey.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    Nothing,
    Cancel,
    Clear,
    /// A lone title button: it needs a modifier.
    NeedsModifier,
    Set(Hotkey),
}

/// Reads one poll for Set hotkey: `pad` and `keys` held now, `pad_before` and
/// `keys_before` at the last poll (the bits are `bindings::BUTTONS`').
fn capture_step(pad: u32, pad_before: u32, keys: &[u8], keys_before: &[u8]) -> Asked {
    use crate::modules::gameinput::bindings::{BUTTONS, MODIFIERS};
    // A key: Esc cancels, Delete or Backspace clears, any other with the Ctrl, Shift, Alt held.
    if let Some(&vk) = keys.iter().find(|&&vk| !keys_before.contains(&vk) && crate::trainer::modifier_of(vk) == 0) {
        return match vk {
            0x1B => Asked::Cancel,
            0x2E | 0x08 => Asked::Clear,
            vk => Asked::Set(Hotkey::Key(u16::from(mouse::normalize_rebind_vk(vk)) | crate::trainer::modifiers_held(keys, vk))),
        };
    }
    let newly = pad & !pad_before;
    let is_modifier = |b: usize| MODIFIERS.iter().any(|&(m, _)| m == b);
    // The newest press that is no modifier (the touchpad's click over the View it gives).
    let Some(button) = (0..BUTTONS.len()).rev().find(|&b| newly & BUTTONS[b].bit != 0 && !is_modifier(b)) else {
        return Asked::Nothing;
    };
    let held_before = pad & !newly;
    let modifier = MODIFIERS.iter().position(|&(m, _)| held_before & BUTTONS[m].bit != 0);
    let combo = bindings::Combo { modifier, button };
    match (modifier, BUTTONS[button].key) {
        (None, "b") => Asked::Cancel,
        (None, "x") => Asked::Clear,
        _ if modifier.is_none() && bindings::refusal(combo).is_some() => Asked::NeedsModifier,
        _ => Asked::Set(Hotkey::Pad(combo)),
    }
}

/// One poll while Set hotkey listens: none when it does not, else whether the
/// menu is to be drawn again (and the press kept from it).
pub(super) fn capture_poll(s: &mut State, held: u32, raw_vks: &[u8], now: std::time::Instant) -> Option<bool> {
    let c = s.menu.look.capture.clone()?;
    let pad = bindings::raw_held();
    if now.duration_since(c.since) >= CAPTURE_FOR {
        stop_capture(s, t("trainer.hotkey.timeout").to_owned());
        return Some(true);
    }
    if c.wait {
        if pad == 0 && raw_vks.is_empty() && held & (CONFIRM | RESET_ALL) == 0 {
            s.menu.look.capture = Some(Capture { wait: false, pad: 0, keys: Vec::new(), ..c });
        }
        return Some(false);
    }
    let asked = capture_step(pad, c.pad, raw_vks, &c.keys);
    if let Some(live) = s.menu.look.capture.as_mut() {
        live.pad = pad;
        live.keys = raw_vks.to_vec();
    }
    let i = c.option;
    match asked {
        Asked::Nothing => Some(false),
        Asked::Cancel => {
            stop_capture(s, t("trainer.hotkey.cancelled").to_owned());
            Some(true)
        }
        Asked::Clear => {
            clear_pad_hotkeys(s, i);
            let note = match super::save(&s.path, &s.file.text()).map_err(|e| e.to_string()).and_then(|()| super::trainer::bind_key(&s.path, i, 0)) {
                Ok(()) => darner_core::i18n::format("trainer.hotkey.cleared", &[&super::trainer::label(i)]),
                Err(e) => e,
            };
            stop_capture(s, note);
            Some(true)
        }
        Asked::NeedsModifier => {
            s.menu.note = Some(t("trainer.combo.needs_modifier").to_owned());
            Some(true)
        }
        Asked::Set(h) => match hotkey_owner(h, i) {
            Err(why) => {
                s.menu.note = Some(darner_core::i18n::format("trainer.hotkey.refused", &[&hotkey_name(h), &why]));
                Some(true)
            }
            Ok(Some(owner)) if c.replace != Some(h) => {
                if let Some(live) = s.menu.look.capture.as_mut() {
                    live.replace = Some(h);
                }
                s.menu.note = Some(darner_core::i18n::format("trainer.hotkey.taken", &[&hotkey_name(h), &owner]));
                Some(true)
            }
            Ok(_) => {
                let note = bind_hotkey(s, i, h);
                stop_capture(s, note);
                Some(true)
            }
        },
    }
}

/// H on a trainer option's row: Set hotkey, as Triangle / Y / F.
pub(super) fn hotkey_key(s: &mut State, fresh: &[u8]) -> bool {
    if !fresh.contains(&0x48) || s.menu.look.capture.is_some() || s.menu.look.bar.is_some() || s.menu.look.choosing.is_some() {
        return false;
    }
    let tabs = tabs(s);
    let tab = s.menu.look.tab.min(tabs.len() - 1);
    if tabs[tab].name != TRAINER {
        return false;
    }
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row.get(tab).copied().unwrap_or(0).min(list.len().saturating_sub(1));
    match list.get(at) {
        Some(&Item::Trainer(i)) => {
            start_capture(s, i);
            true
        }
        _ => false,
    }
}

/// Whether MAP CONTROLLER BUTTONS is asking.
pub(super) fn mapping_now(s: &State) -> bool {
    s.menu.look.mapping.is_some()
}

/// MAP CONTROLLER BUTTONS starts: with a generic pad open, it asks for A first.
fn start_mapping(s: &mut State) {
    use crate::modules::gameinput::generic_count;
    if generic_count() == 0 {
        s.menu.note = Some(t("look.padmap.no_pad").to_owned());
        return;
    }
    let skip_dpad = crate::modules::gameinput::generic_has_hat();
    s.menu.look.mapping = Some(Mapping { step: 0, taken: [0; 20], wait: true, since: std::time::Instant::now(), skip_dpad });
    bindings::finding(true);
    s.menu.note = Some(map_prompt(0));
}

fn map_prompt(step: usize) -> String {
    darner_core::i18n::format("look.padmap.prompt", &[&MAP_STEPS[step], &(step + 1)])
}

/// The map's end: kept when anything was taken (`save`), the note given.
fn finish_mapping(s: &mut State, taken: [u16; 20], save: bool) {
    s.menu.look.mapping = None;
    bindings::finding(false);
    if !save || taken.iter().all(|&n| n == 0) {
        s.menu.note = Some(t("look.padmap.cancelled").to_owned());
        return;
    }
    let text = crate::modules::gameinput::generic_text_of(&taken);
    println!("controls       generic pad buttons mapped: {text}");
    s.menu.note = Some(match mouse::set_pad_buttons(Some(&text)) {
        Ok(_) if std::env::var_os("DARNER_PAD_BUTTONS").is_some() => darner_core::i18n::format("look.padmap.env_wins", &[&text]),
        Ok(_) => darner_core::i18n::format("look.padmap.done", &[&text]),
        Err(e) => darner_core::i18n::format("look.padmap.not_saved", &[&e]),
    });
}

/// One poll while MAP CONTROLLER BUTTONS asks: none when it does not; else whether the
/// menu needs drawing again. Each step waits for everything to be let go, then takes
/// the next generic pad button pressed (one already taken is refused); Backspace, or
/// [`MAP_SKIP_AFTER`] without a press, leaves the step empty; Enter keeps what was
/// taken and ends; Esc ends without keeping anything.
pub(super) fn map_poll(s: &mut State, raw_vks: &[u8], now: std::time::Instant) -> Option<bool> {
    let mut m = s.menu.look.mapping?;
    let pad = crate::modules::gameinput::generic_held();
    let step = map_step(&mut m, &pad, raw_vks, now);
    s.menu.look.mapping = Some(m);
    match step {
        MapStep::Waiting => Some(false),
        MapStep::Cancel => {
            finish_mapping(s, m.taken, false);
            Some(true)
        }
        MapStep::Done => {
            finish_mapping(s, m.taken, true);
            Some(true)
        }
        MapStep::Taken(other) => {
            s.menu.note = Some(darner_core::i18n::format("look.padmap.taken", &[&MAP_STEPS[other], &MAP_STEPS[m.step]]));
            Some(true)
        }
        MapStep::Next => {
            s.menu.note = Some(map_prompt(m.step));
            Some(true)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum MapStep {
    Waiting,
    Cancel,
    Done,
    /// The button pressed is already the one for that step.
    Taken(usize),
    Next,
}

/// [`map_poll`]'s steps on their own: `pad` the generic buttons held, `keys` the keys.
fn map_step(m: &mut Mapping, pad: &[u16], keys: &[u8], now: std::time::Instant) -> MapStep {
    if keys.contains(&0x1B) {
        return MapStep::Cancel;
    }
    if m.wait {
        if pad.is_empty() && keys.is_empty() {
            m.wait = false;
            m.since = now;
        }
        return MapStep::Waiting;
    }
    if keys.contains(&0x0D) {
        return MapStep::Done;
    }
    let number = if keys.contains(&0x08) || now.duration_since(m.since) >= MAP_SKIP_AFTER {
        0
    } else if let Some(&b) = pad.first() {
        if let Some(other) = m.taken.iter().position(|&n| n == b) {
            m.wait = true;
            return MapStep::Taken(other);
        }
        b
    } else {
        return MapStep::Waiting;
    };
    m.taken[m.step] = number;
    m.step += 1;
    if m.skip_dpad && MAP_DPAD.contains(&m.step) {
        m.step = MAP_DPAD.end;
    }
    m.wait = true;
    m.since = now;
    if m.step >= MAP_STEPS.len() { MapStep::Done } else { MapStep::Next }
}

/// FIND A BUTTON no longer waits (F1 closed, or it found one).
pub(super) fn stop_finding(s: &mut State) {
    s.menu.look.finding = None;
    // MAP CONTROLLER BUTTONS too (F1 closed): nothing is kept.
    s.menu.look.mapping = None;
    // Set hotkey too (F1 closed): nothing is bound.
    s.menu.look.capture = None;
    bindings::finding(false);
}

/// One poll while FIND A BUTTON waits: none when it does not; else whether it is over (a
/// button found, Esc, or [`FIND_FOR`] passed). It waits for everything to be let go, then
/// takes the cursor to the row of the next pad button pressed: the most particular of
/// what is down (the touchpad's click over the View it also gives).
pub(super) fn find_poll(s: &mut State, held: u32, raw_vks: &[u8], now: std::time::Instant) -> Option<bool> {
    let (wait, since) = s.menu.look.finding?;
    let down = bindings::raw_held();
    if raw_vks.contains(&0x1B) || now.duration_since(since) >= FIND_FOR {
        stop_finding(s);
        s.menu.note = Some(t("look.padbind.find.none").to_owned());
        return Some(true);
    }
    if wait {
        if down == 0 && held & CONFIRM == 0 {
            s.menu.look.finding = Some((false, since));
        }
        return Some(false);
    }
    let Some(i) = bindings::BUTTONS.iter().rposition(|b| down & b.bit != 0) else {
        return Some(false);
    };
    stop_finding(s);
    let tabs = tabs(s);
    let found = tabs.iter().enumerate().filter(|(_, tab)| tab.name != QUICK && tab.name != SEARCH).find_map(|(ti, tab)| {
        rows(tab).iter().position(|&item| item == Item::PadBind(i)).map(|ri| (ti, ri))
    });
    if let Some((ti, ri)) = found {
        s.menu.look.tab = ti;
        s.menu.look.row.resize(tabs.len().max(ti + 1), 0);
        s.menu.look.row[ti] = ri;
        s.menu.look.top = None;
        s.menu.look.bar = None;
    }
    s.menu.note = Some(darner_core::i18n::format("look.padbind.find.found", &[&pad_button_name(i)]));
    Some(true)
}

/// The rows of KEY BINDINGS' section: the key layout (the classic F10
/// Controls tab's profile), every control the keys and mouse buttons can be
/// put on, then the action that resets them all (its Reset defaults).
fn fill_bindings(tabs: &mut [Tab], profile: mouse::Profile) {
    for section in tabs.iter_mut().flat_map(|t| t.sections.iter_mut()).filter(|s| s.title == BINDINGS) {
        section.items = [Item::Profile, Item::KeybindPresets].into_iter()
            .chain(mouse::CONTROLS.iter().enumerate()
                .filter(|(_, meta)| mouse::supports_binding(profile, meta.key))
                .map(|(i, _)| Item::Bind(i)))
            .chain(std::iter::once(Item::ResetControls))
            .collect();
    }
}

/// The key layouts' names, in `mouse::Profile::ALL`'s order.
fn profile_name(p: mouse::Profile) -> &'static str {
    t(match p {
        mouse::Profile::Darner => "look.profile.darner",
        mouse::Profile::Classic => "look.profile.classic",
        mouse::Profile::Modern => "look.profile.modern",
        mouse::Profile::Custom => "look.profile.custom",
    })
}

fn profile_index() -> usize {
    mouse::Profile::ALL.iter().position(|&p| p == mouse::profile()).unwrap_or(0)
}

/// The key layout set (live, kept in `controls.ini`), as the classic tab does.
fn set_profile(s: &mut State, to: usize) {
    let p = mouse::Profile::ALL[to.min(mouse::Profile::ALL.len() - 1)];
    if p == mouse::profile() {
        return;
    }
    match mouse::set_profile(p) {
        Ok(path) => println!("settings       menu: key layout -> {} ({})", p.as_str(), path.display()),
        Err(e) => s.menu.note = Some(darner_core::i18n::format("look.mnk.not_saved", &[&e])),
    }
}

/// Whether MOUSE AND KEYBOARD is fixed by what goes first: `DARNER_CONTROLS`
/// (pad or mnk) or `DARNER_MNK`.
fn mnk_fixed() -> Option<&'static str> {
    if mouse::controls_mode() != mouse::ControlsMode::Auto {
        Some("DARNER_CONTROLS")
    } else if std::env::var_os("DARNER_MNK").is_some_and(|v| !v.is_empty()) {
        Some("DARNER_MNK")
    } else {
        None
    }
}

/// A control's keys as KEY BINDINGS shows them: none in the language shown.
fn binding_shown(control: usize) -> String {
    let shown = mouse::format_binding(mouse::CONTROLS[control].key);
    if shown == "(unbound)" { t("look.bind.none").to_owned() } else { shown }
}

/// The untested options' tabs, by their keys.
const UNTESTED_TABS: [&str; 4] = ["look.tab.quality", "look.tab.shadows", "look.tab.textures", "look.tab.water"];

/// The Darner tab each group of untested options sits in (as [`UNTESTED_TABS`]): the
/// title's quality settings under Picture, its shadows and water under Lighting, its
/// textures under Memory (where Darner keeps texture quality), each a section of its own
/// named by the group.
const UNTESTED_INTO: [&str; 4] = ["look.tab.picture", "look.tab.shadows", "look.tab.memory", "look.tab.lighting"];

/// The trainer's tab (`super::trainer`).
const TRAINER: &str = "look.tab.trainer";
const ONLINE: &str = "online.tab";
/// The trainer tab's credit line: Darner's trainer is a small part of worldsmith's.
const TRAINER_CREDIT: &str = "Based on worldsmith by worldsmithh (git.gtahub.st/WorldSmith/WorldSmithTrainerVI). \
    For a full trainer, we recommend using theirs.";
/// The same credit line in Chinese, keeping the attribution name and link.
const TRAINER_CREDIT_ZH: &str = "基于 worldsmith by worldsmithh（git.gtahub.st/WorldSmith/WorldSmithTrainerVI）制作。完整版修改器推荐使用他们的作品。";

/// The QUICK tab, first: its first section's rows drawn as cards.
const QUICK: &str = "look.tab.quick";
/// The search's results: a tab after the others, shown while the box is open.
const SEARCH: &str = "look.tab.search";
/// The results' section (its heading says how many match).
const RESULTS: &str = "look.section.results";

fn untested_tab(key: &str) -> usize {
    if key.contains("shadow") || key.starts_with("rt_") {
        1
    } else if key.starts_with("water") || key.starts_with("volumetrics") {
        3
    } else if key.starts_with("tex_")
        || key.contains("lod")
        || key.contains("texture")
        || key.contains("mip")
        || key.contains("cull")
        || key.contains("decoration")
        || key == "object_detail_distance"
    {
        2
    } else {
        0
    }
}

/// The tabs with the options there are, every option in one of them.
fn tabs(s: &State) -> Vec<Tab> {
    let find = |key: &str| s.opts.iter().position(|o| o.def.key == key);
    let mut placed = vec![false; s.opts.len()];
    let mut tabs: Vec<Tab> = LAYOUT
        .iter()
        .map(|(name, sections)| Tab {
            name,
            sections: sections
                .iter()
                .map(|(title, keys)| Section {
                    title,
                    items: keys
                        .iter()
                        .filter_map(|&k| {
                            if k == "*see" {
                                return Some(Item::See);
                            }
                            if k == "*text" {
                                return Some(Item::Text);
                            }
                            if k == "*heap" {
                                return Some(Item::Heap);
                            }
                            if let Some(item) = tools_item(k) {
                                return Some(item);
                            }
                            if k == "*keyboard_driving" {
                                return Some(Item::KeyboardDriving);
                            }
                            if k == "*mnk" {
                                return Some(Item::Mnk);
                            }
                            if k == "*pad_map" {
                                return Some(Item::PadMap);
                            }
                            if let Some(key) = k.strip_prefix('+') {
                                return super::extra::start(key).map(Item::Start);
                            }
                            if k == "*console" {
                                return Some(Item::Console);
                            }
                            // Tested options, and an untested one a section names (it then
                            // leaves the untested group).
                            let o = find(k).filter(|&o| matches!(s.opts[o].def.page, Page::Picture | Page::Untested))?;
                            placed[o] = true;
                            // Frame Warp only where the card offers it (NGX ready).
                            if (k == "frame_warp" || k == "frame_warp_reach") && !darner_gpu::dlss::framewarp::offered() {
                                return None;
                            }
                            Some(Item::Opt(o))
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    let after_picture = tabs.iter().position(|t| t.name == "look.tab.picture").map_or(1, |i| i+1);
    tabs.insert(after_picture, Tab {
        name: "DLSS 5",
        sections: vec![Section {
            title: "Neural rendering",
            items: neural::rows().map(Item::Neural).collect(),
        }],
    });
    // The trainer's tab, after Controls (`super::trainer`).
    let after_controls = tabs.iter().position(|t| t.name == "look.tab.controls").map_or(tabs.len(), |i| i + 1);
    // Don't tempt me: no Trainer tab.
    if !crate::trainer::locked() {
        let title = super::trainer::page().map_or(TRAINER_OPTIONS, super::trainer::section_key);
        tabs.insert(after_controls, Tab { name: TRAINER, sections: vec![Section { title, items: trainer_rows() }] });
    }
    // Online, a tab of its own after the Trainer's (`super::online`).
    let after_trainer = tabs.iter().position(|t| t.name == TRAINER).or_else(|| tabs.iter().position(|t| t.name == "look.tab.controls")).map_or(tabs.len(), |i| i + 1);
    tabs.insert(after_trainer, Tab { name: ONLINE, sections: vec![Section { title: online::section(online::page()), items: online::rows(&s.path).into_iter().map(Item::Online).collect() }] });
    fill_bindings(&mut tabs, mouse::profile());
    fill_pad_bindings(&mut tabs);
    // Controls was a mile long: Input mode Controller leaves out the keyboard's and mouse's
    // sections, Keyboard and mouse the controller's; Auto leaves out the keyboard's while a
    // pad is in hand. Search finds them all (anth_iv, 12-17).
    if s.menu.look.search.is_none() {
        let mode = menu::value(s, "controls").or_else(|| std::env::var("DARNER_CONTROLS").ok()).unwrap_or_default();
        let (no_keys, no_pad) = match mode.trim() {
            "pad" | "dualsense" => (true, false),
            "mnk" => (false, true),
            _ => (s.menu.look.pad, false),
        };
        if let Some(controls) = tabs.iter_mut().find(|t| t.name == "look.tab.controls") {
            controls.sections.retain(|sec| {
                let keys = matches!(sec.title, BINDINGS | "look.section.mouse" | "look.section.key_strength" | "look.section.binding_options");
                let pad = matches!(sec.title, PAD_BINDINGS | "look.section.pad" | "look.section.vibration");
                !(keys && no_keys || pad && no_pad)
            });
        }
    }
    fill_share_controls(&mut tabs);
    // Tested options this layout does not name: under "Other" in the first tab.
    let other: Vec<Item> = (0..s.opts.len())
        .filter(|&o| !placed[o] && s.opts[o].def.page == Page::Picture)
        .map(Item::Opt)
        .collect();
    if let Some(picture) = tabs.iter_mut().find(|t| t.name == "look.tab.picture") {
        picture.sections.push(Section { title: "look.section.other", items: other });
    }
    let mut untested: Vec<Vec<Item>> = vec![Vec::new(); UNTESTED_TABS.len()];
    for (o, opt) in s.opts.iter().enumerate() {
        if opt.def.page == Page::Untested && !placed[o] {
            untested[untested_tab(opt.def.key)].push(Item::Opt(o));
        }
    }
    for ((title, into), items) in UNTESTED_TABS.iter().zip(UNTESTED_INTO).zip(untested) {
        match tabs.iter_mut().find(|t| t.name == into) {
            Some(tab) => tab.sections.push(Section { title, items }),
            None => tabs.push(Tab { name: title, sections: vec![Section { title, items }] }),
        }
    }
    for t in &mut tabs {
        t.sections.retain(|s| !s.items.is_empty());
    }
    tabs.retain(|t| !t.sections.is_empty());
    if !s.menu.look.expert {
        // Preserve each section and its settings, including dynamically populated bindings.
        let mut pages: Vec<Tab> = Vec::new();
        for page in tabs {
            let name = match page.name {
                "look.tab.effects" | "look.tab.lighting" | "look.tab.shadows"
                | "look.tab.frames" | "look.tab.memory" => "look.tab.picture",
                "look.tab.stats" => "look.tab.display",
                "look.tab.tools" => "look.tab.advanced",
                other => other,
            };
            if let Some(group) = pages.iter_mut().find(|g| g.name == name) {
                group.sections.extend(page.sections);
            } else {
                pages.push(Tab { name, sections: page.sections });
            }
        }
        let order = [QUICK, "look.tab.picture", "DLSS 5", "look.tab.controls", "look.tab.display", "look.tab.advanced", TRAINER, ONLINE];
        pages.sort_by_key(|p| order.iter().position(|&k| k == p.name).unwrap_or(order.len()));
        tabs = pages;
    }
    // Search keeps the full catalog. Outside search, keep specialized controls in Expert.
    if !s.menu.look.expert && s.menu.look.search.is_none() {
        for page in &mut tabs {
            if !matches!(page.name,"look.tab.picture"|"look.tab.advanced"|"DLSS 5") {continue}
            for section in &mut page.sections {
                section.items.retain(|i|match *i {
                    Item::Opt(o)=>matches!(s.opts[o].def.key,
                        "resolution"|"frame_rate"|"frame_generation"|"reflex"|"upscaler"|"upscaler_mode"|
                        "upscaler_sharpening"|"texture_detail"|"motion_blur"|"exposure"|"gamma"|"reflection_quality"|"scaling_mode")
                        && !unused(s,&s.opts[o]),
                    Item::Start(n)=>matches!(super::extra::STARTS[n].key,
                        "picture_preset"|"graphics_preset"|"aspect_ratio"|"ray_tracing"|"ray_reconstruction"|"sharpener"|"shadow_lift"
                        // The menu's own layout: never only in Expert, or a column with its
                        // switch out of reach leaves no way back (anth_iv, 12-17).
                        |"menu_layout"|"menu_graphs"
                        // Which way the title starts: the way back from one that does not work here.
                        |"engine"),
                    Item::Neural(_)=>true,
                    Item::Heap=>false,
                    _=>true,
                });
            }
            page.sections.retain(|sec|!sec.items.is_empty());
            if page.sections.is_empty(){page.sections.push(Section{title:"look.section.presets",items:vec![Item::Text,Item::See]});}
        }
    }
    // QUICK's second part: the rows changed this session that are not cards already.
    if let Some(quick) = tabs.iter_mut().find(|t| t.name == QUICK) {
        if let Some(first) = quick.sections.first_mut() {
            first.items.insert(6.min(first.items.len()), Item::Neural("enabled"));
        }
        let cards: Vec<Item> = quick.sections.first().map(|s| s.items.clone()).unwrap_or_default();
        let pinned:Vec<_>=studio::pins(s).iter().copied().filter(|i|!cards.contains(i)).collect();
        if !pinned.is_empty(){quick.sections.push(Section{title:"look.simple.favorites",items:pinned.clone()});}
        let recent: Vec<Item> = RECENT.lock().unwrap_or_else(|e| e.into_inner()).iter().copied().filter(|i| !cards.contains(i) && !pinned.contains(i)).collect();
        if !recent.is_empty() {
            quick.sections.push(Section { title: "look.section.recent", items: recent });
        }
    }
    // The search's results: every row whose name has all the words typed, once, in the
    // order of the tabs (not QUICK's copies). The English names count too: a language typed
    // through an input method (Chinese, Japanese, Korean) reaches the box as plain letters.
    if let Some(words) = &s.menu.look.search {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let mut found: Vec<Item> = Vec::new();
        for t in tabs.iter().filter(|t| t.name != QUICK) {
            for section in &t.sections {
                for &item in &section.items {
                    if !found.contains(&item) && named(&words, || format!("{} {}", label_of(s, item), t_section(section.title))) {
                        found.push(item);
                    }
                }
            }
        }
        // The trainer's options too, their section's page open or not: by name, section and hotkey.
        for (i, d) in crate::trainer::ACTIONS.iter().enumerate().filter(|&(i, _)| !crate::trainer::locked() && !crate::trainer::in_group(i)) {
            let name = || format!("{} {} {}", super::trainer::label(i), t(d.section.locale_key()), hotkey_shown(i, false));
            if !found.contains(&Item::Trainer(i)) && named(&words, name) {
                found.push(Item::Trainer(i));
            }
        }
        tabs.push(Tab { name: SEARCH, sections: vec![Section { title: RESULTS, items: found }] });
    }
    tabs
}

/// Whether the search's `words` (small letters) are all in `name`, in the language shown or
/// all in English; no words, no match.
fn named(words: &[String], name: impl Fn() -> String) -> bool {
    use darner_core::i18n;
    let has = |name: String| {
        let name = name.to_lowercase();
        words.iter().all(|w| name.contains(w.as_str()))
    };
    !words.is_empty() && (has(name()) || (i18n::language() != "en" && has(i18n::in_english(&name))))
}

/// The letter a key puts in the search box: the keyboard layout's own where it is a letter
/// or a digit (Cyrillic, umlauts), else the key's plain one.
fn search_letter(vk: u8) -> Option<char> {
    let plain = match vk {
        0x30..=0x39 | 0x41..=0x5A => Some((vk as char).to_ascii_lowercase()),
        0x60..=0x69 => Some((b'0' + (vk - 0x60)) as char),
        0x20 => Some(' '),
        0xBD | 0x6D => Some('-'),
        _ => None,
    };
    let own = if matches!(vk, 0x41..=0x5A | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2) { textbox::typed(vk) } else { None };
    own.filter(|c| c.is_alphanumeric()).and_then(|c| c.to_lowercase().next()).or(plain)
}

/// A section's heading in the language shown (the untested groups are named by tab keys).
fn t_section(title: &'static str) -> &'static str {
    t(title)
}

/// A row's name as the list shows it (for the search).
fn label_of(s: &State, item: Item) -> String {
    match item {
        Item::Opt(o) => menu::setting_label(s.opts[o].def).to_owned(),
        Item::Start(i) => t(&format!("look.start.{}.label", super::extra::STARTS[i].key)).to_owned(),
        Item::Bind(i) => t(&format!("look.bind.{}", mouse::CONTROLS[i].key)).to_owned(),
        Item::Text => t("look.text.label").to_owned(),
        Item::Neural(k) => neural::label(k),
        Item::Online(r) => online::label(&s.path, r),
        Item::Trainer(i) => super::trainer::label(i),
        Item::TrainerFold(k) => super::trainer::fold_label(k),
        Item::TrainerVehicle(c) => super::trainer::class_label(c),
        Item::TrainerTempt => t("trainer.tempt.label").to_owned(),
        Item::Heap => t("look.heap.label").to_owned(),
        Item::See => t("look.see.label").to_owned(),
        Item::Console => t("look.console.label").to_owned(),
        Item::KeyboardDriving => t("controls.keyboard_driving.label").to_owned(),
        Item::Mnk => t("look.mnk.label").to_owned(),
        Item::Profile => t("look.profile.label").to_owned(),
        Item::ResetControls => t("look.reset_controls.label").to_owned(),
        Item::PadFind => t("look.padbind.find.label").to_owned(),
        Item::PadMap => t("look.padmap.label").to_owned(),
        Item::PadBind(i) => pad_button_name(i),
        Item::Folder(cache) => t(if cache { "look.cache_folder.label" } else { "look.home_folder.label" }).to_owned(),
        item => action_key(item).map(|key| t(&format!("{key}.label")).to_owned()).unwrap_or_default(),
    }
}

/// Whether the search box is open (its letters are not the menu's keys then).
pub(super) fn searching(s: &State) -> bool {
    s.menu.look.search.is_some()
}

/// The keys pressed this poll (down now, not at the last), for the search box: '/' opens
/// it; while open, letters, digits and spaces type, Backspace takes one back and Esc
/// closes it. Whether the menu is to be painted again.
pub(super) fn search_input(s: &mut State, pressed: &[u8]) -> bool {
    if s.menu.look.choosing.is_some() || (s.menu.look.ask_reset || s.menu.look.ask_tempt) || super::tools::list_open() {
        return false;
    }
    let Some(mut words) = s.menu.look.search.clone() else {
        if pressed.iter().any(|&vk| vk == 0xBF || vk == 0x6F) {
            s.menu.look.shortcut = None;
            s.menu.look.search_from = s.menu.look.tab;
            s.menu.look.search = Some(String::new());
            s.menu.look.tab = tabs(s).len() - 1;
            s.menu.look.row.resize(s.menu.look.tab + 1, 0);
            s.menu.look.row[s.menu.look.tab] = 0;
            s.menu.look.top = None;
            return true;
        }
        return false;
    };
    // A tab clicked while searching: the search is left for it.
    let results = tabs(s).len() - 1;
    if s.menu.look.tab != results {
        s.menu.look.search = None;
        return true;
    }
    let mut changed = false;
    for &vk in pressed {
        let typed = match vk {
            0x1B => {
                s.menu.look.search = None;
                s.menu.look.tab = s.menu.look.search_from;
                s.menu.look.top = None;
                return true;
            }
            0x08 => {
                changed |= words.pop().is_some();
                continue;
            }
            _ => match search_letter(vk) {
                Some(c) => c,
                None => continue,
            },
        };
        if words.chars().count() < 32 {
            words.push(typed);
            changed = true;
        }
    }
    if changed {
        s.menu.look.search = Some(words);
        let results = tabs(s).len() - 1;
        s.menu.look.tab = results;
        s.menu.look.row.resize(results + 1, 0);
        s.menu.look.row[results] = 0;
        s.menu.look.top = None;
    }
    changed
}

/// The note of a `STARTS` row this build cannot act on yet (Darner's feature not in it):
/// shown dimmed, with the note in place of its help; none for a row that works.
/// Lighting rows that do nothing with the ray tracing the menu shows are dimmed too, live:
/// they open as soon as the Ray tracing row is set OFF.
fn waiting(s: &State, i: usize) -> Option<&'static str> {
    if super::advanced::waiting(i) {
        return Some("look.start.waiting");
    }
    let key = super::extra::STARTS[i].key;
    super::extra::not_in_build(key)
        .or_else(|| super::lighting::locked_note(key))
        .or_else(|| super::lighting::rays_note(s, key))
}

/// Darner's Tools rows by their `LAYOUT` keys.
fn tools_item(key: &str) -> Option<Item> {
    Some(match key {
        "*home_folder" => Item::Folder(false),
        "*cache_folder" => Item::Folder(true),
        // (On the bar too, which the simple view has not and the search does not look at.)
        "*zip_logs" => Item::ZipLogs,
        _ => return None,
    })
}

/// The label, value and help key prefix of a Darner Tools action.
fn tools_action(item: Item) -> Option<&'static str> {
    Some(match item {
        Item::ResetAll => "look.reset_all",
        Item::ExportSave => "look.export_save",
        Item::ImportSave => "look.import_save",
        Item::ExportControls => "look.share.export_controls",
        Item::ImportControls => "look.share.import_controls",
        Item::KeybindPresets => "look.keybinds",
        Item::AutoDetect => "look.auto",
        Item::ZipLogs => "look.zip_logs",
        Item::AddPlayer => "look.add_player",
        Item::SwitchPlayer => "look.switch_player",
        Item::Close => "look.close",
        Item::SaveQuit => "look.save_quit",
        Item::SaveNow => "look.save_now",
        _ => return None,
    })
}

/// The text keys' prefix of anything the menu does (its `.label`, `.value`, `.about`).
fn action_key(item: Item) -> Option<&'static str> {
    match item {
        Item::Export => Some("look.share.export"),
        Item::Import => Some("look.share.import"),
        Item::Restart(key) => Some(key),
        item => tools_action(item),
    }
}

// ---------------------------------------------------------------- the action bar

/// What an entry of a bar menu does: an action (the handler its old button called), or a
/// profile of the list (the one playing, or another to switch to).
#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Run(Item),
    Profile { name: String, playing: bool },
}

/// The bar's menus by name, for the few places one behaves on its own (the Profile menu).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BarMenuId {
    Profile,
    Settings,
    SaveData,
    Shaders,
}

/// A menu of the bar: its trigger's text key, the panel's least width in units (the
/// design's), and its entries in order (`None`: a divider).
struct BarMenuRow {
    id: BarMenuId,
    label: &'static str,
    min_width: f32,
    entries: &'static [Option<Item>],
}

/// The bar's menus, left to right, each a trigger with its menu. Everything about them (the
/// triggers' labels, the menus' entries, the description, Left and Right) is read from
/// here, so a menu is one row (and its label in `locales/`) and an entry is one item of its
/// row. The Profile menu lists the profiles before its own entries ([`entries`]).
const BAR_MENUS: &[BarMenuRow] = &[
    BarMenuRow { id: BarMenuId::Profile, label: "look.bar.profile", min_width: 210.0, entries: &[Some(Item::AddPlayer)] },
    BarMenuRow {
        id: BarMenuId::Settings,
        label: "look.bar.settings",
        min_width: 250.0,
        entries: &[
            Some(Item::Import),
            Some(Item::Export),
            Some(Item::ImportControls),
            Some(Item::ExportControls),
            Some(Item::AutoDetect),
            None,
            Some(Item::ResetAll),
        ],
    },
    BarMenuRow { id: BarMenuId::SaveData, label: "look.bar.save_data", min_width: 290.0, entries: &[Some(Item::ImportSave), Some(Item::ExportSave)] },
    BarMenuRow {
        id: BarMenuId::Shaders,
        label: "look.section.shaders",
        min_width: 210.0,
        entries: &[Some(Item::Restart("look.preload")), Some(Item::Restart("look.clear_shaders"))],
    },
];

/// The save button's chevron menu and its least width: the bar's right group is the
/// design's fixed one, not a row of [`BAR_MENUS`].
const SAVE_MORE: &[Option<Item>] = &[Some(Item::Restart("look.save_restart")), Some(Item::SaveQuit)];
const SAVE_MORE_WIDTH: f32 = 230.0;

/// The row of [`BAR_MENUS`] a bar place triggers (none for the right group).
fn bar_menu(spot: BarSpot) -> Option<&'static BarMenuRow> {
    match spot {
        BarSpot::Menu(i) => BAR_MENUS.get(i),
        _ => None,
    }
}

/// Whether a bar place is the Profile menu's trigger.
fn is_profile(spot: BarSpot) -> bool {
    bar_menu(spot).is_some_and(|m| m.id == BarMenuId::Profile)
}

/// A bar menu's entries, from the place `from` (`None`: a divider); `profiles` is each
/// profile's name and whether it plays (only the Profile menu lists them, then a divider).
fn entries(from: BarSpot, profiles: &[(String, bool)]) -> Vec<Option<Entry>> {
    let own = match from {
        BarSpot::SaveMore => SAVE_MORE,
        spot => bar_menu(spot).map_or(&[][..], |m| m.entries),
    };
    let own = own.iter().map(|e| e.map(Entry::Run));
    if !is_profile(from) {
        return own.collect();
    }
    let names = profiles.iter().map(|(name, playing)| Some(Entry::Profile { name: name.clone(), playing: *playing }));
    let divider = (!profiles.is_empty()).then_some(None);
    names.chain(divider).chain(own).collect()
}

/// What a place of the bar does at once (none: it opens a menu).
fn spot_item(spot: BarSpot) -> Option<Item> {
    match spot {
        BarSpot::Zip => Some(Item::ZipLogs),
        BarSpot::Close => Some(Item::Close),
        BarSpot::Save => Some(Item::SaveNow),
        _ => None,
    }
}

/// The Profile menu's place on the bar.
fn profile_spot() -> BarSpot {
    BarSpot::Menu(BAR_MENUS.iter().position(|m| m.id == BarMenuId::Profile).unwrap_or(0))
}

/// The simple view's footer, left to right: the profile playing (its menu: switch, add),
/// the tools, Close, Save changes and its chevron (save and restart, save and quit).
fn footer() -> [dmenu::Hit; 6] {
    use dmenu::Hit::{Bar, More};
    [Bar(profile_spot()), Bar(save_data_spot()), More, Bar(BarSpot::Close), Bar(BarSpot::Save), Bar(BarSpot::SaveMore)]
}

/// The Save data menu's place: in the simple footer too, so importing a save is found
/// without the full bar (Albagon, 12-17).
fn save_data_spot() -> BarSpot {
    BarSpot::Menu(BAR_MENUS.iter().position(|m| m.id == BarMenuId::SaveData).unwrap_or(0))
}

/// Opens a footer menu (Profile, or the save chevron) over the simple view's footer.
fn open_footer_menu(s: &mut State, spot: BarSpot) {
    s.menu.look.choosing = None;
    s.menu.look.shortcut = None;
    s.menu.look.footer_menu = true;
    open_menu(s, spot);
}

/// A footer menu that closed (picked, back, clicked shut): the footer has the focus again
/// on its trigger, and the full bar stays shut.
fn settle_footer(s: &mut State) {
    if s.menu.look.footer_menu && s.menu.look.open.is_none() {
        s.menu.look.footer_menu = false;
        if let Some(spot) = s.menu.look.bar.take() {
            s.menu.look.shortcut = Some(dmenu::Hit::Bar(spot));
        }
    }
}

/// The profiles (`crate::profiles`), each one's name and whether it plays: read from the
/// list's file, so only while the Profile menu is open.
fn profiles() -> Vec<(String, bool)> {
    let list = super::tools::profiles_data().map(|data| crate::profiles::load(&data)).unwrap_or_default();
    let playing = crate::profiles::active().map_or_else(|| crate::profiles::MAIN.to_owned(), |p| p.id);
    list.into_iter()
        .map(|p| {
            let on = p.id == playing;
            (p.name, on)
        })
        .collect()
}

/// The entries of the menu open from `from` (the profiles read only for the Profile menu).
fn entries_of(from: BarSpot) -> Vec<Option<Entry>> {
    entries(from, &if is_profile(from) { profiles() } else { Vec::new() })
}

/// What the bar's focus stands for, for the description beside the list and a restart's
/// second press: the entry focused in the open menu, else the place (the Profile trigger is
/// the old SWITCH PROFILE); none for a trigger with nothing of its own.
fn bar_subject(s: &State) -> Option<Item> {
    let spot = s.menu.look.bar?;
    match s.menu.look.open {
        Some((from, at)) => match entries_of(from).get(at)? {
            Some(Entry::Run(item)) => Some(*item),
            Some(Entry::Profile { .. }) => Some(Item::SwitchPlayer),
            None => None,
        },
        None if is_profile(spot) => Some(Item::SwitchPlayer),
        None => spot_item(spot),
    }
}

/// The next entry of `list` after (or, `!down`, before) `at`, round the ends, past dividers.
fn step_entry(list: &[Option<Entry>], at: usize, down: bool) -> usize {
    let n = list.len();
    (1..=n)
        .map(|d| if down { (at + d) % n } else { (at + n - d) % n })
        .find(|&i| list[i].is_some())
        .unwrap_or(at)
}

/// Opens the menu of `spot`, its focus on the profile playing (Profile) or the first entry.
fn open_menu(s: &mut State, spot: BarSpot) {
    let list = entries_of(spot);
    let at = list
        .iter()
        .position(|e| matches!(e, Some(Entry::Profile { playing: true, .. })))
        .or_else(|| list.iter().position(Option::is_some))
        .unwrap_or(0);
    s.menu.look.bar = Some(spot);
    s.menu.look.open = Some((spot, at));
}

/// An entry picked. The menu closes, except where the old button asked for a second press
/// (a restart, switching profile): it stays open for that press, the note saying so.
fn pick(s: &mut State, entry: Option<Entry>, armed: bool) {
    match entry {
        Some(Entry::Profile { playing: true, .. }) => s.menu.look.open = None,
        // Another profile: the old SWITCH PROFILE as it was, a restart to the choice of who
        // plays (Darner has no switch while the game runs).
        Some(Entry::Profile { .. }) => super::tools::switch_player(s),
        Some(Entry::Run(item)) => {
            if !matches!(item, Item::Restart(_)) || armed {
                s.menu.look.open = None;
            }
            run_action(s, item, armed);
        }
        None => {}
    }
}

/// Does what the action's old button did; `armed`: a restart was pressed once already.
fn run_action(s: &mut State, item: Item, armed: bool) {
    match item {
        Item::Export => s.menu.note = Some(super::share::export(s)),
        Item::Import => s.menu.note = Some(super::share::start_import(s)),
        Item::ExportControls => s.menu.note = Some(super::share::export_controls(s)),
        Item::ImportControls => s.menu.note = Some(super::share::start_import_controls(s)),
        Item::Restart(key) if !armed => s.menu.note = Some(t(&format!("{key}.again")).to_owned()),
        Item::Restart(key) => {
            let done = match key {
                "look.preload" => super::extra::restart_to_preload(),
                "look.clear_shaders" => super::extra::restart_to_clear_shaders(),
                "look.save_restart" => {
                    super::tools::save_now(s);
                    super::extra::restart()
                }
                _ => super::extra::restart(),
            };
            if !done {
                s.menu.note = Some(t(&format!("{key}.failed")).to_owned());
            }
        }
        Item::ResetAll => super::tools::reset_all(s),
        Item::ExportSave => super::tools::export_save(s),
        Item::ImportSave => super::tools::open_import(s),
        Item::KeybindPresets => super::tools::open_keybinds(),
        Item::AutoDetect => super::tools::run_auto(s),
        Item::ZipLogs => super::tools::zip_logs(s),
        Item::AddPlayer => super::tools::add_player(s),
        Item::SwitchPlayer => super::tools::switch_player(s),
        Item::Close => menu::close(s),
        Item::SaveQuit => super::tools::save_and_quit(s),
        Item::SaveNow => super::tools::save_now(s),
        _ => {}
    }
}

/// Into the bar from the list: at its first place going down, at the save button going up
/// (where the old buttons' wrap from the top landed).
fn enter_bar(s: &mut State, up: bool) {
    if !s.menu.look.expert && !searching(s) {
        s.menu.look.shortcut = Some(if up { dmenu::Hit::Bar(BarSpot::Save) } else { dmenu::Hit::More });
        s.menu.look.editing = false;
        return;
    }
    enter_full_bar(s, up);
}

fn enter_full_bar(s: &mut State, up: bool) {
    s.menu.look.bar = Some(if up { BarSpot::Save } else { BarSpot::order(BAR_MENUS.len())[0] });
    s.menu.look.open = None;
    s.menu.look.editing = false;
}

/// A press while the bar has the focus. Left and Right move along it, Enter opens a menu or
/// acts, Up goes back to the list's last row and Down to its first (the bar sits between
/// them, as the old buttons did), back closes the settings. With a menu open, Up and Down
/// move in it, Enter picks, and back (Esc, the pad's B) closes only the menu.
fn bar_act(s: &mut State, act: u32, armed: bool, rows: usize, tabs: usize) {
    let Some(spot) = s.menu.look.bar else { return };
    if let Some((from, at)) = s.menu.look.open {
        let list = entries_of(from);
        if act & BACK != 0 {
            s.menu.look.open = None;
        } else if act & (UP | DOWN) != 0 {
            s.menu.look.open = Some((from, step_entry(&list, at, act & DOWN != 0)));
        } else if act & CONFIRM != 0 {
            pick(s, list.get(at).cloned().flatten(), armed);
        }
        return;
    }
    let order = BarSpot::order(BAR_MENUS.len());
    let place = order.iter().position(|&b| b == spot).unwrap_or(0);
    let tab = s.menu.look.tab;
    if act & LEFT != 0 {
        s.menu.look.bar = Some(order[place.saturating_sub(1)]);
    } else if act & RIGHT != 0 {
        s.menu.look.bar = Some(order[(place + 1).min(order.len() - 1)]);
    } else if act & (UP | DOWN) != 0 {
        s.menu.look.bar = None;
        s.menu.look.row[tab] = if act & UP != 0 { rows.saturating_sub(1) } else { 0 };
    } else if act & CONFIRM != 0 {
        match spot_item(spot) {
            Some(item) => run_action(s, item, armed),
            None => open_menu(s, spot),
        }
    } else if act & PREV_PAGE != 0 {
        s.menu.look.tab = (tab + tabs - 1) % tabs;
    } else if act & NEXT_PAGE != 0 {
        s.menu.look.tab = (tab + 1) % tabs;
    } else if act & RESET_ALL != 0 {
        s.menu.look.ask_reset = true;
    } else if act & BACK != 0 {
        menu::close(s);
    }
}

/// The bar as the painter takes it: its labels in the language shown, the focus, the menu.
fn action_bar(s: &State, chinese: bool) -> dmenu::ActionBar {
    let open = s.menu.look.open.map(|(from, focus)| {
        let list = entries_of(from);
        dmenu::BarMenu {
            from,
            header: is_profile(from).then(|| upper(t("look.switch_player.label"), chinese)),
            lines: list
                .iter()
                .map(|e| match entry_line(e) {
                    dmenu::BarLine::Entry { label, hint, look } => dmenu::BarLine::Entry { label: upper(&label, chinese), hint: upper(&hint, chinese), look },
                    divider => divider,
                })
                .collect(),
            focus: Some(focus),
            min_width: bar_menu(from).map_or(SAVE_MORE_WIDTH, |m| m.min_width),
        }
    });
    // The name of the profile playing (the list is read only when no run said one).
    let playing = crate::profiles::active()
        .map(|p| p.name)
        .or_else(|| profiles().into_iter().find(|p| p.1).map(|p| p.0))
        .unwrap_or_default();
    dmenu::ActionBar {
        // The Profile trigger is its word, then the name playing; the others their label.
        menus: BAR_MENUS
            .iter()
            .map(|m| match m.id {
                BarMenuId::Profile => dmenu::Trigger { prefix: Some(upper(t(m.label), chinese)), label: upper(&playing, chinese) },
                _ => dmenu::Trigger { prefix: None, label: upper(t(m.label), chinese) },
            })
            .collect(),
        zip: upper(t("look.zip_logs.label"), chinese),
        close: upper(t("look.close.label"), chinese),
        save: upper(t("look.save_now.label"), chinese),
        focus: s.menu.look.bar,
        open,
        save_data: BAR_MENUS.iter().position(|m| m.id == BarMenuId::SaveData),
    }
}

/// An entry's line, its words as written ("…" after a label that opens a further list).
fn entry_line(entry: &Option<Entry>) -> dmenu::BarLine {
    let (label, hint, look) = match entry {
        None => return dmenu::BarLine::Divider,
        Some(Entry::Profile { name, playing }) => (name.clone(), String::new(), dmenu::EntryLook::Radio(*playing)),
        Some(Entry::Run(item)) => {
            let label = |item| action_key(item).map(|key| t(&format!("{key}.label")).to_owned()).unwrap_or_default();
            match *item {
                Item::AddPlayer => (format!("{}\u{2026}", label(Item::AddPlayer)), String::new(), dmenu::EntryLook::UnderRadios),
                Item::Import => (format!("{}\u{2026}", label(Item::Import)), String::new(), dmenu::EntryLook::Plain),
                Item::ImportSave => (t("look.bar.import_save").to_owned(), t("look.bar.import_save_hint").to_owned(), dmenu::EntryLook::Plain),
                Item::ExportSave => (t("look.bar.export_save").to_owned(), t("look.bar.export_save_hint").to_owned(), dmenu::EntryLook::Plain),
                Item::ResetAll => (label(Item::ResetAll), String::new(), dmenu::EntryLook::Warn),
                item => (label(item), String::new(), dmenu::EntryLook::Plain),
            }
        }
    };
    dmenu::BarLine::Entry { label, hint, look }
}

/// A bar place's name, for the description while it has the focus (the chevron's is the
/// save button's).
fn spot_label(spot: BarSpot) -> String {
    t(bar_menu(spot).map_or("look.save_now.label", |m| m.label)).to_owned()
}

fn rows(tab: &Tab) -> Vec<Item> {
    tab.sections.iter().flat_map(|s| s.items.iter().copied()).collect()
}

fn t(key: &str) -> &str {
    if matches!(key, "DLSS 5" | "Neural rendering") { return key; }
    darner_core::i18n::text(key)
}

/// How many values a row has and the index of the one it has, in the order
/// the help lists them; none for a row whose value is not chosen here.
fn values_of(s: &State, item: &Item) -> Option<(usize, usize)> {
    match *item {
        Item::Neural(k) => {
            let r = neural::row(k);
            Some((r.values.len(), r.at))
        }
        Item::Trainer(i) if super::trainer::is_toggle(i) => Some((2, usize::from(crate::trainer::is_on(i)))),
        Item::Opt(o) if s.opts[o].env.is_none() => Some((s.opts[o].def.choices.len() + 1, menu::index(s.opts[o].wanted))),
        Item::Text => Some((TEXTS.len(), TEXTS.iter().position(|t| t.0 == text_size(s).0).unwrap_or(TEXT_DEFAULT))),
        Item::Heap => {
            let now = super::extra::asked().or(super::extra::heap().flatten());
            Some((super::extra::HEAPS.len(), super::extra::HEAPS.iter().position(|&mb| Some(mb) == now).unwrap_or(0)))
        }
        // (PRESETS is stepped and applied by its own keys.)
        Item::Start(i) if super::picture::is_preset(i) => None,
        Item::Start(i) if !super::extra::fixed(i) && waiting(s, i).is_none() => Some((super::extra::STARTS[i].values.len(), super::picture::current(s, i))),
        Item::See => Some((menu::SEES.len(), menu::SEES.iter().position(|&v| v == menu::see(s)).unwrap_or(0))),
        Item::Console if !menu::console_fixed() => Some((2, usize::from(menu::series_s(s)))),
        Item::KeyboardDriving => Some((2, usize::from(mouse::keyboard_driving_wanted()))),
        Item::Folder(cache) if !super::tools::folder_fixed(cache) => {
            let choices = super::tools::folder_choices(cache);
            Some((choices.len(), super::tools::folder_at(cache, &choices)))
        }
        Item::Mnk if mnk_fixed().is_none() => Some((2, usize::from(mouse::live_enabled()))),
        Item::Profile => Some((mouse::Profile::ALL.len(), profile_index())),
        Item::PadBind(i) => Some((bindings::ACTIONS.len(), pad_action_index(i))),
        _ => None,
    }
}

/// The row given its value `to`, an index as [`values_of`] counts.
fn set_to(s: &mut State, item: Item, to: usize) {
    match item {
        Item::Neural(k) => {
            s.menu.note = neural::set(&s.path, k, Some(to)).err();
        }
        // Online rows have one value: Enter runs them.
        Item::Online(_) => {}
        Item::TrainerVehicle(c) => {
            super::trainer::pick_vehicle(c, to);
            s.menu.note = Some(super::trainer::spawn_picked(c));
        }
        Item::Trainer(i) => {
            if let Some(note) = super::trainer::set(&s.path, i, to == 1) {
                s.menu.note = Some(note);
            }
        }
        Item::Opt(o) => {
            if menu::index(s.opts[o].wanted) != to {
                menu::change(s, o, menu::pick(to));
            }
        }
        Item::Text => menu::set_value(s, "text", (to != TEXT_DEFAULT).then_some(TEXTS[to].0)),
        Item::Heap => {
            let mb = super::extra::HEAPS[to];
            let now = super::extra::asked().or(super::extra::heap().flatten());
            if Some(mb) != now && !super::extra::set_heap(mb) {
                s.menu.note = Some(t("look.heap.refused").to_owned());
            }
        }
        Item::Start(i) => {
            if super::extra::current(s, i) != to {
                super::extra::set(s, i, to);
                let o = &super::extra::STARTS[i];
                super::picture::after_set(o.key, o.values[to].0);
            }
        }
        Item::See => menu::set_see(s, menu::SEES[to]),
        Item::Console => {
            if (to == 1) != menu::series_s(s) {
                menu::switch_console(s);
            }
        }
        Item::KeyboardDriving => menu::set_keyboard_driving(s, to != 0),
        Item::Folder(cache) => {
            let choices = super::tools::folder_choices(cache);
            if let Some((value, _)) = choices.get(to) {
                super::tools::set_folder(s, cache, value);
            }
        }
        Item::Mnk => set_mnk(s, to != 0),
        Item::Profile => set_profile(s, to),
        Item::PadBind(i) => set_pad_binding(s, i, to),
        Item::PadFind
        | Item::PadMap
        | Item::Restart(_)
        | Item::Export
        | Item::Import
        | Item::ResetAll
        | Item::ExportSave
        | Item::ExportControls
        | Item::ImportControls
        | Item::ImportSave
        | Item::KeybindPresets
        | Item::AutoDetect
        | Item::ZipLogs
        | Item::AddPlayer
        | Item::SwitchPlayer
        | Item::Close
        | Item::SaveQuit
        | Item::SaveNow
        | Item::Bind(_)
        | Item::TrainerFold(_)
        | Item::TrainerTempt
        | Item::ResetControls => {}
    }
}

/// MOUSE AND KEYBOARD set (live, kept in `controls.ini`).
fn set_mnk(s: &mut State, on: bool) {
    if on == mouse::live_enabled() {
        return;
    }
    match mouse::set_live_enabled(on) {
        Ok(path) => println!("settings       menu: mouse and keyboard -> {} ({})", if on { "on" } else { "off" }, path.display()),
        Err(e) => s.menu.note = Some(darner_core::i18n::format("look.mnk.not_saved", &[&e])),
    }
}

/// The mouse on the menu, as Darner's menu takes it: a click on a tab turns to it, on Q or E
/// turns back or on, on a row picks it and steps its value (back on its `<`), on the bar opens
/// a menu or acts (twice for a restart), on an answer answers; the wheel moves the cursor.
/// True if anything changed.
pub(super) fn mouse(s: &mut State) -> bool {
    // Clicks come from their window messages, each where it landed: the button's state, read
    // once a frame, misses a quick click at the menu's frame rate (it needed a slow "focused"
    // click).
    let clicks = mouse::take_menu_clicks();
    let notches = mouse::take_menu_wheel();
    if menu::rebinding(s).is_some() { return false; }
    // The text box: only its keys take a click.
    if s.menu.look.typing.is_some() {
        let hit_of = |(at, size): mouse::MenuClick| dmenu::painted_output().and_then(|output| client_to_output(at, size, output)).and_then(dmenu::hit_at);
        return first_hit(clicks, hit_of).is_some_and(|hit| {
            click(s, hit);
            true
        });
    }
    let mut changed = false;
    if studio::active(s) && notches != 0 {
        studio::act(s,if notches>0 { UP } else { DOWN });
        return true;
    }
    if notches != 0 {
        if s.menu.look.choosing.is_some() || (s.menu.look.ask_reset || s.menu.look.ask_tempt) {
            // A value list or the question: the wheel steps through it.
            let act = if notches > 0 { UP } else { DOWN };
            for _ in 0..notches.unsigned_abs().min(8) {
                act_on(s, act);
            }
        } else {
            // The wheel scrolls the page, three rows a notch; the selection stays.
            let (tab, top, total, shown) = settle_top(s);
            let most = total.saturating_sub(shown) as i64;
            let to = (top as i64 - i64::from(notches) * 3).clamp(0, most) as usize;
            s.menu.look.top = Some((tab, to, true));
        }
        changed = true;
    }
    let point = cursor_on_output();
    if hover(s, point) {
        changed = true;
    }
    let hit_of = |(at, size): mouse::MenuClick| dmenu::painted_output().and_then(|output| client_to_output(at, size, output)).and_then(dmenu::hit_at);
    if let Some(hit) = first_hit(clicks, hit_of) {
        click(s, hit);
        changed = true;
    }
    settle_top(s);
    changed
}

/// The one click a menu frame takes: the first of its clicks that lands on something. The
/// click places are those of the last painted menu, and a click that lands changes the menu
/// (another tab, a value list, the question), which is painted again only at the next present.
/// A second click tested against the old places would hit what was there before, such as a
/// row of the old tab, and change a setting on the new one. So the rest are dropped.
fn first_hit(clicks: Vec<mouse::MenuClick>, hit_of: impl Fn(mouse::MenuClick) -> Option<dmenu::Hit>) -> Option<dmenu::Hit> {
    clicks.into_iter().find_map(hit_of)
}

/// The place among the tab's rows of line `row` of the painted list: the lines before it that
/// are rows.
fn row_item(s: &State, row: usize) -> usize {
    let v = view(s);
    v.lines[..row.min(v.lines.len())].iter().filter(|l| !matches!(l, Line::Heading(_))).count()
}

/// The mouse moved to `point` (none: off the box): the row, bar place or open menu's entry
/// under it takes the focus (a row's value left as it is), and the tab under it is lit, as
/// Darner's menu does on hover. True if anything changed.
fn hover(s: &mut State, point: Option<(u32, u32)>) -> bool {
    if studio::active(s) {return false}
    let hit = point.and_then(dmenu::hit_at);
    let tab = match hit {
        Some(dmenu::Hit::Tab(tab)) => Some(tab),
        _ => None,
    };
    let mut changed = s.menu.look.hover_tab != tab;
    s.menu.look.hover_tab = tab;
    if point == s.menu.look.last_cursor {
        return changed;
    }
    s.menu.look.last_cursor = point;
    if s.menu.look.choosing.is_some() || (s.menu.look.ask_reset || s.menu.look.ask_tempt) {
        return changed;
    }
    // A restart's "press again" stands only where it was said: a new focus drops it.
    match hit {
        Some(dmenu::Hit::Row { row, .. }) => {
            changed |= s.menu.look.shortcut.take().is_some();
            let item = row_item(s, row);
            let tab = s.menu.look.tab;
            if s.menu.look.row.len() <= tab {
                s.menu.look.row.resize(tab + 1, 0);
            }
            if s.menu.look.row[tab] != item || s.menu.look.bar.is_some() {
                s.menu.look.row[tab] = item;
                s.menu.look.bar = None;
                s.menu.note = None;
                changed = true;
            }
        }
        Some(target @ (dmenu::Hit::Optimize | dmenu::Hit::More | dmenu::Hit::Bar(BarSpot::Close | BarSpot::Save | BarSpot::SaveMore | BarSpot::Menu(_))))
            if !s.menu.look.expert && s.menu.look.bar.is_none() && !searching(s) => {
                changed |= s.menu.look.shortcut != Some(target);
                s.menu.look.shortcut = Some(target);
            }
        // The bar's places while no menu is open (one open keeps its trigger lit).
        Some(dmenu::Hit::Bar(spot)) if s.menu.look.open.is_none() && s.menu.look.bar != Some(spot) => {
            s.menu.look.bar = Some(spot);
            s.menu.note = None;
            changed = true;
        }
        Some(dmenu::Hit::Entry(line)) => {
            if let Some((from, at)) = s.menu.look.open
                && at != line
            {
                s.menu.look.open = Some((from, line));
                s.menu.note = None;
                changed = true;
            }
        }
        _ => {}
    }
    changed
}

/// Works out the list's first row for the picked row and keeps it (one rule, `dmenu::list_top`,
/// the painter's own: the list stays while the picked row is on it or the bar has the focus,
/// and the wheel's page stays until a key moves the selection). Returns the tab, the first
/// row, the rows in all and the rows shown.
pub(super) fn settle_top(s: &mut State) -> (usize, usize, usize, usize) {
    let v = view(s);
    let tab = v.tab;
    let shown = dmenu::rows_shown(v.bar.is_some());
    let total = v.lines.len();
    let at = (v.picked < total).then_some(v.picked);
    let kept = s.menu.look.top.filter(|&(t, ..)| t == tab).map(|(_, top, free)| (top, free));
    let top = dmenu::list_top(kept, at, total, shown);
    s.menu.look.top = Some((tab, top, kept.is_some_and(|(_, free)| free)));
    (tab, top, total, shown)
}

// Conservative heuristics for a preview, never an automatic change to the user's settings.
fn suggested_tier(height: u32, budget: u64) -> &'static str {
    match budget >> 30 {
        0..=4 => "low",
        5..=7 => "medium",
        12.. if height >= 1440 => "veryhigh",
        8.. if height > 1080 => "high",
        _ => "medium",
    }
}

/// What a click on `hit` does.
/// Flips Expert mode as the header's switch does (a pad's View tap).
pub(super) fn toggle_expert(s: &mut State) {
    click(s, dmenu::Hit::Expert);
}

fn click(s: &mut State, hit: dmenu::Hit) {
    click_inner(s, hit);
    settle_footer(s);
}

fn click_inner(s: &mut State, hit: dmenu::Hit) {
    s.menu.look.shortcut = None;
    if studio::active(s){studio::click(s,hit);return}
    if matches!(hit,dmenu::Hit::More|dmenu::Hit::Optimize) && (super::tools::list_open() || searching(s)) {return}
    if super::tools::list_open() && matches!(hit, dmenu::Hit::Expert | dmenu::Hit::Search | dmenu::Hit::Preset(_) | dmenu::Hit::Optimize) {
        return;
    }
    match hit {
        dmenu::Hit::Expert => {
            let place = &mut s.menu.look;
            place.expert = !place.expert;
            let expert = place.expert;
            place.tab = 0;
            place.row.clear();
            place.top = None;
            place.search = None;
            place.hover_tab = None;
            place.bar = None;
            place.choosing = None;
            place.editing = false;
            s.menu.note = None;
            // Kept for the next start (read back in `menu::input_with_state`).
            super::menu::set_value(s, "expert_mode", expert.then_some("1"));
        }
        dmenu::Hit::Search => {
            if s.menu.look.search.is_none() {
                s.menu.look.bar = None;
                s.menu.look.choosing = None;
                search_input(s, &[0xBF]);
            }
        }
        dmenu::Hit::More => studio::launch(s,false),
        dmenu::Hit::Optimize => studio::launch(s,true),
        dmenu::Hit::Preset(index) => {
            if s.menu.look.tab == 0 && s.menu.look.search.is_none()
                && let Some(i) = super::extra::start("picture_preset")
                && index < super::extra::STARTS[i].values.len()
            {
                s.menu.look.bar = None;
                s.menu.look.choosing = None;
                s.menu.look.row.resize(s.menu.look.row.len().max(1), 0);
                s.menu.look.row[0] = 0;
                if super::picture::pending() == Some(index) {
                    super::picture::apply_preset(s, i, index);
                } else {
                    super::picture::set_pending(Some(index));
                    s.menu.note = Some(t("look.simple.confirm").to_owned());
                }
            }
        }
        dmenu::Hit::Answer(yes) => act_on(s, if yes { CONFIRM } else { BACK }),
        dmenu::Hit::Key(k) => text_key(s, k),
        dmenu::Hit::Tab(tab) => {
            // The tab that is open already: up from its page.
            if s.menu.look.tab == tab && let Some(name) = tabs(s).get(tab).map(|t| t.name) {
                page_up(s, tab, name);
            }
            s.menu.look.tab = tab;
            s.menu.look.choosing = None;
            s.menu.note = None;
        }
        dmenu::Hit::Row { row, back, tag } => {
            let item = row_item(s, row);
            let tab = s.menu.look.tab;
            if s.menu.look.row.len() <= tab {
                s.menu.look.row.resize(tab + 1, 0);
            }
            // A restart's "press again" stands only on the row that said it.
            if s.menu.look.row[tab] != item || s.menu.look.bar.is_some() {
                s.menu.note = None;
            }
            s.menu.look.row[tab] = item;
            s.menu.look.bar = None;
            s.menu.look.choosing = None;
            // A trainer option's hotkey slot: Set hotkey.
            let tabs = tabs(s);
            let list = rows(&tabs[tab.min(tabs.len() - 1)]);
            if tag && let Some(&Item::Trainer(i)) = list.get(item) {
                start_capture(s, i);
                return;
            }
            // A trainer section's card, Don't tempt me, a trainer action and a vehicle or a
            // weather (but their back arrow): as Enter.
            if matches!(list.get(item), Some(Item::TrainerFold(_) | Item::TrainerTempt))
                || (!back && matches!(list.get(item), Some(Item::TrainerVehicle(_))))
                || matches!(list.get(item), Some(&Item::Trainer(i))
                    if !super::trainer::is_toggle(i) && !(back && crate::trainer::is_list(i)))
            {
                act_on(s, CONFIRM);
                return;
            }
            act_on(s, if back { LEFT } else { RIGHT });
        }
        // A trigger opens its menu and closes it again; another place acts at once.
        dmenu::Hit::Bar(spot) => {
            if s.menu.look.open.is_some_and(|(from, _)| from == spot) {
                s.menu.look.open = None;
                return;
            }
            if s.menu.look.bar != Some(spot) {
                s.menu.note = None;
            }
            if !s.menu.look.expert && s.menu.look.bar.is_none() && !searching(s)
                && matches!(spot, BarSpot::Close | BarSpot::Save)
            {
                s.menu.look.choosing = None;
                run_action(s, spot_item(spot).unwrap(), false);
                return;
            }
            if !s.menu.look.expert && s.menu.look.bar.is_none() && !searching(s)
                && (spot == BarSpot::SaveMore || is_profile(spot) || spot == save_data_spot())
            {
                open_footer_menu(s, spot);
                return;
            }
            s.menu.look.open = None;
            s.menu.look.bar = Some(spot);
            s.menu.look.choosing = None;
            act_on(s, CONFIRM);
        }
        dmenu::Hit::Entry(line) => {
            if let Some((from, at)) = s.menu.look.open {
                if at != line {
                    s.menu.note = None;
                }
                s.menu.look.open = Some((from, line));
                act_on(s, CONFIRM);
            }
        }
        dmenu::Hit::OffMenu => s.menu.look.open = None,
    }
}

/// Whether the left mouse button is down with one of our windows in front.
pub(super) fn rebind_mouse_down() -> bool {
    left_button_down()
}

fn left_button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    // SAFETY: a plain key-state query.
    our_window().is_some() && unsafe { GetAsyncKeyState(0x01) } < 0
}

/// One of our windows in front, if one is.
fn our_window() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: plain window queries.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, &mut process);
        (process == std::process::id()).then_some(hwnd)
    }
}

/// The mouse's place in pixels of the output the menu was painted for, scaled from the
/// window's client area (as Darner's `client_to_backbuffer`); none outside it.
fn cursor_on_output() -> Option<(u32, u32)> {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};
    let hwnd = our_window()?;
    let output = dmenu::painted_output()?;
    let mut pt = POINT { x: 0, y: 0 };
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: plain cursor and window queries into locals.
    let ok = unsafe { GetCursorPos(&mut pt) != 0 && ScreenToClient(hwnd, &mut pt) != 0 && GetClientRect(hwnd, &mut rect) != 0 };
    ok.then_some(())?;
    client_to_output((pt.x, pt.y), (rect.right - rect.left, rect.bottom - rect.top), output)
}

/// `(cx, cy)` in a client area of `client` scaled to an output of `(width, height)`.
fn client_to_output((cx, cy): (i32, i32), (cw, ch): (i32, i32), (width, height): (u32, u32)) -> Option<(u32, u32)> {
    if cw <= 0 || ch <= 0 || width == 0 || height == 0 || cx < 0 || cy < 0 || cx >= cw || cy >= ch {
        return None;
    }
    let x = (cx as u64 * u64::from(width) / cw as u64) as u32;
    let y = (cy as u64 * u64::from(height) / ch as u64) as u32;
    Some((x.min(width - 1), y.min(height - 1)))
}

/// From a page of the Online or Trainer tab to the one it was opened from; whether `tab` (called `name`) shows such a page.
fn page_up(s: &mut State, tab: usize, name: &str) -> bool {
    let row = if name == ONLINE && let Some(up) = online::parent(online::page()) {
        online::set_page(up);
        0
    } else if name == TRAINER && let Some(k) = super::trainer::page() {
        // (On its card.)
        super::trainer::set_page(None);
        k
    } else {
        return false;
    };
    if s.menu.look.row.len() <= tab {
        s.menu.look.row.resize(tab + 1, 0);
    }
    s.menu.look.row[tab] = row;
    s.menu.look.top = None;
    true
}

/// The new look's share of a press: `act`, the actions pressed or repeating.
pub(super) fn act_on(s: &mut State, act: u32) {
    if studio::active(s){studio::act(s,act);return}
    if act==RESET_ALL && s.menu.look.pad && s.menu.look.tab==0 && s.menu.look.bar.is_none() &&
        !s.menu.look.ask_reset && !s.menu.look.ask_tempt && !super::tools::list_open() && s.menu.look.choosing.is_none(){
        studio::launch(s,false);
        return
    }
    // A key (or a click) moves the selection: the list follows it again.
    if let Some((.., free)) = s.menu.look.top.as_mut() {
        *free = false;
    }
    let tabs = tabs(s);
    let n = tabs.len();
    s.menu.look.row.resize(n, 0);
    s.menu.look.tab = s.menu.look.tab.min(n - 1);
    let tab = s.menu.look.tab;
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row[tab].min(list.len().saturating_sub(1));
    // A restart (on the bar) or the controls' reset pressed once: its "press again" note stands.
    let subject = if s.menu.look.bar.is_some() { bar_subject(s) } else { list.get(at).copied() };
    let armed = match subject {
        Some(Item::Restart(key)) => s.menu.note.as_deref() == Some(t(&format!("{key}.again"))),
        Some(Item::ResetControls) => s.menu.note.as_deref() == Some(t("look.reset_controls.again")),
        _ => false,
    };
    s.menu.note = super::tools::take_zip_note().map(str::to_owned);
    // IMPORT SAVE's or AUTO-DETECT's list, in place of the rows.
    if super::tools::list_open() {
        super::tools::list_act(s, act);
        return;
    }
    // Don't tempt me? Yes or no, nothing else.
    if s.menu.look.ask_tempt {
        if act & CONFIRM != 0 {
            s.menu.look.ask_tempt = false;
            s.menu.note = super::trainer::lock(&s.path);
            s.menu.look.tab = tab.saturating_sub(1);
        } else if act & BACK != 0 {
            s.menu.look.ask_tempt = false;
        }
        return;
    }
    // Reset the tab? Yes or no, nothing else.
    if s.menu.look.ask_reset {
        if act & CONFIRM != 0 {
            for item in &list {
                if let Item::Opt(o) = *item
                    && s.opts[o].env.is_none()
                {
                    menu::change(s, o, None);
                }
            }
            s.menu.look.ask_reset = false;
        } else if act & BACK != 0 {
            s.menu.look.ask_reset = false;
        }
        return;
    }
    // The header and compact footer use the same action targets as mouse clicks.
    let quick = tabs[tab].name == QUICK && !searching(s);
    if let Some(target) = s.menu.look.shortcut.take() {
        use dmenu::Hit::{Bar, Expert, Optimize};
        let footer = footer();
        if act & CONFIRM != 0 {
            click(s, target);
            // The switch and the save button keep the focus, so a second press is at hand.
            if matches!(target, Expert | Bar(BarSpot::Save)) && s.menu.look.bar.is_none() {
                s.menu.look.shortcut = Some(target);
            }
        } else if act & (PREV_PAGE | NEXT_PAGE) != 0 {
            s.menu.look.tab = if act & PREV_PAGE != 0 { (tab+n-1)%n } else { (tab+1)%n };
        } else if act & BACK != 0 {
            // Restore the row that had focus before leaving the list.
        } else if act & UP != 0 {
            // Up from the list's head goes to the Expert switch in the header, and up from
            // the switch to the bar or footer (the old wrap from the top).
            match target {
                Optimize => s.menu.look.shortcut = Some(Expert),
                Expert => enter_bar(s, true),
                _ => s.menu.look.row[tab] = list.len().saturating_sub(1),
            }
        } else if act & DOWN != 0 {
            s.menu.look.row[tab] = 0;
            if target != Optimize && quick {
                s.menu.look.shortcut = Some(Optimize);
            }
        } else {
            let next = footer.iter().position(|&x| x == target).map(|i| {
                if act & LEFT != 0 { footer[i.saturating_sub(1)] }
                else if act & RIGHT != 0 { footer[(i+1).min(footer.len() - 1)] }
                else { target }
            });
            s.menu.look.shortcut = Some(next.unwrap_or(target));
        }
        return;
    }
    if s.menu.look.bar.is_some() {
        // With the focus on the bar too, back leaves such a page before it closes the settings.
        if act & BACK != 0 && s.menu.look.open.is_none() && page_up(s, tab, tabs[tab].name) {
            s.menu.look.bar = None;
            return;
        }
        bar_act(s, act, armed, list.len(), n);
        settle_footer(s);
        return;
    }
    // Choosing from the row's list: up and down move, Enter takes, back leaves.
    if let Some(k) = s.menu.look.choosing {
        let Some((n, _)) = list.get(at).and_then(|i| values_of(s, i)) else {
            s.menu.look.choosing = None;
            return;
        };
        if act & UP != 0 {
            s.menu.look.choosing = Some((k + n - 1) % n);
        } else if act & DOWN != 0 {
            s.menu.look.choosing = Some((k + 1) % n);
        } else if act & CONFIRM != 0 {
            s.menu.look.choosing = None;
            note_recent(list[at]);
            set_to(s, list[at], k);
        } else if act & BACK != 0 {
            s.menu.look.choosing = None;
        }
        return;
    }
    // Trainer cards are three a line: the arrows move between them, and Enter (A, Cross)
    // takes one, whose value left and right then change until Enter or back lets it go.
    let cards = if tabs[tab].name == TRAINER {
        trainer_cards()
    } else {
        0
    };
    // Back on an Online page or a trainer section's: to the page it was opened from.
    if act & BACK != 0 && page_up(s, tab, tabs[tab].name) {
        return;
    }
    if at >= cards || act & (PREV_PAGE | NEXT_PAGE) != 0 {
        s.menu.look.editing = false;
    }
    if at < cards {
        if let Some(to) = card_move(s.menu.look.editing, act, at, cards, list.len()) {
            if to < list.len() {
                s.menu.look.row[tab] = to;
            } else if act & UP != 0 && !searching(s) {
                // Up from the top line of cards: the Expert switch, as from a list's head.
                s.menu.look.shortcut = Some(dmenu::Hit::Expert);
                s.menu.look.top = None;
            } else {
                enter_bar(s, act & UP != 0);
            }
            return;
        }
        if s.menu.look.editing {
            if act & (CONFIRM | BACK) != 0 {
                s.menu.look.editing = false;
                return;
            }
        } else if act & CONFIRM != 0 && list.get(at).is_some_and(|i| values_of(s, i).is_some() || matches!(i, Item::Start(_))) {
            s.menu.look.editing = true;
            return;
        }
    }
    // The bar sits after the last row and before the first: down from the one and up from
    // the other go to it, where the old buttons' wrap went.
    if act & UP != 0 {
        if at == 0 && quick {
            s.menu.look.shortcut = Some(dmenu::Hit::Optimize);
            s.menu.look.top = None;
        } else if at == 0 && !searching(s) {
            // The Expert switch in the header, a pad's only way to it; the bar is one more up.
            s.menu.look.shortcut = Some(dmenu::Hit::Expert);
            s.menu.look.top = None;
        } else if at == 0 {
            enter_bar(s, true);
        } else {
            s.menu.look.row[tab] = at - 1;
        }
    } else if act & DOWN != 0 {
        if at + 1 >= list.len() {
            enter_bar(s, false);
        } else {
            s.menu.look.row[tab] = at + 1;
        }
    } else if act & PREV_PAGE != 0 {
        s.menu.look.tab = (tab + n - 1) % n;
    } else if act & NEXT_PAGE != 0 {
        s.menu.look.tab = (tab + 1) % n;
    } else if act & RESET_ALL != 0 && tabs[tab].name == TRAINER {
        match list.get(at) {
            Some(&Item::Trainer(i)) => start_capture(s, i),
            _ => s.menu.note = Some(t("trainer.hotkey.pick").to_owned()),
        }
    } else if act & RESET_ALL != 0 {
        s.menu.look.ask_reset = true;
    } else if act & CONFIRM != 0
        && let Some((n, now)) = list.get(at).and_then(|i| values_of(s, i))
        && n > 2
    {
        s.menu.look.choosing = Some(now);
    } else if act & (LEFT | RIGHT | CONFIRM | RESET) != 0 {
        let back = act & LEFT != 0;
        if let Some(&item) = list.get(at) {
            note_recent(item);
        }
        match list.get(at) {
            Some(&Item::Folder(cache)) => {
                if super::tools::folder_fixed(cache) {
                    s.menu.note = Some(darner_core::i18n::format(
                        "look.folder.fixed",
                        &[&if cache { "DARNER_CACHE_DIR" } else { "DARNER_HOME" }],
                    ));
                } else {
                    let choices = super::tools::folder_choices(cache);
                    let (n, now) = (choices.len(), super::tools::folder_at(cache, &choices));
                    let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                    super::tools::set_folder(s, cache, &choices[to].0);
                }
            }
            // The menu's actions are on the bar, not in a tab's rows; one put there would act
            // as on the bar.
            Some(&item @ (Item::Export | Item::Import | Item::Restart(_) | Item::ResetAll | Item::ExportSave | Item::ImportSave | Item::ExportControls | Item::ImportControls | Item::KeybindPresets | Item::AutoDetect | Item::ZipLogs | Item::AddPlayer | Item::SwitchPlayer | Item::Close | Item::SaveQuit | Item::SaveNow)) => {
                if act & CONFIRM != 0 {
                    run_action(s, item, armed);
                }
            }
            Some(Item::Text) => {
                let now = TEXTS.iter().position(|t| t.0 == text_size(s).0).unwrap_or(TEXT_DEFAULT);
                let n = TEXTS.len();
                let to = if act & RESET != 0 { TEXT_DEFAULT } else if back { (now + n - 1) % n } else { (now + 1) % n };
                menu::set_value(s, "text", (to != TEXT_DEFAULT).then_some(TEXTS[to].0));
            }
            Some(&Item::Trainer(i)) => {
                if super::trainer::is_toggle(i) {
                    let on = if act & RESET != 0 { false } else { !crate::trainer::is_on(i) };
                    s.menu.note = super::trainer::set(&s.path, i, on);
                } else if act & CONFIRM != 0 && crate::trainer::is_held_group(i) {
                    // Enter steps a row of switches on, as right does (and saves it).
                    s.menu.note = Some(super::trainer::step(&s.path, i, false));
                } else if act & CONFIRM != 0 {
                    s.menu.note = Some(if super::trainer::is_all_off(i) { super::trainer::all_off(&s.path) } else { super::trainer::run(i) });
                } else if act & RESET == 0 && crate::trainer::is_list(i) {
                    // Left and right step through the picks the row lists.
                    s.menu.note = Some(super::trainer::step(&s.path, i, back));
                }
            }
            Some(&Item::TrainerFold(k)) => {
                if act & CONFIRM != 0 {
                    if k == super::trainer::BOUND && super::trainer::fold_items(k).is_empty() {
                        // Nothing to show there yet: how an option gets one.
                        s.menu.note = Some(t("trainer.hotkey.how").to_owned());
                        return;
                    }
                    super::trainer::set_page(Some(k));
                    s.menu.look.row[tab] = 0;
                }
            }
            // Left and right pick a vehicle, Enter spawns it.
            Some(&Item::TrainerVehicle(c)) => {
                if act & CONFIRM != 0 {
                    s.menu.note = Some(super::trainer::spawn_picked(c));
                } else {
                    let (all, at) = super::trainer::class_values(c);
                    let n = all.len().max(1);
                    let to = if act & RESET != 0 { 0 } else if back { (at + n - 1) % n } else { (at + 1) % n };
                    super::trainer::pick_vehicle(c, to);
                }
            }
            Some(Item::TrainerTempt) => {
                if act & RESET == 0 {
                    s.menu.look.ask_tempt = true;
                }
            }
            Some(&Item::Online(r)) => {
                if act & RESET == 0 {
                    let step = if act & CONFIRM != 0 { 0 } else if back { -1 } else { 1 };
                    let page = online::page();
                    match online::run(&s.path, r, step) {
                        online::Done::Note(n) => s.menu.note = (!n.is_empty()).then_some(n),
                        online::Done::Type(f) => open_text_box(s, f),
                        online::Done::Quiet => {}
                    }
                    if online::page() != page {
                        s.menu.look.row[tab] = 0;
                        s.menu.look.top = None;
                    }
                }
            }
            Some(&Item::Neural(k)) => {
                let r = neural::row(k);
                let n = r.values.len();
                let to = (act & RESET == 0).then_some((r.at + if back { n - 1 } else { 1 }) % n);
                s.menu.note = neural::set(&s.path, k, to).err();
            }
            Some(Item::Heap) => {
                if act & RESET == 0 {
                    let now = super::extra::asked().or(super::extra::heap().flatten());
                    let to = match now {
                        Some(1024) if !back => 2048,
                        Some(2048) if back => 1024,
                        Some(mb @ (1024 | 2048)) => mb,
                        _ => if back { 2048 } else { 1024 },
                    };
                    if Some(to) != now && !super::extra::set_heap(to) {
                        s.menu.note = Some(t("look.heap.refused").to_owned());
                    }
                }
            }
            Some(&Item::Start(i)) if super::extra::STARTS[i].key == "graphics_preset" => {
                if act & CONFIRM != 0 {
                    super::extra::toggle_performance_preset(s);
                } else if act & RIGHT != 0 {
                    super::extra::apply_performance_preset(s);
                } else if act & (RESET | LEFT) != 0 {
                    super::extra::restore_performance_preset(s);
                }
            }
            Some(&Item::Start(i)) if super::picture::is_preset(i) => {
                if act & RESET != 0 {
                    super::picture::reset_preset(s);
                } else if act & CONFIRM != 0 {
                    let at = super::picture::current(s, i);
                    super::picture::apply_preset(s, i, at);
                } else {
                    super::picture::step_preset(s, i, back);
                }
            }
            Some(&Item::Start(i)) if super::extra::fixed(i) => {
                s.menu.note = Some(t(if super::extra::follows_controller(i) { "look.start.follows_controller" } else { "look.start.fixed" }).to_owned());
            }
            // Darner's rows this build has no feature for yet: shown, not changed.
            Some(&Item::Start(i)) if waiting(s, i).is_some() => {
                s.menu.note = waiting(s, i).map(|n| t(n).to_owned());
            }
            Some(&Item::Start(i)) => {
                let n = super::extra::STARTS[i].values.len();
                let now = super::extra::current(s, i);
                let default = if super::extra::STARTS[i].key == "vehicle_auto_center"
                    && mouse::profile() == mouse::Profile::Darner { 2 } else { 0 };
                let to = if act & RESET != 0 { default } else if back { (now + n - 1) % n } else { (now + 1) % n };
                super::extra::set(s, i, to);
                let o = &super::extra::STARTS[i];
                super::picture::after_set(o.key, o.values[to].0);
            }
            Some(Item::See) => {
                let now = menu::SEES.iter().position(|&v| v == menu::see(s)).unwrap_or(2);
                let count = menu::SEES.len();
                let to = if act & RESET != 0 {
                    menu::SEE_DEFAULT
                } else {
                    menu::SEES[if back { (now + count - 1) % count } else { (now + 1) % count }]
                };
                menu::set_see(s, to);
            }
            Some(Item::Console) if menu::console_fixed() => {
                s.menu.note = Some(t("look.console.cli").to_owned());
            }
            Some(Item::Console) => {
                if act & RESET == 0 || menu::series_s(s) {
                    menu::switch_console(s);
                }
            }
            Some(Item::KeyboardDriving) => {
                let now = usize::from(mouse::keyboard_driving_wanted());
                let to = if act & RESET != 0 { 0 } else { 1 - now };
                if to != now {
                    menu::set_keyboard_driving(s, to != 0);
                }
            }
            Some(Item::Mnk) => match mnk_fixed() {
                Some(var) => s.menu.note = Some(darner_core::i18n::format("look.start.fixed_by", &[&var])),
                // Off by default: the mouse is not captured unless it is on.
                None => set_mnk(s, act & RESET == 0 && !mouse::live_enabled()),
            },
            Some(Item::Profile) => {
                let n = mouse::Profile::ALL.len();
                let now = profile_index();
                let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                set_profile(s, to);
            }
            Some(Item::ResetControls) => {
                if act & CONFIRM != 0 {
                    if !armed {
                        s.menu.note = Some(t("look.reset_controls.again").to_owned());
                    } else {
                        s.menu.note = Some(match mouse::reset_defaults() {
                            Ok(_) => t("look.reset_controls.done").to_owned(),
                            Err(e) => darner_core::i18n::format("look.mnk.not_saved", &[&e]),
                        });
                    }
                }
            }
            Some(Item::PadMap) => {
                if act & CONFIRM != 0 {
                    start_mapping(s);
                } else if act & RESET != 0 {
                    s.menu.note = Some(match mouse::set_pad_buttons(None) {
                        Ok(_) => t("look.padmap.reset").to_owned(),
                        Err(e) => darner_core::i18n::format("look.padmap.not_saved", &[&e]),
                    });
                }
            }
            Some(Item::PadFind) => {
                if act & CONFIRM != 0 {
                    s.menu.look.finding = Some((true, std::time::Instant::now()));
                    bindings::finding(true);
                    s.menu.note = Some(t("look.padbind.find.listening").to_owned());
                }
            }
            Some(&Item::PadBind(i)) => {
                let n = bindings::ACTIONS.len();
                let now = pad_action_index(i);
                let to = if act & RESET != 0 { 0 } else if back { (now + n - 1) % n } else { (now + 1) % n };
                set_pad_binding(s, i, to);
            }
            Some(&Item::Bind(i)) => {
                // Enter replaces the row's first key; Right adds one more.
                let add = act & RIGHT != 0;
                if act & CONFIRM != 0 || add {
                    if mouse::live_enabled() {
                        menu::start_rebind(s, i, add);
                        let hint = if add { "look.bind.listening_add" } else { "look.bind.listening" };
                        s.menu.note = Some(t(hint).to_owned());
                    } else {
                        s.menu.note = Some(t("look.bind.needs_mnk").to_owned());
                    }
                }
            }
            Some(&Item::Opt(o)) => match s.opts[o].def.env.filter(|_| s.opts[o].env.is_some()) {
                Some(var) => s.menu.note = Some(darner_core::i18n::format("menu.note.fixed_by_env", &[&var])),
                None if act & RESET != 0 => menu::change(s, o, None),
                None => {
                    let count = s.opts[o].def.choices.len() + 1;
                    let now = menu::index(s.opts[o].wanted);
                    let next = if back { (now + count - 1) % count } else { (now + 1) % count };
                    menu::change(s, o, menu::pick(next));
                }
            },
            None => {}
        }
    } else if act & BACK != 0 {
        menu::close(s);
    }
}

/// Where the arrows take the cursor from QUICK's card `at` (of `cards`, three a line, the
/// tab's `len` rows after them): none when it is not a move (a card taken: only up and down
/// still move, and left and right change it); `len` is the action bar, past the last row
/// and before the first.
fn card_move(editing: bool, act: u32, at: usize, cards: usize, len: usize) -> Option<usize> {
    const LINE: usize = 3;
    let line_start = at / LINE * LINE;
    if !editing && act & LEFT != 0 {
        return Some(if at > line_start { at - 1 } else { at });
    }
    if !editing && act & RIGHT != 0 {
        return Some(if at + 1 < (line_start + LINE).min(cards) { at + 1 } else { at });
    }
    if editing && act & (UP | DOWN) != 0 {
        return Some(at);
    }
    if act & UP != 0 {
        return Some(if at >= LINE { at - LINE } else { len });
    }
    if act & DOWN != 0 {
        let next_line = line_start + LINE;
        return Some(if at + LINE < cards {
            at + LINE
        } else if next_line < cards {
            cards - 1
        } else {
            cards
        });
    }
    None
}

/// A row's control at the right of the list.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Control {
    /// Off or on, as a switch.
    Switch(bool),
    /// One of a list: the value, its place ("2 / 5") and both arrows.
    Choice,
}

/// A line of the list as it is laid out.
#[derive(Clone)]
enum Line {
    Heading(String),
    Row { label: String, value: String, values: Vec<String>, control: Control, dim: bool, pending: bool },
}

/// What the picture shows, read from the state under its lock, so that the
/// painting (at the present) needs nothing of it.
#[derive(Clone)]
struct View {
    shortcut: Option<dmenu::Hit>,
    phase:u8,
    preview:bool,
    graph: Vec<[f32;3]>,
    scale: u32,
    compact: bool,
    expert: bool,
    presets: Option<(usize, Vec<String>)>,
    chinese: bool,
    title: String,
    tabs: Vec<String>,
    tab: usize,
    lines: Vec<Line>,
    picked: usize,
    help_title: String,
    help_text: String,
    options: Vec<(String, bool)>,
    /// The option the cursor is on while a value is chosen from the list.
    pub(super) choosing: Option<usize>,
    notes: Vec<String>,
    foot_note: Option<String>,
    pad: bool,
    /// The pad is a PlayStation one: its buttons' names (Cross, Circle, L1...) are shown.
    playstation: bool,
    /// A QUICK card is taken (`Place::editing`).
    editing: bool,
    ask_reset: bool,
    /// The tab under the mouse (lit).
    hover_tab: Option<usize>,
    /// The list's first row (`dmenu::MenuView::top`).
    top: Option<(usize, bool)>,
    see: u8,
    /// The box as a column down the left edge (`dmenu::MenuView::dock`), or the right.
    dock: bool,
    dock_right: bool,
    /// The text's own scale (letters and button prompts, not the layout).
    text: f32,
    words: Words,
    /// Per line: the tags beside its value.
    tags: Vec<Vec<(String, dmenu::Mark)>>,
    /// Per line: how its row is drawn.
    kinds: Vec<dmenu::RowKind>,
    /// QUICK's cards (`dmenu::MenuView::quick`), the search's words, and the cards beside the values.
    quick: usize,
    search: Option<String>,
    live: Option<dmenu::Live>,
    waiting: Option<dmenu::Waiting>,
    /// The action bar under the list (none while IMPORT SAVE's or AUTO-DETECT's list shows).
    bar: Option<dmenu::ActionBar>,
    /// The text box, open.
    text_box: Option<dmenu::TextBox>,
}

/// The look's own words in the language shown.
#[derive(Clone)]
struct Words {
    buttons: [(String, char); 5],
    reset_title: String,
    reset_text: String,
    yes: String,
    no: String,
}

/// The menu's layout: `middle`, `left` or `right` (the menu's file, else
/// `DARNER_MENU_LAYOUT`).
/// Whether the Frame ms / GPU % / VRAM % graphs are drawn (Menu > Graphs; anth_iv, 12-17).
fn menu_graphs(s: &State) -> bool {
    menu::value(s, "menu_graphs").or_else(|| std::env::var("DARNER_MENU_GRAPHS").ok()).is_none_or(|v| v.trim() != "0")
}

fn menu_layout(s: &State) -> String {
    menu::value(s, "menu_layout").or_else(|| std::env::var("DARNER_MENU_LAYOUT").ok()).unwrap_or_default()
}

fn upper(text: &str, chinese: bool) -> String {
    if chinese { text.to_owned() } else { text.to_uppercase() }
}

/// The sizes of the new look's text, smallest first: kept value, message key, scale (as
/// Darner's). Extra small (12-16, for long row descriptions) comes before the default, Small.
const TEXTS: [(&str, &str, f32); 5] = [
    ("xsmall", "look.text.xsmall", 0.88),
    ("small", "look.text.small", 1.0),
    ("medium", "look.text.medium", 1.12),
    ("large", "look.text.large", 1.25),
    ("xlarge", "look.text.xlarge", 1.4),
];
/// The default text size (Small): kept as no value.
const TEXT_DEFAULT: usize = 1;

fn text_size(s: &State) -> (&'static str, &'static str, f32) {
    let kept = menu::value(s, "text");
    TEXTS.iter().copied().find(|t| Some(t.0) == kept.as_deref()).unwrap_or(TEXTS[TEXT_DEFAULT])
}

/// The text size kept in the menu's file, by its name (`small` when none).
pub(super) fn text_name(s: &State) -> &'static str {
    text_size(s).0
}

/// The names of the text sizes, the default first.
pub(super) fn text_names() -> Vec<&'static str> {
    let mut names = vec![TEXTS[TEXT_DEFAULT].0];
    names.extend(TEXTS.iter().enumerate().filter(|&(i, _)| i != TEXT_DEFAULT).map(|(_, t)| t.0));
    names
}

fn heap_name(mb: Option<u32>) -> String {
    match mb {
        Some(mb) => format!("{mb} MiB"),
        None => format!("512 MiB ({})", t("look.heap.driver_default")),
    }
}

fn console_name(series_s: bool) -> &'static str {
    if series_s { "Xbox Series S" } else { "Xbox Series X" }
}

fn view(s: &State) -> View {
    let chinese = darner_core::i18n::language().starts_with("zh");
    let tabs = tabs(s);
    let tab = s.menu.look.tab.min(tabs.len() - 1);
    let list = rows(&tabs[tab]);
    let at = s.menu.look.row.get(tab).copied().unwrap_or(0).min(list.len().saturating_sub(1));
    let console_words = [console_name(false).to_owned(), console_name(true).to_owned()];
    let mut lines = Vec::new();
    let mut picked = 0;
    let mut n = 0;
    let mut pending_any = false;
    let mut line_items: Vec<(usize, Item)> = Vec::new();
    for section in &tabs[tab].sections {
        if section.title == RESULTS {
            let words = s.menu.look.search.clone().unwrap_or_default();
            let found = darner_core::i18n::format("look.search.found", &[&section.items.len(), &words.trim()]);
            lines.push(Line::Heading(upper(&found, chinese)));
        } else {
            lines.push(Line::Heading(upper(t(section.title), chinese || !s.menu.look.expert)));
        }
        for item in &section.items {
            if n == at {
                picked = lines.len();
            }
            n += 1;
            line_items.push((lines.len(), *item));
            let line = match *item {
                Item::Folder(cache) => {
                    let choices = super::tools::folder_choices(cache);
                    let fixed = super::tools::folder_fixed(cache);
                    let pending = !fixed && super::tools::folder_pending(cache);
                    pending_any |= pending;
                    let value = if fixed { super::tools::folder_in_use(cache) } else { choices[super::tools::folder_at(cache, &choices)].1.clone() };
                    Line::Row {
                        label: t(if cache { "look.cache_folder.label" } else { "look.home_folder.label" }).to_owned(),
                        values: if fixed { vec![value.clone()] } else { choices.into_iter().map(|c| c.1).collect() },
                        value,
                        control: Control::Choice,
                        dim: fixed,
                        pending,
                    }
                }
                item @ (Item::Export | Item::Import | Item::Restart(_) | Item::ResetAll | Item::ExportSave | Item::ImportSave | Item::ExportControls | Item::ImportControls | Item::KeybindPresets | Item::AutoDetect | Item::ZipLogs | Item::AddPlayer | Item::SwitchPlayer | Item::Close | Item::SaveQuit | Item::SaveNow) => {
                    let key = action_key(item).unwrap_or_default();
                    Line::Row {
                        label: t(&format!("{key}.label")).to_owned(),
                        value: t(&format!("{key}.value")).to_owned(),
                        values: vec![t(&format!("{key}.value")).to_owned()],
                        control: Control::Choice,
                        dim: false,
                        pending: false,
                    }
                }
                Item::KeyboardDriving => {
                    let on = mouse::keyboard_driving_wanted();
                    let pending = on != crate::vehicle::keyboard_driving();
                    pending_any |= pending;
                    Line::Row {
                        label: t("controls.keyboard_driving.label").to_owned(),
                        value: t(if on { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
                        values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                        control: Control::Switch(on),
                        dim: false,
                        pending,
                    }
                }
                Item::Mnk => {
                    let on = mouse::live_enabled();
                    Line::Row {
                        label: t("look.mnk.label").to_owned(),
                        value: t(if on { "menu.choice.on" } else { "menu.choice.off" }).to_owned(),
                        values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                        control: Control::Switch(on),
                        dim: mnk_fixed().is_some(),
                        pending: false,
                    }
                }
                Item::Profile => {
                    let values: Vec<String> = mouse::Profile::ALL.iter().map(|&p| profile_name(p).to_owned()).collect();
                    Line::Row {
                        label: t("look.profile.label").to_owned(),
                        value: values[profile_index()].clone(),
                        values,
                        control: Control::Choice,
                        dim: !mouse::live_enabled(),
                        pending: false,
                    }
                }
                Item::ResetControls => Line::Row {
                    label: t("look.reset_controls.label").to_owned(),
                    value: t("look.reset_controls.value").to_owned(),
                    values: vec![t("look.reset_controls.value").to_owned()],
                    control: Control::Choice,
                    dim: false,
                    pending: false,
                },
                Item::Bind(i) => {
                    let value = if menu::rebinding(s) == Some(i) { t("look.bind.press").to_owned() } else { binding_shown(i) };
                    Line::Row {
                        label: t(&format!("look.bind.{}", mouse::CONTROLS[i].key)).to_owned(),
                        values: vec![value.clone()],
                        value,
                        control: Control::Choice,
                        // Darner's: the keys play only with mouse and keyboard on.
                        dim: !mouse::live_enabled(),
                        pending: false,
                    }
                }
                Item::PadMap => {
                    let value = match s.menu.look.mapping {
                        Some(m) => darner_core::i18n::format("look.padmap.press", &[&MAP_STEPS[m.step.min(19)], &(m.step + 1)]),
                        None if crate::modules::gameinput::generic_mapped().is_some() => t("look.padmap.mapped").to_owned(),
                        None => t("look.padmap.default").to_owned(),
                    };
                    Line::Row {
                        label: t("look.padmap.label").to_owned(),
                        values: vec![value.clone()],
                        value,
                        control: Control::Choice,
                        dim: false,
                        pending: false,
                    }
                }
                Item::PadFind => {
                    let value = t(if s.menu.look.finding.is_some() { "look.padbind.find.press" } else { "look.padbind.find.value" }).to_owned();
                    Line::Row {
                        label: t("look.padbind.find.label").to_owned(),
                        values: vec![value.clone()],
                        value,
                        control: Control::Choice,
                        dim: false,
                        pending: false,
                    }
                }
                Item::PadBind(i) => Line::Row {
                    label: pad_button_name(i),
                    value: pad_action_name(bindings::binding(i)),
                    values: bindings::ACTIONS.iter().map(|&a| pad_action_name(a)).collect(),
                    control: Control::Choice,
                    dim: false,
                    pending: false,
                },
                Item::Text => Line::Row {
                    label: t("look.text.label").to_owned(),
                    value: t(text_size(s).1).to_owned(),
                    values: TEXTS.iter().map(|x| t(x.1).to_owned()).collect(),
                    control: Control::Choice,
                    dim: false,
                    pending: false,
                },
                Item::Trainer(i) => {
                    let (values, at) = super::trainer::values(i);
                    Line::Row {
                        label: super::trainer::label(i),
                        value: values[at].clone(),
                        values,
                        control: if super::trainer::is_toggle(i) { Control::Switch(at == 1) } else { Control::Choice },
                        dim: !crate::trainer::ready(),
                        pending: false,
                    }
                }
                Item::TrainerVehicle(c) => {
                    let (values, at) = super::trainer::class_values(c);
                    Line::Row {
                        label: super::trainer::class_label(c),
                        value: values.get(at).cloned().unwrap_or_default(),
                        values,
                        control: Control::Choice,
                        dim: !crate::trainer::ready(),
                        pending: false,
                    }
                }
                Item::TrainerTempt => Line::Row {
                    label: t("trainer.tempt.label").to_owned(),
                    value: t("menu.choice.off").to_owned(),
                    values: vec![t("menu.choice.off").to_owned(), t("menu.choice.on").to_owned()],
                    control: Control::Switch(false),
                    dim: false,
                    pending: false,
                },
                Item::TrainerFold(k) => {
                    let value = super::trainer::fold_value(k);
                    Line::Row {
                        label: super::trainer::fold_label(k),
                        values: vec![value.clone()],
                        value,
                        control: Control::Choice,
                        dim: false,
                        pending: false,
                    }
                }
                Item::Online(r) => {
                    let value = online::value(&s.path, r);
                    let control = online::switch(&s.path, r).map_or(Control::Choice, Control::Switch);
                    Line::Row { label: online::label(&s.path, r), value: value.clone(), values: vec![value], control, dim: false, pending: false }
                }
                Item::Neural(k) => {
                    let r = neural::row(k);
                    Line::Row {
                        label: neural::label(k), value: r.values[r.at].clone(), values: r.values,
                        control: if matches!(k, "enabled" | "mask" | "ui") { Control::Switch(r.at == 1) } else { Control::Choice }, dim: false, pending: false,
                    }
                }
                Item::Heap => {
                    let read = super::extra::heap();
                    let pending = super::extra::asked().is_some_and(|a| Some(Some(a)) != read);
                    pending_any |= pending;
                    let shown = super::extra::asked().map(Some).or(read);
                    Line::Row {
                        label: t("look.heap.label").to_owned(),
                        value: shown.map_or_else(|| t("look.heap.unknown").to_owned(), heap_name),
                        values: super::extra::HEAPS.iter().map(|&mb| heap_name(Some(mb))).collect(),
                        control: Control::Choice,
                        dim: read.is_none(),
                        pending,
                    }
                }
                Item::Start(i) => {
                    let o = &super::extra::STARTS[i];
                    let at = super::extra::shown(s, i);
                    let fixed = super::extra::fixed(i);
                    let values: Vec<String> = o.values.iter().map(|v| super::picture::value_name(o.key, v.0, v.1)).collect();
                    let off_on = o.values.len() == 2 && o.values.iter().all(|v| v.1.starts_with("menu.choice.o"));
                    Line::Row {
                        label: t(&format!("look.start.{}.label", o.key)).to_owned(),
                        value: if o.key == "sensitivity" { format!("{:.2}", mouse::look_sensitivity()) } else { values[at].clone() },
                        control: if off_on { Control::Switch(o.values[at].0 == "1") } else { Control::Choice },
                        values,
                        dim: fixed || waiting(s, i).is_some(),
                        pending: false,
                    }
                }
                Item::See => Line::Row {
                    label: t("look.see.label").to_owned(),
                    value: format!("{} %", menu::see(s)),
                    values: menu::SEES.iter().map(|v| format!("{v} %")).collect(),
                    control: Control::Choice,
                    dim: false,
                    pending: false,
                },
                Item::Console => {
                    let chosen = menu::series_s(s);
                    let running = crate::console::current() == crate::console::Console::SeriesS;
                    let pending = !menu::console_fixed() && chosen != running;
                    pending_any |= pending;
                    Line::Row {
                        label: t("look.console.label").to_owned(),
                        value: console_words[usize::from(chosen)].clone(),
                        values: console_words.to_vec(),
                        control: Control::Choice,
                        dim: menu::console_fixed(),
                        pending,
                    }
                }
                Item::Opt(o) => {
                    let opt = &s.opts[o];
                    let label = if !s.menu.look.expert && opt.def.key=="upscaler_mode" {"Upscaling quality".into()} else {menu::setting_label(opt.def).to_owned()};
                    match &opt.env {
                        Some((text, _)) => Line::Row {
                            label,
                            value: text.clone(),
                            values: vec![text.clone()],
                            control: Control::Choice,
                            dim: true,
                            pending: false,
                        },
                        None => {
                            let values: Vec<String> = std::iter::once(opt.display_text(None))
                                .chain((0..opt.def.choices.len()).map(|i| opt.display_text(Some(i))))
                                .collect();
                            let texts: Vec<&str> = opt.def.choices.iter().map(|c| c.text).collect();
                            let control = match opt.wanted {
                                Some(i) if texts == ["off", "on"] => Control::Switch(i == 1),
                                _ => Control::Choice,
                            };
                            let pending = opt.wanted != opt.running && matches!(opt.when(s.live), When::Start(_));
                            pending_any |= pending;
                            let values: Vec<String> = values.into_iter().enumerate().map(|(j, v)| with_size(s, opt, j.checked_sub(1), v)).collect();
                            let value = if !s.menu.look.expert && opt.wanted.is_none() {
                                let name=match opt.def.key {
                                    "upscaler"|"frame_generator"=>"Automatic".to_owned(),
                                    _ if opt.def.target.layer_default()==Some("off")=>"Off (Default)".into(),
                                    _ if opt.def.target.layer_default()==Some("on")=>"On (Default)".into(),
                                    _ if opt.def.target.layer_default().is_none()=>"Game Default".into(),
                                    _=>opt.display_text(None),
                                };
                                with_size(s,opt,None,name)
                            } else {with_size(s, opt, opt.wanted, opt.display_text(opt.wanted))};
                            Line::Row { label, value, values, control, dim: unused(s, opt), pending }
                        }
                    }
                }
            };
            lines.push(line);
        }
    }
    // What the description beside the list is about: the bar's focus, else the row picked.
    let subject = if s.menu.look.bar.is_some() { bar_subject(s) } else { list.get(at).copied() };
    let (help_title, help_text, options, mut notes) = match subject.as_ref() {
        Some(Item::Export) => (
            t("look.share.export.label").to_owned(),
            darner_core::i18n::format("look.share.export.about", &[&super::share::FILE_NAME]),
            Vec::new(),
            vec![t("look.share.effect").to_owned()],
        ),
        Some(Item::Import) => (
            t("look.share.import.label").to_owned(),
            t("look.share.import.about").to_owned(),
            Vec::new(),
            vec![t("look.share.effect").to_owned()],
        ),
        Some(Item::Restart(key)) => (
            t(&format!("{key}.label")).to_owned(),
            t(&format!("{key}.about")).to_owned(),
            Vec::new(),
            Vec::new(),
        ),
        Some(&Item::Folder(cache)) => {
            let key = if cache { "look.cache_folder" } else { "look.home_folder" };
            let choices = super::tools::folder_choices(cache);
            let at = super::tools::folder_at(cache, &choices);
            let mut notes = vec![t("look.console.next").to_owned()];
            if super::tools::folder_fixed(cache) {
                notes.push(darner_core::i18n::format("look.folder.fixed", &[&if cache { "DARNER_CACHE_DIR" } else { "DARNER_HOME" }]));
            }
            notes.push(format!("	{}", darner_core::i18n::format("look.folder.in_use", &[&super::tools::folder_in_use(cache)])));
            (
                t(&format!("{key}.label")).to_owned(),
                t(&format!("{key}.about")).to_owned(),
                choices.into_iter().enumerate().map(|(j, c)| (c.1, j == at)).collect(),
                notes,
            )
        }
        Some(&item @ (Item::ResetAll | Item::ExportSave | Item::ImportSave | Item::ExportControls | Item::ImportControls | Item::KeybindPresets | Item::AutoDetect | Item::ZipLogs | Item::AddPlayer | Item::SwitchPlayer | Item::Close | Item::SaveQuit | Item::SaveNow)) => {
            let key = tools_action(item).unwrap_or_default();
            (t(&format!("{key}.label")).to_owned(), t(&format!("{key}.about")).to_owned(), Vec::new(), Vec::new())
        }
        Some(Item::KeyboardDriving) => (
            t("controls.keyboard_driving.label").to_owned(),
            t("controls.about.keyboard_driving").to_owned(),
            vec![
                (t("menu.choice.off").to_owned(), !mouse::keyboard_driving_wanted()),
                (t("menu.choice.on").to_owned(), mouse::keyboard_driving_wanted()),
            ],
            Vec::new(),
        ),
        Some(Item::Mnk) => {
            let on = mouse::live_enabled();
            let mut notes = vec![t("look.mnk.now").to_owned()];
            if let Some(var) = mnk_fixed() {
                notes.push(darner_core::i18n::format("look.start.fixed_by", &[&var]));
            }
            (
                t("look.mnk.label").to_owned(),
                t("look.mnk.about").to_owned(),
                vec![(t("menu.choice.off").to_owned(), !on), (t("menu.choice.on").to_owned(), on)],
                notes,
            )
        }
        Some(Item::Profile) => (
            t("look.profile.label").to_owned(),
            t("look.profile.about").to_owned(),
            mouse::Profile::ALL.iter().map(|&p| (profile_name(p).to_owned(), p == mouse::profile())).collect(),
            vec![t("look.bind.saved").to_owned()],
        ),
        Some(Item::ResetControls) => (
            t("look.reset_controls.label").to_owned(),
            t("look.reset_controls.about").to_owned(),
            Vec::new(),
            vec![t("look.bind.saved").to_owned()],
        ),
        Some(Item::PadMap) => (
            t("look.padmap.label").to_owned(),
            t("look.padmap.about").to_owned(),
            Vec::new(),
            match crate::modules::gameinput::generic_mapped() {
                Some(now) => vec![t("look.padmap.saved").to_owned(), darner_core::i18n::format("look.padmap.now", &[&now])],
                None => vec![t("look.padmap.saved").to_owned()],
            },
        ),
        Some(Item::PadFind) => (
            t("look.padbind.find.label").to_owned(),
            t("look.padbind.find.about").to_owned(),
            Vec::new(),
            vec![t("look.padbind.saved").to_owned(), t("look.padbind.extra_note").to_owned()],
        ),
        Some(&Item::PadBind(i)) => {
            let now = bindings::binding(i);
            let mut notes = vec![t("look.padbind.saved").to_owned()];
            if let Action::Macro(m) = now {
                notes.push(match bindings::macro_text(m) {
                    None => darner_core::i18n::format("look.padbind.macro_empty", &[&(m + 1)]),
                    Some((text, true)) => darner_core::i18n::format("look.padbind.macro_is", &[&(m + 1), &text]),
                    Some((text, false)) => darner_core::i18n::format("look.padbind.macro_bad", &[&(m + 1), &text]),
                });
            }
            if matches!(now, Action::Trainer(_)) {
                notes.push(t("look.padbind.trainer_note").to_owned());
            }
            if bindings::BUTTONS[i].bit & crate::modules::gameinput::extra_pad_buttons() != 0 {
                notes.push(t("look.padbind.extra_note").to_owned());
            }
            notes.push(t("look.padbind.while_menu").to_owned());
            (
                pad_button_name(i),
                t("look.padbind.about").to_owned(),
                bindings::ACTIONS.iter().map(|&a| (pad_action_name(a), a == now)).collect(),
                notes,
            )
        }
        Some(&Item::Bind(i)) => {
            let mut notes = vec![t("look.bind.saved").to_owned()];
            if !mouse::live_enabled() {
                notes.push(t("look.bind.needs_mnk").to_owned());
            }
            (
                t(&format!("look.bind.{}", mouse::CONTROLS[i].key)).to_owned(),
                t("look.bind.about").to_owned(),
                vec![(binding_shown(i), true)],
                notes,
            )
        }
        Some(Item::Text) => (
            t("look.text.label").to_owned(),
            t("look.text.about").to_owned(),
            TEXTS.iter().map(|x| (t(x.1).to_owned(), x.0 == text_size(s).0)).collect(),
            Vec::new(),
        ),
        Some(&Item::Trainer(i)) => {
            let (values, at) = super::trainer::values(i);
            let options = if super::trainer::is_toggle(i) { values.into_iter().enumerate().map(|(j, v)| (v, j == at)).collect() } else { Vec::new() };
            let mut notes = super::trainer::notes();
            notes.insert(0, match s.menu.look.capture.as_ref().filter(|c| c.option == i) {
                Some(_) => darner_core::i18n::format("trainer.hotkey.prompt", &[&super::trainer::label(i)]),
                None => t("trainer.hotkey.how").to_owned(),
            });
            (super::trainer::label(i), super::trainer::about(i), options, notes)
        }
        Some(&Item::TrainerFold(k)) => (
            super::trainer::fold_label(k),
            t("trainer.fold.about").to_owned(),
            Vec::new(),
            vec![t("trainer.hotkey.how").to_owned()],
        ),
        Some(&Item::TrainerVehicle(c)) => {
            let mut notes = super::trainer::notes();
            if super::trainer::gives_weapons(c) {
                // A weapon is given by a direct call, not the script functions that note is about.
                notes.retain(|n| n != t("trainer.untested"));
            }
            let (about, how) = super::trainer::class_about(c);
            notes.insert(0, t(how).to_owned());
            (super::trainer::class_label(c), t(about).to_owned(), Vec::new(), notes)
        }
        Some(Item::TrainerTempt) => (t("trainer.tempt.label").to_owned(), t("trainer.tempt.about").to_owned(), Vec::new(), Vec::new()),
        Some(&Item::Online(r)) => {
            let (about, chat) = online::about(r);
            (online::label(&s.path, r), about, Vec::new(), chat)
        }
        Some(&Item::Neural(k)) => {
            let r = neural::row(k);
            let options = r.values.into_iter().enumerate().map(|(i,v)| (v, i == r.at)).collect();
            (neural::label(k), r.help, options, vec![darner_gpu::dlss::neural::status()])
        }
        Some(Item::Heap) => {
            let read = super::extra::heap();
            let mut notes = vec![t("look.heap.admin").to_owned()];
            if read.is_none() {
                notes.push(t("look.heap.unknown").to_owned());
            }
            if let Some(a) = super::extra::asked() {
                notes.push(format!("\t{}", darner_core::i18n::format("look.heap.asked", &[&heap_name(Some(a))])));
            }
            (
                t("look.heap.label").to_owned(),
                t("look.heap.about").to_owned(),
                super::extra::HEAPS.iter().map(|&mb| (heap_name(Some(mb)), read == Some(Some(mb)))).collect(),
                notes,
            )
        }
        Some(&Item::Start(i)) => {
            let o = &super::extra::STARTS[i];
            let at = super::extra::shown(s, i);
            let mut notes = if super::picture::live(o.key) || matches!(
                o.key,
                "display_mode"
                    | "graphics_preset"
                    | "ds_trigger_strength"
                    | "ds_trigger_strength_left"
                    | "ds_trigger_strength_right"
                    | "ds_lightbar"
                    | "haptics_gain"
                    | "fps_line"
                    | "what_limits_fps"
                    | "map_key_speed"
                    | "perf_overlay"
                    | "lt_strength" | "rt_strength" | "strength_step"
                    | "sensitivity" | "invert_y" | "vehicle_auto_center" | "wheel_invert" | "lmb_melee"
                    | "mouse_linear_look"
            ) || o.key.starts_with("panel_")
                || o.key.starts_with("stats_")
                || o.key.starts_with("vibration_")
                || o.key == "trigger_vibration_strength"
                || super::lighting::live(o.key)
                || super::lighting::locked(o.key)
                || (o.key == "ds_haptics" && crate::modules::gameinput::dualsense_haptics_live())
                || super::extra::live_row(o.key)
            {
                Vec::new()
            } else {
                vec![t("look.console.next").to_owned()]
            };
            if super::extra::follows_controller(i) {
                notes.push(t("look.start.follows_controller").to_owned());
            } else if super::extra::fixed(i) {
                notes.push(darner_core::i18n::format("look.start.fixed_by", &[&o.first.unwrap_or("")]));
            }
            if o.key == "controls" {
                // Darner's fourth value, which the row's text came before.
                notes.push(t("look.controls.dualsense_about").to_owned());
            }
            if o.key == "fg_backend" {
                // Which one runs now: automatic does not say, and a pick waits for the next start.
                let streamline = darner_gpu::slfg::live();
                let now = if streamline { "Streamline" } else { t("look.fg_backend.darner") };
                notes.push(darner_core::i18n::format("look.fg_backend.now", &[&now]));
                if !streamline && darner_gpu::mfg::external_loaded() && o.values[at].0 == "darner" {
                    notes.push(t("look.fg_backend.unlocker").to_owned());
                }
            }
            if o.key == "native_mouse" && !mouse::live_enabled() {
                notes.push(t("look.native_mouse.needs_mnk").to_owned());
            }
            if o.key == "mouse_capture" && !mouse::live_enabled() {
                notes.push(t("look.mouse_capture.needs_mnk").to_owned());
            }
            if o.key == "pause_entries" && crate::achievements::pause::changed_by_another() {
                notes.insert(0, t("look.start.pause_entries.changed").to_owned());
            }
            if let Some(note) = waiting(s, i) {
                notes = vec![t(note).to_owned()];
            }
            (
                t(&format!("look.start.{}.label", o.key)).to_owned(),
                t(&format!("look.start.{}.about", o.key)).to_owned(),
                o.values.iter().enumerate().map(|(j, v)| (super::picture::value_name(o.key, v.0, v.1), j == at)).collect(),
                notes,
            )
        }
        Some(Item::See) => (
            t("look.see.label").to_owned(),
            t("look.see.about").to_owned(),
            menu::SEES.iter().map(|&v| (format!("{v} %"), v == menu::see(s))).collect(),
            Vec::new(),
        ),
        Some(Item::Console) => {
            let chosen = menu::series_s(s);
            let running = crate::console::current() == crate::console::Console::SeriesS;
            let mut notes = vec![t("look.console.next").to_owned()];
            if menu::console_fixed() {
                notes.push(t("look.console.cli").to_owned());
            }
            notes.push(format!("\t{}", darner_core::i18n::format("menu.status.this_run", &[&console_name(running)])));
            (
                t("look.console.label").to_owned(),
                t("look.console.about").to_owned(),
                vec![(console_words[0].clone(), !chosen), (console_words[1].clone(), chosen)],
                notes,
            )
        }
        Some(&Item::Opt(o)) => {
            let opt = &s.opts[o];
            // The default named for whose it is: the game's or the layer's.
            let layer = opt.def.target.layer_default().is_some();
            let short = darner_core::i18n::text(if layer { "menu.value.default" } else { "menu.value.title" });
            let shown = opt.display_text(None);
            let whose = t(if layer { "look.default.layer_name" } else { "look.default.title_name" });
            // "Default (Darner): DLSS ...", the value known after a colon.
            let detail = shown.strip_prefix(short).map(str::trim).and_then(|d| d.strip_prefix('(')).and_then(|d| d.strip_suffix(')'));
            let default_text = match detail {
                Some(d) if !d.is_empty() => format!("{whose}: {d}"),
                _ => whose.to_owned(),
            };
            let mut options = vec![(with_size(s, opt, None, default_text), opt.wanted.is_none())];
            options.extend((0..opt.def.choices.len()).map(|i| (with_size(s, opt, Some(i), opt.display_text(Some(i))), opt.wanted == Some(i))));
            let mut notes = Vec::new();
            if opt.def.key == "upscaler" {
                notes.push("Select DLSS and use the DLSS 5 tab for optional neural rendering.".to_owned());
            }
            if matches!(opt.def.key, "scaling_mode" | "upscaler_mode") {
                let (w, h) = output_size(s);
                notes.push(darner_core::i18n::format("look.res.output", &[&format!("{w} × {h}")]));
                if unused(s, opt) {
                    notes.push(t(if opt.def.key == "scaling_mode" { "look.res.unused_upscaler" } else { "look.res.needs_upscaler" }).to_owned());
                }
            }
            match (&opt.env, opt.def.env) {
                (Some((text, _)), Some(var)) => notes.push(darner_core::i18n::format("menu.effect.env", &[&var, text])),
                _ => {
                    let when = opt.when(s.live);
                    let soon = matches!(when, When::Now | When::Reset);
                    let running = if opt.wanted != opt.running && !soon {
                        darner_core::i18n::format("menu.status.this_run", &[&opt.display_text(opt.running)])
                    } else {
                        super::ours_status(opt.def.target)
                    };
                    // A line after a tab: plain help under the pink note, in white.
                    notes.push(format!("{}\t{running}", super::file::when_localized(when)));
                }
            }
            if opt.env.is_none() {
                // What the first value, the default, is.
                let key = if opt.def.target.layer_default().is_some() { "look.default.layer" } else { "look.default.title" };
                notes.push(format!("	{}", t(key)));
            }
            if s.manager.is_none() && opt.def.target.in_block() {
                notes.push(t("menu.status.no_hooks").to_owned());
            }
            (menu::setting_label(opt.def).to_owned(), menu::setting_about(opt.def).to_owned(), options, notes)
        }
        // A bar trigger with nothing of its own: its name, and what its menu holds.
        None => match s.menu.look.bar {
            Some(spot) => {
                let held: Vec<String> = entries_of(spot)
                    .iter()
                    .filter_map(|e| match entry_line(e) {
                        dmenu::BarLine::Entry { label, .. } => Some(label),
                        dmenu::BarLine::Divider => None,
                    })
                    .collect();
                (spot_label(spot), held.join(" · "), Vec::new(), Vec::new())
            }
            None => (String::new(), String::new(), Vec::new(), Vec::new()),
        },
    };
    // An untested option of the title's: its effect here is not known.
    if matches!(subject, Some(Item::Opt(o)) if s.opts[o].def.page == Page::Untested) {
        notes.push(format!("\t{}", t("menu.page_about.untested")));
    }
    let foot_note = match &s.menu.note {
        Some(note) => Some(note.clone()),
        None if pending_any => Some(t("look.pending_restart").to_owned()),
        None => None,
    };
    // The tags beside the values: the tab a search result is in, untested, waiting for a
    // restart, listening for a key, and a key two controls share (that did not by default).
    let bound: Vec<String> = (0..mouse::CONTROLS.len()).map(binding_shown).collect();
    let unbound = t("look.bind.none");
    let playstation = crate::modules::gameinput::playstation_pad_present();
    let mut tags = vec![Vec::new(); lines.len()];
    for &(line, item) in &line_items {
        let mut row: Vec<(String, dmenu::Mark)> = Vec::new();
        if tabs[tab].name == SEARCH
            && let Some(home) = tabs.iter().find(|t_| {
                t_.name != QUICK && t_.name != SEARCH && t_.sections.iter().any(|sec| sec.items.contains(&item))
            })
        {
            row.push((upper(t(home.name), chinese), dmenu::Mark::Quiet));
        }
        match item {
            Item::Opt(o) if s.opts[o].def.page == Page::Untested => row.push((upper(t("look.tag.untested"), chinese), dmenu::Mark::Quiet)),
            Item::Bind(i) if menu::rebinding(s) == Some(i) => row.push((upper(t("look.tag.listening"), chinese), dmenu::Mark::Info)),
            Item::Trainer(i) if s.menu.look.capture.as_ref().is_some_and(|c| c.option == i) => {
                row.push((upper(t("trainer.hotkey.tag"), chinese), dmenu::Mark::Info))
            }
            // Its hotkey slot: what is bound, or SET HOTKEY (a click on it, as Triangle / Y).
            Item::Trainer(i) => match hotkey_shown(i, playstation) {
                // SET HOTKEY on the row picked only; a hotkey bound on every row.
                h if h.is_empty() => {
                    if line == picked {
                        row.push((upper(t("look.foot.set_hotkey"), chinese), dmenu::Mark::Info));
                    }
                }
                h => row.push((h, dmenu::Mark::Quiet)),
            },
            Item::TrainerVehicle(c) => {
                if let Some(stage) = super::trainer::spawn_stage_of(c) {
                    row.push((upper(t(stage), chinese), dmenu::Mark::Info));
                }
            }
            Item::PadFind if s.menu.look.finding.is_some() => row.push((upper(t("look.padbind.find.tag"), chinese), dmenu::Mark::Info)),
            Item::Bind(i) if bound[i] != unbound => {
                let clash = (0..bound.len()).find(|&j| {
                    j != i && bound[j] == bound[i] && mouse::CONTROLS[j].default_text != mouse::CONTROLS[i].default_text
                });
                if let Some(j) = clash {
                    let other = t(&format!("look.bind.{}", mouse::CONTROLS[j].key)).to_owned();
                    row.push((upper(&darner_core::i18n::format("look.tag.same_key", &[&other]), chinese), dmenu::Mark::Bad));
                }
            }
            _ => {}
        }
        if matches!(lines.get(line), Some(Line::Row { pending: true, .. })) {
            row.push((upper(t("look.tag.restart"), chinese), dmenu::Mark::Warn));
        }
        if s.menu.look.studio.initial.iter().find(|(i,_)|*i==item)
            .is_some_and(|val| !s.menu.look.studio.last.contains(val)) {
            row.push(("Changed".into(),dmenu::Mark::Info));
        }
        if let Item::Opt(o)=item {
            let impact=match s.opts[o].def.key {
                "resolution"|"upscaler_mode"|"scaling_mode"|"reflection_quality"=>Some("High"),
                "texture_detail"|"motion_blur"|"frame_generation"=>Some("Medium"),
                "exposure"|"gamma"|"upscaler_sharpening"=>Some("Low"),
                _=>None,
            };
            if let Some(cost)=impact {row.push((format!("{cost} cost"),dmenu::Mark::Quiet));}
        }
        tags[line] = row;
    }
    // Only the trainer uses a card grid.
    let quick = if tabs[tab].name == TRAINER && s.menu.look.search.is_none() {
        trainer_cards()
    } else {
        0
    };
    // Per line: drawn as a button (a trainer action).
    let mut kinds = vec![dmenu::RowKind::Plain; lines.len()];
    for &(line, item) in &line_items {
        if let Item::Trainer(i) = item
            && !super::trainer::is_toggle(i)
        {
            kinds[line] = dmenu::RowKind::Action;
        }
    }
    let mut view = View {
        kinds,
        shortcut: s.menu.look.shortcut,
        phase: s.menu.look.studio.phase,
        preview: !s.menu.look.expert && !studio::active(s) && !super::tools::list_open()
            && s.menu.look.choosing.is_none() && matches!(subject,Some(Item::Opt(o)) if matches!(s.opts[o].when(s.live),When::Now|When::Reset)),
        scale: s.menu.look.studio.scale.max(1),
        graph: if s.menu.look.expert && menu_graphs(s) {s.menu.look.studio.graph.clone()}else{vec![]},
        compact: !s.menu.look.expert && (s.menu.look.footer_menu || s.menu.look.bar.is_none() && s.menu.look.open.is_none()),
        expert: s.menu.look.expert,
        presets: match list.first() {
            Some(&Item::Start(i)) if tabs[tab].name == QUICK && super::picture::is_preset(i) => {
                let names = super::extra::STARTS[i].values.iter().map(|&(_, key)| t(key).to_owned()).collect();
                Some((super::picture::current(s, i), names))
            }
            _ => None,
        },
        tags,
        quick,
        search: s.menu.look.search.clone(),
        live: live_card(chinese),
        waiting: waiting_card(s, &tabs, chinese),
        bar: Some(action_bar(s, chinese)),
        text_box: text_box_view(s),
        hover_tab: s.menu.look.hover_tab,
        top: s.menu.look.top.filter(|&(t, ..)| t == tab).map(|(_, top, free)| (top, free)),
        chinese,
        title: "DARNER".to_owned(),
        tabs: tabs.iter().map(|page| {
            let key = match page.name {
                QUICK => "look.section.quick",
                "look.tab.picture" if !s.menu.look.expert => "look.simple.graphics",
                "look.tab.display" if !s.menu.look.expert => "look.simple.interface",
                "look.tab.advanced" if !s.menu.look.expert => "look.simple.advanced",
                name => name,
            };
            t(key).to_owned()
        }).collect(),
        tab,
        lines,
        // The bar has the focus: no row is lit.
        picked: match s.menu.look.shortcut {
            Some(dmenu::Hit::Optimize) => 0,
            Some(_) => usize::MAX,
            None if s.menu.look.bar.is_some() => usize::MAX,
            None => picked,
        },
        help_title: upper(&help_title, chinese || !s.menu.look.expert),
        help_text,
        options,
        choosing: s.menu.look.choosing,
        notes,
        foot_note,
        pad: s.menu.look.pad,
        playstation: s.menu.look.pad && crate::modules::gameinput::playstation_pad_present(),
        editing: s.menu.look.editing,
        ask_reset: s.menu.look.ask_reset || s.menu.look.ask_tempt,
        see: menu::see(s),
        dock: matches!(menu_layout(s).as_str(), "left" | "right"),
        dock_right: menu_layout(s) == "right",
        text: text_size(s).2,
        words: Words {
            buttons: [
                (upper(t(if tabs[tab].name == TRAINER { "look.foot.set_hotkey" } else { "look.foot.reset_all" }), chinese), 'Y'),
                (upper(t("look.foot.reset_default"), chinese), 'X'),
                (upper(t("look.foot.switch_tab"), chinese), 'T'),
                (upper(t("look.foot.select"), chinese), 'A'),
                (upper(t("look.foot.back"), chinese), 'B'),
            ],
            reset_title: upper(t(if s.menu.look.ask_tempt { "trainer.tempt.ask_title" } else { "look.reset.title" }), chinese),
            reset_text: t(if s.menu.look.ask_tempt { "trainer.tempt.ask_text" } else { "look.reset.text" }).to_owned(),
            yes: upper(t("look.reset.yes"), chinese),
            no: upper(t("look.reset.no"), chinese),
        },
    };
    // IMPORT SAVE's or AUTO-DETECT's list in place of the tab's rows (Darner's lists).
    if let Some(list) = super::tools::list_view(s) {
        view.lines = std::iter::once(Line::Heading(upper(&list.title, chinese)))
            .chain(list.rows.into_iter().map(|(label, value)| Line::Row {
                label,
                values: vec![value.clone()],
                value,
                control: Control::Choice,
                dim: false,
                pending: false,
            }))
            .collect();
        view.picked = list.picked + 1;
        view.help_title = upper(&list.about_title, chinese);
        view.help_text = list.about;
        view.options = Vec::new();
        view.notes = Vec::new();
        view.choosing = None;
        view.tags = vec![Vec::new(); view.lines.len()];
        view.kinds = vec![dmenu::RowKind::Plain; view.lines.len()];
        view.quick = 0;
        view.presets = None;
        view.bar = None;
    }
    // The trainer's credit beside every trainer row (its licence asks for visible credit),
    // and where to go for the whole trainer.
    if tabs[tab].name == TRAINER && super::tools::list_view(s).is_none() && s.menu.look.shortcut.is_none() {
        if !view.help_text.is_empty() {
            view.help_text.push_str("\n\n");
        }
        view.help_text.push_str(if chinese { TRAINER_CREDIT_ZH } else { TRAINER_CREDIT });
    }
    if let Some(target) = s.menu.look.shortcut {
        let (name, help) = match target {
            dmenu::Hit::Optimize => ("Auto Optimize", "Choose a graphics goal or test which quality setting can hold 30 FPS."),
            dmenu::Hit::More => ("More actions", "Open the settings advisor, profiles, history and other tools."),
            dmenu::Hit::Bar(BarSpot::Close) => ("Close", "Return to the game."),
            dmenu::Hit::Expert => ("Expert", "Show every setting, or only the main ones. Search always finds every setting."),
            dmenu::Hit::Bar(BarSpot::SaveMore) => ("Save options", "Save and restart the game, or save and close it."),
            dmenu::Hit::Bar(BarSpot::Menu(_)) => ("Profile", "Switch to another player profile, or add one. Each profile has its own saves and settings."),
            _ => ("Save changes", "Save current settings. Some changes require a restart."),
        };
        view.help_title = name.into();
        view.help_text = help.into();
        view.options.clear();
        view.notes.clear();
        view.preview = false;
    }
    studio::decorate(s,&mut view);
    view
}

/// The card's line under the big figure: the label, the frame generation rate when it is on
/// (as the corner panel shows it), and the card's busy share.
fn live_line(rates: Option<darner_gpu::overlay::display::Rates>, busy: Option<f64>) -> String {
    let mut line = vec![t("look.live.fps").to_owned()];
    if let Some(generated) = rates.and_then(|r| r.generated) {
        line.push(darner_core::i18n::format("look.live.generated", &[&format!("{generated:.0}")]));
    }
    if let Some(busy) = busy {
        line.push(darner_core::i18n::format("look.live.busy", &[&format!("{busy:.0}")]));
    }
    line.join(" · ")
}

/// What the game runs at now, for the card beside the values.
fn live_card(chinese: bool) -> Option<dmenu::Live> {
    let (rates, busy, memory) = darner_gpu::overlay::perf::live();
    if rates.is_none() && memory.is_none() {
        return None;
    }
    let line = live_line(rates, busy);
    let gb = |bytes: u64| format!("{:.1}", bytes as f64 / (1u64 << 30) as f64);
    let mut memory_line = memory.map_or_else(String::new, |(used, budget)| {
        darner_core::i18n::format("look.live.memory", &[&gb(used), &gb(budget)])
    });
    if let Some(Some(mb)) = super::extra::heap() {
        if !memory_line.is_empty() {
            memory_line.push_str(" · ");
        }
        memory_line.push_str(&darner_core::i18n::format("look.live.heap", &[&format!("{mb} MiB")]));
    }
    Some(dmenu::Live {
        title: upper(t("look.live.title"), chinese),
        figure: rates.map_or_else(|| "--".to_owned(), |r| format!("{:.0}", r.fps)),
        line,
        memory: memory.filter(|&(_, budget)| budget > 0).map(|(used, budget)| used as f32 / budget as f32),
        memory_line,
    })
}

/// The rows changed that wait for a restart, in every tab, for the card beside the values.
fn waiting_card(s: &State, tabs: &[Tab], chinese: bool) -> Option<dmenu::Waiting> {
    let mut rows: Vec<String> = Vec::new();
    let mut seen: Vec<Item> = Vec::new();
    for item in tabs.iter().flat_map(|t_| t_.sections.iter()).flat_map(|sec| sec.items.iter().copied()) {
        if seen.contains(&item) {
            continue;
        }
        seen.push(item);
        let pending = match item {
            Item::Opt(o) => {
                let opt = &s.opts[o];
                opt.env.is_none() && opt.wanted != opt.running && matches!(opt.when(s.live), When::Start(_))
            }
            Item::Heap => {
                let read = super::extra::heap();
                super::extra::asked().is_some_and(|a| Some(Some(a)) != read)
            }
            Item::Console => {
                !menu::console_fixed() && menu::series_s(s) != (crate::console::current() == crate::console::Console::SeriesS)
            }
            Item::Folder(cache) => !super::tools::folder_fixed(cache) && super::tools::folder_pending(cache),
            _ => false,
        };
        if pending {
            rows.push(label_of(s, item));
        }
    }
    if rows.is_empty() {
        return None;
    }
    Some(dmenu::Waiting {
        title: upper(t("look.waiting.title"), chinese),
        rows,
        how: t("look.waiting.how").to_owned(),
    })
}

fn opt_of<'a>(s: &'a State, key: &str) -> Option<&'a super::Opt> {
    s.opts.iter().find(|o| o.def.key == key)
}

/// The value an option has in the file (the environment's first), if any.
fn value_of(opt: &super::Opt) -> Option<f64> {
    match &opt.env {
        Some((_, v)) => Some(*v),
        None => opt.wanted.map(|i| opt.def.choices[i].value),
    }
}

/// The output size chosen (at the next start), else the console's default.
fn output_size(s: &State) -> (u32, u32) {
    match opt_of(s, "resolution").and_then(value_of) {
        Some(v) => darner_game::settings::size_of(v),
        None if crate::console::current() == crate::console::Console::SeriesS => (1920, 1080),
        None => (3840, 2160),
    }
}

/// Whether DLSS or FSR upscales (the default is the layer's DLSS or FSR).
fn upscaler_on(s: &State) -> bool {
    opt_of(s, "upscaler").and_then(value_of).is_none_or(|v| v != 0.0)
}

/// Whether the option does nothing as the others stand.
fn unused(s: &State, opt: &super::Opt) -> bool {
    match opt.def.key {
        "scaling_mode" => upscaler_on(s),
        "upscaler_mode" => !upscaler_on(s),
        _ => false,
    }
}

/// The render size of a value of the render scale or of the upscaler's mode,
/// after its name: "2/3 · 1280 × 720".
fn with_size(s: &State, opt: &super::Opt, pick: Option<usize>, text: String) -> String {
    let (w, h) = output_size(s);
    let size = match opt.def.key {
        "scaling_mode" => {
            let i = match pick {
                Some(i) => Some(i),
                None => opt.title.map(|v| v as usize),
            };
            i.and_then(|i| opt.def.choices.get(i)).and_then(|c| {
                let (a, b) = c.text.split_once('/')?;
                let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
                Some(((w as f64 * a / b).round() as u32, (h as f64 * a / b).round() as u32))
            })
        }
        "upscaler_mode" => {
            let r = match &opt.env {
                Some((_, v)) => *v,
                None => pick.map_or(0.5, |i| opt.def.choices[i].value),
            };
            let side = |x: u32| (((x as f64 * r) / 16.0).round() as u32 * 16).max(16);
            Some((side(w), side(h)))
        }
        _ => None,
    };
    match size {
        Some((a, b)) => format!("{text} · {a} × {b}"),
        None => text,
    }
}

/// The size [`show`] first paints the menu at, to learn whether it can be painted.
const PROBE: (u32, u32) = (1280, 720);

/// Opens the menu where it was (the pause menu's Darner menu entry,
/// `crate::achievements::pause`).
pub(super) fn open_from_pause(s: &mut State) {
    menu::open_now(s);
    settle_top(s);
    show(s);
}

/// Shows the menu as it stands in the new look, from the next present on.
/// False if it cannot be (the caller shows the classic panel).
pub(super) fn show(s: &State) -> bool {
    /// The layout last tried and when: it is tried again when it changes, else once a second. Tried
    /// at every step it was a second painting, on the thread that reads the keys.
    static TRIED: std::sync::Mutex<Option<((bool, u32, u32), std::time::Instant)>> = std::sync::Mutex::new(None);
    if s.opts.is_empty() {
        return false;
    }
    let v = view(s);
    // A first painting here tells whether GDI paints at all: at 1280x720, the
    // smallest picture Darner's box is laid out for (below 200 lines it is not
    // painted, so a smaller try would always fall back to the classic panel).
    // `fits`, not `paint`: the trial must not move where clicks land.
    let layout = (v.dock, v.scale, v.text.to_bits());
    let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
    if !tried.is_some_and(|(was, at)| was == layout && at.elapsed() < std::time::Duration::from_secs(1)) {
        *tried = None;
        if !dmenu::fits(&darner_view(&v), PROBE.0, PROBE.1) {
            return false;
        }
        *tried = Some((layout, std::time::Instant::now()));
    }
    drop(tried);
    darner_gpu::overlay::show_painted(Arc::new(move |w, h| paint(&v, w, h)));
    true
}

// ---------------------------------------------------------------- painting

/// The keys a foot word stands for: on the keyboard, and on a pad (the words' order:
/// reset all, reset to default, switch tab, select, back).
const KEYBOARD_KEYS: [&str; 5] = ["F", "SPACE", "Q/E", "ENTER", "ESC"];
const PAD_KEYS: [&str; 5] = ["Y", "X", "LB/RB", "A", "B"];
const PLAYSTATION_KEYS: [&str; 5] = ["TRIANGLE", "SQUARE", "L1/R1", "CROSS", "CIRCLE"];

/// The menu as Darner draws it (`darner_gpu::overlay::dmenu`): the look's view in its terms.
fn darner_view(v: &View) -> dmenu::MenuView {
    let off_words = [t("menu.choice.off"), t("menu.value.default"), t("menu.value.title")];
    let rows = v
        .lines
        .iter()
        .enumerate()
        .map(|(n, line)| match line {
            Line::Heading(name) => dmenu::MenuRow::Heading(name.clone()),
            Line::Row { label, value, values, control, dim, pending } => {
                let toggle = match control {
                    Control::Switch(on) => Some(*on),
                    Control::Choice => None,
                };
                let tone = match toggle {
                    Some(true) => dmenu::Tone::On,
                    Some(false) => dmenu::Tone::Off,
                    None if off_words.iter().any(|w| !w.is_empty() && value.starts_with(w)) => dmenu::Tone::Off,
                    None if values.len() >= 2 => dmenu::Tone::Choice,
                    None => dmenu::Tone::Plain,
                };
                let place = (v.expert && toggle.is_none() && values.len() >= 2)
                    .then(|| values.iter().position(|x| x == value).map(|i| (i + 1, values.len())))
                    .flatten();
                let label = if !v.expert || v.chinese { label.clone() } else { label.to_uppercase() };
                let value = if !v.expert || v.chinese { value.clone() } else { value.to_uppercase() };
                let tags = v.tags.get(n).cloned().unwrap_or_default();
                let kind = v.kinds.get(n).copied().unwrap_or_default();
                dmenu::MenuRow::Setting { label, value, tone, toggle, place, pending: *pending, dim: *dim, tags, kind }
            }
        })
        .collect();
    let keys = if v.playstation {
        PLAYSTATION_KEYS
    } else if v.pad {
        PAD_KEYS
    } else {
        KEYBOARD_KEYS
    };
    // The keys in the boxes at either end of the tabs.
    let (prev_key, next_key) = match keys[2].split_once('/') {
        Some((a, b)) => (a.to_owned(), b.to_owned()),
        None => ("Q".to_owned(), "E".to_owned()),
    };
    // The tab keys are in the boxes at either end of the tabs: not repeated in the hint.
    let hint = v
        .words
        .buttons
        .iter()
        .zip(keys)
        .enumerate()
        .filter(|&(n, _)| n != 2)
        .rev()
        .map(|(_, ((word, _), key))| format!("{key} {word}"))
        .collect::<Vec<_>>()
        .join("   ");
    let hint=if v.pad && v.tab==0 && v.presets.is_some() {format!("{} Tools   {} Select   {} Back",keys[0],keys[3],keys[4])} else {hint};
    let notes = v.notes.clone();
    dmenu::MenuView {
        tools_key: if v.playstation { "Create" } else if v.pad { "View" } else { "T" },
        tools_label: if v.pad { "Expert mode" } else { "Tools" },
        shortcut:v.shortcut,phase:v.phase,preview:v.preview,
        scale: if v.scale<80 {100}else{v.scale},graph:v.graph.clone(),compact:v.compact,dock:v.dock,dock_right:v.dock_right,
        expert: v.expert,
        expert_label: t("look.simple.expert").to_owned(),
        optimize_label: t("look.simple.optimize").to_owned(),
        presets: v.presets.clone(),
        title: v.title.clone(),
        hint,
        // The search's results are a tab of their own, not drawn in the strip.
        tabs: {
            let names = if v.search.is_some() { v.tabs[..v.tabs.len().saturating_sub(1)].to_vec() } else { v.tabs.clone() };
            // The column's tab titles in capitals, easier to read at a glance (anth_iv, 12-17).
            if v.dock { names.iter().map(|n| n.to_uppercase()).collect() } else { names }
        },
        tab: v.tab,
        hover_tab: v.hover_tab,
        top: v.top,
        rows,
        picked: v.picked,
        about_title: v.help_title.clone(),
        about: v.help_text.clone(),
        values: v.options.clone(),
        choosing: v.choosing,
        notes,
        note: v.foot_note.clone().unwrap_or_default(),
        build: darner_gpu::build_name().to_owned(),
        question: v.ask_reset.then(|| dmenu::Question {
            title: v.words.reset_title.clone(),
            text: v.words.reset_text.clone(),
            yes: format!("{}  {}", keys[3], v.words.yes),
            no: format!("{}  {}", keys[4], v.words.no),
        }),
        see: v.see,
        text: v.text,
        quick: v.quick,
        search: v.search.clone(),
        search_hint: t("look.search.hint").to_owned(),
        live: v.live.clone(),
        waiting: v.waiting.clone(),
        prev_key,
        next_key,
        editing: v.editing,
        bar: v.bar.clone(),
        text_box: v.text_box.clone(),
    }
}

/// The menu's picture for an output `w` x `h`, as Darner draws it.
fn paint(v: &View, w: u32, h: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    dmenu::paint(&darner_view(v), w, h)
}

/// Opens the text box for `field`.
fn open_text_box(s: &mut State, field: online::Field) {
    let (text, max, masked) = online::field(&s.path, field);
    s.menu.look.typing = Some(textbox::TextBox::new(field, text, max, masked));
    s.menu.look.choosing = None;
}

/// The text box done or cancelled: the words go to their row's field.
fn close_text_box(s: &mut State, outcome: textbox::Outcome) {
    let Some(tb) = s.menu.look.typing.take() else { return };
    if let textbox::Outcome::Done(text) = outcome {
        let n = online::commit(&s.path, tb.field, &text);
        s.menu.note = (!n.is_empty()).then_some(n);
    }
}

/// A key of the text box clicked.
fn text_key(s: &mut State, key: usize) {
    let Some(tb) = s.menu.look.typing.as_mut() else { return };
    tb.at = key;
    match tb.press(key, online::clipboard) {
        textbox::Outcome::Typing(_) => {}
        done => close_text_box(s, done),
    }
}

/// Whether the text box is open (it takes every key and button then).
pub(super) fn text_open(s: &State) -> bool {
    s.menu.look.typing.is_some()
}

/// One poll with the text box open: the menu's direction bits held, the pad's buttons now and
/// at the last poll, the keys pressed this poll and whether Ctrl is held. Whether to paint.
pub(super) fn text_poll(s: &mut State, held: u32, pad: u32, before: u32, keys: &[u8], fresh: &[u8], ctrl: bool, now: std::time::Instant) -> bool {
    let Some(tb) = s.menu.look.typing.as_mut() else { return false };
    // A letter key held (W, A, S, D move a keyboard player's stick) does not move the cursor.
    let held = if keys.iter().any(|&vk| textbox::typing_key(vk)) { 0 } else { held };
    let before_text = (tb.text.clone(), tb.at, tb.caps);
    // Keyboard arrows move on the keys too; Enter and Esc are the keyboard's Done and cancel.
    let mut outcome = tb.keys(fresh, ctrl, textbox::typed, online::clipboard);
    if outcome == textbox::Outcome::Typing(false) || outcome == textbox::Outcome::Typing(true) {
        let typed = matches!(outcome, textbox::Outcome::Typing(true));
        outcome = match tb.pad(held & (UP | DOWN | LEFT | RIGHT), pad, before, now, online::clipboard) {
            textbox::Outcome::Typing(c) => textbox::Outcome::Typing(c || typed),
            done => done,
        };
    }
    if pad != 0 {
        s.menu.look.pad = true;
    }
    match outcome {
        textbox::Outcome::Typing(_) => s.menu.look.typing.as_ref().is_some_and(|tb| (tb.text.clone(), tb.at, tb.caps) != before_text),
        done => {
            close_text_box(s, done);
            true
        }
    }
}

/// What the open text box shows.
fn text_box_view(s: &State) -> Option<dmenu::TextBox> {
    let tb = s.menu.look.typing.as_ref()?;
    Some(dmenu::TextBox {
        title: t(online::field_title(tb.field)).to_owned(),
        text: tb.shown(),
        keys: (0..textbox::KEYS).map(|k| tb.label(k)).collect(),
        at: tb.at,
        hint: t(if s.menu.look.pad { "look.text_box.pad" } else { "look.text_box.keys" }).to_owned(),
    })
}

#[cfg(test)]
mod map_tests {
    use super::{MAP_SKIP_AFTER, MapStep, Mapping, map_step};

    #[test]
    fn map_steps_take_buttons_skip_refuse_twice_and_end() {
        let t0 = std::time::Instant::now();
        let mut m = Mapping { step: 0, taken: [0; 20], wait: true, since: t0, skip_dpad: false };
        // Enter that started it is still held: wait.
        assert_eq!(map_step(&mut m, &[], &[0x0D], t0), MapStep::Waiting);
        assert_eq!(map_step(&mut m, &[], &[], t0), MapStep::Waiting);
        assert!(!m.wait);
        assert_eq!(map_step(&mut m, &[3], &[], t0), MapStep::Next);
        assert_eq!((m.step, m.taken[0]), (1, 3));
        // Still held: wait for the release.
        assert_eq!(map_step(&mut m, &[3], &[], t0), MapStep::Waiting);
        assert_eq!(map_step(&mut m, &[], &[], t0), MapStep::Waiting);
        // The same button again is refused.
        assert_eq!(map_step(&mut m, &[3], &[], t0), MapStep::Taken(0));
        assert_eq!(map_step(&mut m, &[], &[], t0), MapStep::Waiting);
        // Backspace leaves B empty; no press for a while leaves X empty.
        assert_eq!(map_step(&mut m, &[], &[0x08], t0), MapStep::Next);
        assert_eq!(map_step(&mut m, &[], &[], t0), MapStep::Waiting);
        assert_eq!(map_step(&mut m, &[], &[], t0 + MAP_SKIP_AFTER), MapStep::Next);
        assert_eq!(&m.taken[..3], &[3, 0, 0]);
        assert_eq!(map_step(&mut m, &[], &[], t0 + MAP_SKIP_AFTER), MapStep::Waiting);
        assert_eq!(map_step(&mut m, &[], &[0x0D], t0 + MAP_SKIP_AFTER), MapStep::Done);
        assert_eq!(map_step(&mut m, &[], &[0x1B], t0), MapStep::Cancel);
    }

    #[test]
    fn a_hat_d_pad_is_not_asked_for() {
        let t0 = std::time::Instant::now();
        let mut m = Mapping { step: 11, taken: [0; 20], wait: false, since: t0, skip_dpad: true };
        // RS taken: the next step is the first extra button, not D-pad up.
        assert_eq!(map_step(&mut m, &[15], &[], t0), MapStep::Next);
        assert_eq!(m.step, 16);
        assert_eq!(&m.taken[12..16], &[0, 0, 0, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neural_tab_follows_picture_for_every_upscaler() {
        use super::super::{Opt, file, parse};
        let opts: Vec<_> = darner_game::settings::SETTINGS.iter().map(|def| Opt {
            def, wanted: None, running: None, queued: None, title: None, env: None,
        }).collect();
        let mut state = State {
            path: Default::default(), file: file::File::parse(""), opts,
            menu: menu::Menu::default(), manager: None, live: false, applied: false,
        };
        let i = state.opts.iter().position(|o| o.def.key == "upscaler").unwrap();
        assert_eq!(parse(state.opts[i].def, "DLSS 5"), None);
        for name in ["dlss", "fsr", "off", "dittosr"] {
            state.opts[i].wanted = parse(state.opts[i].def, name).unwrap();
            let pages = tabs(&state);
            let picture = pages.iter().position(|p|p.name=="look.tab.picture").unwrap();
            assert_eq!(pages[picture+1].name, "DLSS 5");
            assert_eq!(rows(&pages[picture+1])[0], Item::Neural("enabled"));
            assert!(!rows(&pages[picture]).contains(&Item::Neural("enabled")));
        }
    }

    /// The DLSS 5 tab lists every neural row in the Simple view too, with or without the pass on.
    #[test]
    fn neural_tab_shows_every_row_by_default() {
        let mut s = state();
        assert!(!s.menu.look.expert);
        let pages = tabs(&s);
        let page = pages.iter().find(|p| p.name == "DLSS 5").unwrap();
        let shown = rows(page);
        for k in neural::rows() {
            assert!(shown.contains(&Item::Neural(k)), "{k} is hidden");
            assert!(neural::row(k).help.len() > 80, "{k} has too short a help");
        }
        click(&mut s, dmenu::Hit::Expert);
        let pages = tabs(&s);
        let page = pages.iter().find(|p| p.name == "DLSS 5").unwrap();
        assert_eq!(rows(page).len(), neural::rows().count());
    }

    /// Every key the layout names, with its `+`/`*` mark taken off.
    fn layout_keys() -> Vec<&'static str> {
        LAYOUT.iter().flat_map(|(_, sections)| sections.iter()).flat_map(|(_, keys)| keys.iter()).map(|k| k.trim_start_matches(['+', '*'])).collect()
    }

    /// Nothing falls into "Other": every tested setting of the title is in a
    /// Darner tab.
    #[test]
    fn every_tested_setting_has_a_place_in_the_layout() {
        let keys = layout_keys();
        let missing: Vec<&str> = darner_game::settings::SETTINGS
            .iter()
            .filter(|o| o.page == Page::Picture && !keys.contains(&o.key))
            .map(|o| o.key)
            .collect();
        assert!(missing.is_empty(), "not in any tab: {missing:?}");
    }

    /// A title setting the layout names exists, tested or untested (an untested one named here
    /// is drawn in its section, not in the untested group).
    #[test]
    fn every_named_title_setting_exists() {
        let keys = layout_keys();
        assert!(keys.contains(&"reflection_quality"));
        let rq = darner_game::settings::SETTINGS.iter().find(|o| o.key == "reflection_quality").expect("reflection_quality");
        assert!(matches!(rq.page, Page::Picture | Page::Untested));
    }

    /// Every start row (Darner's rows and the base's) is shown in a tab, by its `+key`: without
    /// the `+` it is looked for among the title's settings and left out (`cutscene_gate` was).
    #[test]
    fn every_start_row_has_a_place_in_the_layout() {
        let keys: Vec<&str> = LAYOUT.iter().flat_map(|(_, sections)| sections.iter()).flat_map(|(_, keys)| keys.iter().copied()).collect();
        let missing: Vec<&str> =
            super::super::extra::STARTS.iter().map(|o| o.key).filter(|k| !keys.iter().any(|l| l.strip_prefix('+') == Some(*k))).collect();
        assert!(missing.is_empty(), "not in any tab: {missing:?}");
    }

    #[test]
    fn the_mouse_is_scaled_from_the_window_to_the_output() {
        assert_eq!(client_to_output((0, 0), (1280, 720), (2560, 1440)), Some((0, 0)));
        assert_eq!(client_to_output((640, 360), (1280, 720), (2560, 1440)), Some((1280, 720)));
        assert_eq!(client_to_output((1279, 719), (1280, 720), (2560, 1440)), Some((2558, 1438)));
        assert_eq!(client_to_output((1280, 10), (1280, 720), (2560, 1440)), None);
        assert_eq!(client_to_output((-1, 10), (1280, 720), (2560, 1440)), None);
        assert_eq!(client_to_output((1, 1), (0, 720), (2560, 1440)), None);
    }

    /// The bar place of a menu of [`BAR_MENUS`].
    fn spot_of(id: BarMenuId) -> BarSpot {
        BarSpot::Menu(BAR_MENUS.iter().position(|m| m.id == id).expect("in the table"))
    }

    /// F1's text box, in the sequence the input loop gives it: the presses while it is open
    /// (A on a key, Y a space, A held) only type, the keyboard's letters do not move the
    /// cursor, RB is Done (the Chat row's words go to the session: none, so its note), and a
    /// press made while RB is still held does not also act in the menu.
    #[test]
    fn the_text_box_takes_every_press_and_the_one_that_closes_it_does_nothing_else() {
        use super::super::menu::input_with_state;
        use textbox::{PAD_A, PAD_RB, PAD_Y};
        let _state = super::super::STATE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = state();
        menu::open_for_test(&mut s);
        open_text_box(&mut s, online::Field::Chat);
        *super::super::state() = Some(s);
        let look = || {
            let g = super::super::state();
            let s = g.as_ref().expect("installed");
            (s.menu.look.typing.clone(), s.menu.look.ask_reset, s.menu.note.clone())
        };
        // A and Y (also the menu's Select and Reset all): a letter and a space, nothing else.
        input_with_state(CONFIRM | RESET_ALL, PAD_A | PAD_Y, &[]);
        let (tb, ask, _) = look();
        assert_eq!(tb.as_ref().map(|t| t.text.as_str()), Some("q "));
        assert!(!ask, "Y reached the menu");
        // A still held: no second letter. W pressed (also a keyboard player's stick up): its
        // letter, in the keyboard's layout, and the cursor stays on q.
        input_with_state(CONFIRM | UP, PAD_A, &[0x57]);
        let (tb, ..) = look();
        let tb = tb.expect("open");
        assert!(tb.text.starts_with("q ") && tb.text.chars().count() == 3, "{:?}", tb.text);
        assert_eq!(tb.at, 10, "W moved the cursor");
        input_with_state(0, 0, &[]);
        // RB: done.
        input_with_state(0, PAD_RB, &[]);
        let (tb, _, note) = look();
        assert!(tb.is_none(), "RB left the box open");
        let said = note.clone();
        assert_eq!(said.as_deref(), Some(t("online.done.not_in_session")));
        // A pressed while RB is still down: swallowed, the menu's note stands.
        input_with_state(CONFIRM, PAD_RB | PAD_A, &[]);
        assert_eq!(look().2, said, "the press after Done acted in the menu");
        let _ = super::super::state().take();
        super::super::set_menu_open(false);
    }

    /// A menu state with every title setting at its default, as `tools`' tests make it.
    pub(super) fn state() -> State {
        let opts = darner_game::settings::SETTINGS
            .iter()
            .map(|def| super::super::Opt { def, wanted: None, running: None, queued: None, title: None, env: None })
            .collect();
        State {
            path: std::env::temp_dir().join("darner-look-tests-settings.ini"),
            file: super::super::file::File::parse(""),
            opts,
            menu: super::super::menu::Menu::default(),
            manager: None,
            live: false,
            applied: false,
        }
    }

    /// Each of the fifteen old buttons is still reached from the bar: on a place of its own
    /// (zip, close, save) or as an entry of a menu, and no action but the logs' zip is left in a tab's rows.
    /// It walks every place of the bar, so a menu added to [`BAR_MENUS`] is covered too.
    #[test]
    fn every_old_button_is_reached_from_the_bar() {
        let profiles = [("Player 1".to_owned(), true), ("Player 2".to_owned(), false)];
        let order = BarSpot::order(BAR_MENUS.len());
        let mut reached: Vec<Item> = order.iter().filter_map(|&spot| spot_item(spot)).collect();
        for &spot in &order {
            assert_eq!(spot.opens_menu(), spot_item(spot).is_none(), "{spot:?} either acts or opens a menu");
            if spot.opens_menu() {
                assert!(!entries(spot, &profiles).is_empty(), "{spot:?} opens an empty menu");
            }
            for entry in entries(spot, &profiles).into_iter().flatten() {
                reached.push(match entry {
                    Entry::Run(item) => item,
                    Entry::Profile { .. } => Item::SwitchPlayer,
                });
            }
        }
        let old = [
            Item::AddPlayer,
            Item::SwitchPlayer,
            Item::Import,
            Item::Export,
            Item::AutoDetect,
            Item::ResetAll,
            Item::ImportSave,
            Item::ExportSave,
            Item::Restart("look.preload"),
            Item::Restart("look.clear_shaders"),
            Item::ZipLogs,
            Item::Close,
            Item::SaveNow,
            Item::Restart("look.save_restart"),
            Item::SaveQuit,
        ];
        for item in old {
            assert!(reached.contains(&item), "{item:?} is not on the bar");
            assert!(action_key(item).is_some_and(|key| darner_core::i18n::lookup(&format!("{key}.label")).is_some()), "{item:?} has no label");
        }
        // Import and Export controls are on the bar and, on purpose, at the top of Controls too.
        for item in [Item::ImportControls, Item::ExportControls] {
            assert!(reached.contains(&item), "{item:?} is not on the bar");
            assert!(action_key(item).is_some_and(|key| darner_core::i18n::lookup(&format!("{key}.label")).is_some()), "{item:?} has no label");
        }
        let s = state();
        let controls = tabs(&s).into_iter().find(|t| t.name == "look.tab.controls").expect("controls tab");
        assert_eq!(rows(&controls)[..2], [Item::ImportControls, Item::ExportControls], "first on the Controls page");
        for tab in tabs(&s) {
            for item in rows(&tab) {
                // (The zip is a row on purpose: the simple view has no place for it on its bar, and the search finds rows only.)
                assert!(item == Item::ZipLogs || !old.contains(&item), "{item:?} is still a row of {}", tab.name);
            }
        }
        // The Profile menu: every profile, the one playing dotted, then ADD PROFILE.
        let lines: Vec<dmenu::BarLine> = entries(spot_of(BarMenuId::Profile), &profiles).iter().map(entry_line).collect();
        assert!(matches!(&lines[0], dmenu::BarLine::Entry { look: dmenu::EntryLook::Radio(true), label, .. } if label == "Player 1"));
        assert!(matches!(&lines[1], dmenu::BarLine::Entry { look: dmenu::EntryLook::Radio(false), .. }));
        assert_eq!(lines[2], dmenu::BarLine::Divider);
        assert!(matches!(&lines[3], dmenu::BarLine::Entry { look: dmenu::EntryLook::UnderRadios, label, .. } if label.ends_with('\u{2026}')));
        for menu in BAR_MENUS {
            assert!(darner_core::i18n::lookup(menu.label).is_some(), "{} has no text", menu.label);
        }
        for key in ["look.bar.import_save", "look.bar.import_save_hint", "look.bar.export_save", "look.bar.export_save_hint"] {
            assert!(darner_core::i18n::lookup(key).is_some(), "{key} has no text");
        }
    }

    /// Down from the last row reaches the bar (where the old buttons sat), Up from the first
    /// wraps to its save button; Left and Right go along it and stop at its ends; Up and Down
    /// leave it for the list. Enter opens a menu; Up and Down move in it, round its ends and
    /// past its divider.
    #[test]
    fn the_arrows_reach_the_bar_move_along_it_and_through_its_menus() {
        let mut s = state();
        s.menu.look.expert = true;
        s.menu.look.tab = tabs(&s).iter().position(|t| t.name == "look.tab.effects").expect("effects tab");
        let tab = s.menu.look.tab;
        s.menu.look.row = vec![0; tabs(&s).len()];
        let last = rows(&tabs(&s)[tab]).len() - 1;
        s.menu.look.row[tab] = last;
        act_on(&mut s, DOWN);
        assert_eq!(s.menu.look.bar, Some(spot_of(BarMenuId::Profile)), "down from the last row");
        act_on(&mut s, RIGHT);
        assert_eq!(s.menu.look.bar, Some(spot_of(BarMenuId::Settings)));
        for _ in 0..10 {
            act_on(&mut s, RIGHT);
        }
        assert_eq!(s.menu.look.bar, Some(BarSpot::SaveMore), "right stops at the end");
        act_on(&mut s, LEFT);
        assert_eq!(s.menu.look.bar, Some(BarSpot::Save));
        act_on(&mut s, UP);
        assert_eq!((s.menu.look.bar, s.menu.look.row[tab]), (None, last), "up goes back to the last row");
        s.menu.look.row[tab] = 0;
        act_on(&mut s, UP);
        assert_eq!(s.menu.look.shortcut, Some(dmenu::Hit::Expert), "up from the first row reaches the Expert switch");
        act_on(&mut s, UP);
        assert_eq!(s.menu.look.bar, Some(BarSpot::Save), "up from the switch wraps to the bar");
        act_on(&mut s, DOWN);
        assert_eq!((s.menu.look.bar, s.menu.look.row[tab]), (None, 0), "down goes to the first row");

        s.menu.look.bar = Some(spot_of(BarMenuId::Settings));
        act_on(&mut s, CONFIRM);
        assert_eq!(s.menu.look.open, Some((spot_of(BarMenuId::Settings), 0)), "enter opens the menu");
        let mut seen = Vec::new();
        for _ in 0..7 {
            act_on(&mut s, DOWN);
            seen.push(s.menu.look.open.map(|o| o.1));
        }
        assert_eq!(seen, [Some(1), Some(2), Some(3), Some(4), Some(6), Some(0), Some(1)], "down skips the divider and wraps");
        act_on(&mut s, UP);
        act_on(&mut s, UP);
        assert_eq!(s.menu.look.open, Some((spot_of(BarMenuId::Settings), 6)), "up wraps to the last entry");
        act_on(&mut s, LEFT);
        assert_eq!(s.menu.look.open, Some((spot_of(BarMenuId::Settings), 6)), "left and right do not leave an open menu");
    }

    /// Esc (the pad's B) with a bar menu open closes the menu only: the bar keeps the focus
    /// and the settings stay open.
    #[test]
    fn back_with_a_menu_open_closes_only_the_menu() {
        let mut s = state();
        s.menu.look.bar = Some(spot_of(BarMenuId::Settings));
        s.menu.look.open = Some((spot_of(BarMenuId::Settings), 2));
        // `menu::close` clears this: still set means the settings were not closed.
        s.menu.look.editing = true;
        act_on(&mut s, BACK);
        assert_eq!(s.menu.look.open, None, "the menu closed");
        assert_eq!(s.menu.look.bar, Some(spot_of(BarMenuId::Settings)), "the bar keeps the focus");
        assert!(s.menu.look.editing, "the settings stayed open");
    }

    /// A click on a trigger opens its menu and a second closes it; a click off the menu
    /// closes it. CLEAR SHADER CACHE asks for a second press as its button did, and the menu
    /// stays open for it; the profile playing picked only closes the menu.
    #[test]
    fn clicks_open_and_close_the_menus_and_a_restart_asks_twice() {
        let mut s = state();
        click(&mut s, dmenu::Hit::Bar(spot_of(BarMenuId::Settings)));
        assert_eq!(s.menu.look.open, Some((spot_of(BarMenuId::Settings), 0)));
        click(&mut s, dmenu::Hit::Bar(spot_of(BarMenuId::Settings)));
        assert_eq!(s.menu.look.open, None, "a second click closes it");
        click(&mut s, dmenu::Hit::Bar(spot_of(BarMenuId::Settings)));
        click(&mut s, dmenu::Hit::Bar(spot_of(BarMenuId::Shaders)));
        assert_eq!(s.menu.look.open, Some((spot_of(BarMenuId::Shaders), 0)), "one menu open at a time");
        click(&mut s, dmenu::Hit::OffMenu);
        assert_eq!(s.menu.look.open, None, "a click off the menu closes it");

        click(&mut s, dmenu::Hit::Bar(spot_of(BarMenuId::Shaders)));
        click(&mut s, dmenu::Hit::Entry(1));
        assert_eq!(s.menu.note.as_deref(), Some(t("look.clear_shaders.again")), "a first press only asks");
        assert_eq!(s.menu.look.open, Some((spot_of(BarMenuId::Shaders), 1)), "the menu stays for the second press");

        s.menu.look.open = Some((spot_of(BarMenuId::Profile), 0));
        pick(&mut s, Some(Entry::Profile { name: "Player 1".into(), playing: true }), false);
        assert_eq!(s.menu.look.open, None);
    }

    #[test]
    fn untested_tabs() {
        assert_eq!(untested_tab("shadow_soft_shadows"), 1);
        assert_eq!(untested_tab("rt_local_shadows"), 1);
        assert_eq!(untested_tab("water_quality"), 3);
        assert_eq!(untested_tab("texture_distance_hd_models"), 2);
        assert_eq!(untested_tab("object_detail_distance"), 2);
        assert_eq!(untested_tab("lighting_quality"), 0);
    }

    /// QUICK is the first tab, and each of its cards is a copy of a row with a place of its
    /// own in another tab (QUICK is a shortcut, never a row's only home).
    #[test]
    fn quick_cards_move_three_a_line_and_a_taken_card_keeps_left_and_right() {
        // Six cards (two lines), then four list rows: ten rows.
        assert_eq!(card_move(false, RIGHT, 0, 6, 10), Some(1));
        assert_eq!(card_move(false, RIGHT, 2, 6, 10), Some(2), "the end of a line");
        assert_eq!(card_move(false, LEFT, 3, 6, 10), Some(3), "the start of a line");
        assert_eq!(card_move(false, DOWN, 1, 6, 10), Some(4));
        assert_eq!(card_move(false, DOWN, 4, 6, 10), Some(6), "into the list under the cards");
        assert_eq!(card_move(false, UP, 4, 6, 10), Some(1));
        assert_eq!(card_move(false, UP, 1, 6, 10), Some(10), "round to the bar");
        assert_eq!(card_move(false, DOWN, 4, 6, 6), Some(6), "to the bar when no row follows");
        // Five cards: down from the top line's end lands on the last card.
        assert_eq!(card_move(false, DOWN, 2, 5, 9), Some(4));
        // Taken: left and right are the value's (no move), up and down stay put.
        assert_eq!(card_move(true, RIGHT, 1, 6, 10), None);
        assert_eq!(card_move(true, LEFT, 1, 6, 10), None);
        assert_eq!(card_move(true, DOWN, 1, 6, 10), Some(1));
        assert_eq!(card_move(false, CONFIRM, 1, 6, 10), None);
    }

    #[test]
    fn pad_reaches_advisor_and_compact_actions_without_opening_the_full_bar() {
        let mut s = state();
        s.menu.look.pad = true;
        act_on(&mut s, UP);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Optimize));
        act_on(&mut s, CONFIRM);
        assert!(studio::active(&s));
        assert_eq!(view(&s).tab, 1);
        act_on(&mut s, BACK);
        let last = rows(&tabs(&s)[0]).len() - 1;
        s.menu.look.row[0] = last;
        act_on(&mut s, DOWN);
        assert!(view(&s).compact);
        assert!(s.menu.look.bar.is_none());
        act_on(&mut s, CONFIRM);
        assert!(studio::active(&s));
        assert_eq!(view(&s).tab, 0);
        act_on(&mut s, BACK);
        act_on(&mut s, DOWN);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::More));
        // Save data is in the simple footer too, left of More.
        act_on(&mut s, LEFT);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(save_data_spot())));
        act_on(&mut s, RIGHT);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::More));
        act_on(&mut s, RIGHT);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(BarSpot::Close)));
        act_on(&mut s, RIGHT);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(BarSpot::Save)));
        assert!(view(&s).compact);
        let root = std::env::temp_dir().join(format!("darner-pad-save-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        s.path = root.join("settings.ini");
        act_on(&mut s, CONFIRM);
        assert!(s.path.is_file());
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(BarSpot::Save)));
        let _ = std::fs::remove_file(&s.path);
        let _ = std::fs::remove_file(root.join("menu_style.ini"));
        let _ = std::fs::remove_dir(root);
        act_on(&mut s, DOWN);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Optimize));
        act_on(&mut s, UP);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Expert));
        act_on(&mut s, UP);
        act_on(&mut s, LEFT);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(BarSpot::Close)));
        act_on(&mut s, CONFIRM);
        assert!(s.menu.look.shortcut.is_none());
        assert!(s.menu.look.bar.is_none());
    }

    #[test]
    fn advisor_preview_and_back_leave_the_configuration_alone() {
        let mut s=state();
        let before=s.opts.iter().map(|o|o.wanted).collect::<Vec<_>>();
        click(&mut s,dmenu::Hit::Optimize);
        let v=view(&s);
        assert!(v.help_title.contains("30 FPS"));
        assert!(v.options.iter().any(|(line,_)|line.contains("30")));
        // Run benchmark opens the plan; Back goes back to the advisor, Back again leaves.
        act_on(&mut s,CONFIRM);
        assert!(studio::active(&s));
        act_on(&mut s,BACK);
        assert!(studio::active(&s));
        act_on(&mut s,BACK);
        assert!(!studio::active(&s));
        assert_eq!(before,s.opts.iter().map(|o|o.wanted).collect::<Vec<_>>());
        click(&mut s,dmenu::Hit::More);
        act_on(&mut s,NEXT_PAGE);
        act_on(&mut s,NEXT_PAGE);
        assert_eq!(view(&s).tab,2);
        act_on(&mut s,BACK);
    }

    #[test]
    fn optimization_suggests_a_tier_without_forcing_4k() {
        assert_eq!(suggested_tier(1440, 4 << 30), "low");
        assert_eq!(suggested_tier(1080, 16 << 30), "medium");
        assert_eq!(suggested_tier(1440, 10 << 30), "high");
        assert_eq!(suggested_tier(2160, 16 << 30), "veryhigh");
    }

    /// A pad reaches the Expert switch from the head of every tab's list, in Expert too.
    #[test]
    fn pad_reaches_the_expert_switch_from_every_tab() {
        let mut s = state();
        s.menu.look.pad = true;
        s.menu.look.expert = true;
        let n = tabs(&s).len();
        for tab in 0..n {
            s.menu.look.tab = tab;
            s.menu.look.shortcut = None;
            s.menu.look.bar = None;
            s.menu.look.open = None;
            if let Some(r) = s.menu.look.row.get_mut(tab) {
                *r = 0;
            }
            for _ in 0..3 {
                if view(&s).shortcut == Some(dmenu::Hit::Expert) {
                    break;
                }
                act_on(&mut s, UP);
            }
            assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Expert), "tab {tab} ({})", tabs(&s)[tab].name);
        }
    }

    /// With a pad in hand Controls leaves out the keyboard's and mouse's sections.
    #[test]
    fn a_pad_hides_the_keyboard_and_mouse_sections() {
        let mut s = state();
        s.menu.look.expert = true;
        // Input mode set in memory only: the tests' settings file is shared.
        let mode = |s: &mut State, to: Option<&str>| {
            let mut v = menu::values(s);
            match to {
                Some(to) => v.insert("controls".to_owned(), to.to_owned()),
                None => v.remove("controls"),
            };
            s.menu.values = Some(v);
        };
        mode(&mut s, None);
        let has = |s: &State, title: &str| tabs(s).iter().any(|t| t.name == "look.tab.controls" && t.sections.iter().any(|x| x.title == title));
        s.menu.look.pad = false;
        assert!(has(&s, BINDINGS));
        s.menu.look.pad = true;
        assert!(!has(&s, BINDINGS));
        assert!(!has(&s, "look.section.mouse"));
        assert!(has(&s, PAD_BINDINGS));
        // Input mode decides over the last press.
        mode(&mut s, Some("mnk"));
        assert!(has(&s, BINDINGS));
        assert!(!has(&s, PAD_BINDINGS));
        assert!(!has(&s, "look.section.vibration"));
        mode(&mut s, Some("pad"));
        s.menu.look.pad = false;
        assert!(!has(&s, BINDINGS));
        assert!(has(&s, PAD_BINDINGS));
    }

    /// A pad's View tap flips Expert mode and back.
    #[test]
    fn view_tap_flips_expert() {
        let mut s = state();
        s.menu.look.pad = true;
        let was = view(&s).expert;
        toggle_expert(&mut s);
        assert_eq!(view(&s).expert, !was);
        toggle_expert(&mut s);
        assert_eq!(view(&s).expert, was);
    }

    #[test]
    fn pad_reaches_the_expert_switch_and_back() {
        let mut s = state();
        s.menu.look.pad = true;
        act_on(&mut s, UP);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Optimize));
        act_on(&mut s, UP);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Expert));
        act_on(&mut s, CONFIRM);
        assert!(view(&s).expert);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Expert));
        // In Expert, up from the list's head reaches the switch again.
        act_on(&mut s, DOWN);
        if s.menu.look.shortcut == Some(dmenu::Hit::Optimize) {
            act_on(&mut s, DOWN);
        }
        assert_eq!(s.menu.look.shortcut, None);
        for _ in 0..2 {
            if s.menu.look.shortcut != Some(dmenu::Hit::Expert) {
                act_on(&mut s, UP);
            }
        }
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Expert));
        act_on(&mut s, CONFIRM);
        assert!(!view(&s).expert);
        act_on(&mut s, UP);
        assert!(s.menu.look.shortcut.is_some() || s.menu.look.bar.is_some());
    }

    #[test]
    fn footer_opens_profile_and_save_menus_and_gives_the_focus_back() {
        let mut s = state();
        s.menu.look.pad = true;
        s.menu.look.shortcut = Some(dmenu::Hit::More);
        act_on(&mut s, LEFT);
        // Save data opens its menu (import, export) over the simple footer too.
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(save_data_spot())));
        act_on(&mut s, CONFIRM);
        assert!(s.menu.look.open.is_some_and(|(from, _)| from == save_data_spot()));
        assert!(entries_of(save_data_spot()).contains(&Some(Entry::Run(Item::ImportSave))));
        assert!(view(&s).compact);
        act_on(&mut s, BACK);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(save_data_spot())));
        act_on(&mut s, LEFT);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(profile_spot())));
        act_on(&mut s, CONFIRM);
        assert!(s.menu.look.open.is_some_and(|(from, _)| from == profile_spot()));
        assert!(view(&s).compact);
        act_on(&mut s, BACK);
        assert!(s.menu.look.open.is_none() && s.menu.look.bar.is_none());
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(profile_spot())));
        for _ in 0..5 {
            act_on(&mut s, RIGHT);
        }
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(BarSpot::SaveMore)));
        act_on(&mut s, CONFIRM);
        let list = entries_of(BarSpot::SaveMore);
        assert!(list.contains(&Some(Entry::Run(Item::SaveQuit))));
        assert!(list.contains(&Some(Entry::Run(Item::Restart("look.save_restart")))));
        assert!(view(&s).compact);
        act_on(&mut s, BACK);
        assert_eq!(view(&s).shortcut, Some(dmenu::Hit::Bar(BarSpot::SaveMore)));
        assert!(!s.menu.look.footer_menu);
    }

    /// The way back to the console's program is on a page without Expert mode and without a search.
    #[test]
    fn how_the_title_starts_is_shown_without_expert() {
        let mut s = state();
        s.menu.look.expert = false;
        let shown = tabs(&s).iter().filter(|t| t.name == "look.tab.advanced").flat_map(rows).any(
            |i| matches!(i, Item::Start(n) if super::super::extra::STARTS[n].key == "engine"),
        );
        assert!(shown);
    }

    #[test]
    fn simple_and_expert_share_settings_and_search() {
        let mut s = state();
        let simple = tabs(&s);
        assert_eq!(simple[0].name, QUICK);
        assert!(rows(&simple[0]).contains(&Item::Neural("enabled")));
        assert!(!simple.iter().any(|p| p.name == "look.tab.effects"));
        click(&mut s, dmenu::Hit::Expert);
        let full = tabs(&s);
        assert!(full.iter().any(|p| p.name == "look.tab.effects"));
        assert!(full.iter().flat_map(rows).count()>simple.iter().flat_map(rows).count());
        // The zip of the logs is asked of everybody with a problem: a row in both views, and found.
        for view in [&simple, &full] {
            assert!(view.iter().flat_map(rows).any(|i| i == Item::ZipLogs));
        }
        s.menu.look.search = Some("zip logs".into());
        assert!(tabs(&s).iter().find(|p| p.name == SEARCH).is_some_and(|p| rows(p).contains(&Item::ZipLogs)));
        s.menu.look.search = None;
        click(&mut s,dmenu::Hit::Expert);
        click(&mut s,dmenu::Hit::Search);
        let visible: Vec<_> = tabs(&s).iter().flat_map(rows).collect();
        // QUICK left out: its "changed this session" rows come from a list
        // every test that changes a row adds to (`RECENT`, six at most), so
        // another test running beside this one changes them between the reads.
        for item in full.iter().filter(|t| t.name != QUICK).flat_map(rows) {
            assert!(visible.contains(&item), "{item:?}");
        }
        click(&mut s, dmenu::Hit::Search);
        assert!(s.menu.look.search.is_some());
        click(&mut s, dmenu::Hit::Expert);
        assert_eq!(s.menu.look.tab, 0);
        assert!(s.menu.look.search.is_none());
    }

    #[test]
    fn the_search_takes_the_words_of_one_language_at_a_time() {
        let words = |s: &str| -> Vec<String> { s.split_whitespace().map(str::to_lowercase).collect() };
        let name = || "Shadow Quality Picture".to_owned();
        assert!(named(&words("shadow pict"), name));
        assert!(!named(&words("shadow water"), name));
        assert!(!named(&[], name));
        // Digits, a space and the minus are the same in every layout.
        assert_eq!(search_letter(0x34), Some('4'));
        assert_eq!(search_letter(0x65), Some('5'));
        assert_eq!(search_letter(0x20), Some(' '));
        assert_eq!(search_letter(0x70), None);
    }

    #[test]
    fn quick_is_first_and_its_cards_live_in_other_tabs() {
        let (name, sections) = LAYOUT[0];
        assert_eq!(name, QUICK);
        let elsewhere: Vec<&str> = LAYOUT[1..].iter().flat_map(|(_, s)| s.iter()).flat_map(|(_, k)| k.iter().copied()).collect();
        for key in sections.iter().flat_map(|(_, k)| k.iter()) {
            assert!(elsewhere.contains(key), "{key} only on QUICK");
        }
        for key in [QUICK, SEARCH, "look.section.quick", "look.section.recent", "look.section.rt_shadows", "look.search.hint", "look.search.found", "look.waiting.title", "look.live.memory", "look.tag.same_key"] {
            assert!(darner_core::i18n::lookup(key).is_some(), "{key} has no text");
        }
    }

    /// The NOW card's line shows what the corner panel shows: with frame
    /// generation its FG figure too, and without it no FG part.
    #[test]
    fn the_now_card_line_has_the_panels_fg_figure() {
        use darner_gpu::overlay::display::Rates;
        let busy = Some(97.0);
        let on = live_line(Some(Rates { fps: 40.7, generated: Some(80.6) }), busy);
        assert_eq!(on, "fps · FG 81 · card 97% busy");
        let off = live_line(Some(Rates { fps: 40.7, generated: None }), busy);
        assert_eq!(off, "fps · card 97% busy");
    }

    /// Darner's Advanced tab is the layout's last, after Tools, and every row
    /// of it is a start option with its label and description.
    #[test]
    fn the_advanced_tab_is_last_and_its_rows_are_start_options() {
        let (name, sections) = LAYOUT.last().expect("tabs");
        assert_eq!(*name, "look.tab.advanced");
        assert_eq!(LAYOUT[LAYOUT.len() - 2].0, "look.tab.tools");
        let keys: Vec<&str> = sections.iter().flat_map(|(_, keys)| keys.iter().copied()).collect();
        assert_eq!(keys.len(), super::super::advanced::WAITING.len() + super::super::advanced::WORKING.len());
        for k in keys {
            let key = k.strip_prefix('+').expect("a start option");
            assert!(super::super::extra::start(key).is_some(), "{key}");
            for part in ["label", "about"] {
                let id = format!("look.start.{key}.{part}");
                assert!(darner_core::i18n::lookup(&id).is_some(), "{id}");
            }
        }
    }

    #[test]
    fn controls_tab_includes_keyboard_driving_toggle() {
        let controls = LAYOUT
            .iter()
            .find(|(tab, _)| *tab == "look.tab.controls")
            .expect("controls tab");
        assert!(
            controls
                .1
                .iter()
                .any(|(_, items)| items.contains(&"*keyboard_driving"))
        );
    }

    #[test]
    fn controls_tab_has_every_darner_controls_row() {
        let controls = LAYOUT.iter().find(|(tab, _)| *tab == "look.tab.controls").expect("controls tab");
        let keys: Vec<&str> = controls.1.iter().flat_map(|(_, items)| items.iter().copied()).collect();
        for key in [
            "+controls",
            "*mnk",
            "+game_keyboard",
            "+mouse_capture",
            "+english_keyboard",
            "+native_mouse",
            "+invert_y",
            "+wheel_invert",
            "+mouse_linear_look",
            "+map_drag_invert",
            "+map_key_speed",
            "+menu_mouse",
            "+bindings_only",
            "+wheel_sensitivity",
            "+wheel_hold",
            "+map_drag_sensitivity",
            "+vehicle_auto_center",
            "+prompts",
            "+dualsense",
            "+ds_triggers",
            "+ds_trigger_strength",
            "+ds_trigger_strength_left",
            "+ds_trigger_strength_right",
            "+ds_haptics",
            "+generic_pads",
            "+hid_pads",
        ] {
            assert!(keys.contains(&key), "{key} not in the Controls tab");
            if let Some(start) = key.strip_prefix('+') {
                assert!(super::super::extra::start(start).is_some(), "{start} is no start option");
            }
        }
        assert!(controls.1.iter().any(|(title, _)| *title == BINDINGS));
    }

    #[test]
    fn the_trainer_tab_has_every_option_once_with_its_texts() {
        let sections = super::super::trainer::sections();
        let all: Vec<usize> = sections.iter().flat_map(|(_, items)| items.iter().copied()).collect();
        // Every option but those a merged row lists in its place.
        assert_eq!(all, (0..crate::trainer::ACTIONS.len()).filter(|&i| !crate::trainer::in_group(i)).collect::<Vec<_>>());
        for (title, items) in &sections {
            assert!(darner_core::i18n::lookup(title).is_some(), "{title} has no text");
            assert!(!items.is_empty() || *title == "trainer.section.spawn", "{title} is empty");
        }
        assert!(darner_core::i18n::lookup(TRAINER).is_some());
        for d in crate::trainer::ACTIONS {
            for part in ["label", "about"] {
                let key = format!("trainer.{}.{part}", d.key);
                assert!(darner_core::i18n::lookup(&key).is_some(), "{key} has no text");
            }
        }
    }

    #[test]
    fn the_trainer_tab_is_cards_and_a_page_per_section() {
        let _one = super::super::STATE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let was = super::super::trainer::page();
        let n = crate::trainer::Section::ALL.len();
        super::super::trainer::set_page(None);
        let cards = trainer_rows();
        assert_eq!(cards[..=n], (0..=n).map(Item::TrainerFold).collect::<Vec<_>>()[..], "a card per section, then Bound hotkeys");
        assert_eq!(cards[n + 1], Item::TrainerTempt, "Don't tempt me under the cards");
        assert_eq!(trainer_cards(), n + 1);
        super::super::trainer::set_page(Some(n));
        assert_eq!(trainer_rows(), cards, "without a hotkey there is no page of them, and the tab keeps its cards");
        super::super::trainer::set_page(Some(0));
        let player = super::super::trainer::sections()[0].1.clone();
        assert_eq!(trainer_rows(), player.iter().map(|&i| Item::Trainer(i)).collect::<Vec<_>>());
        assert_eq!(trainer_cards(), 0);
        let spawn = crate::trainer::Section::ALL.iter().position(|&x| x == crate::trainer::Section::Spawn).unwrap();
        super::super::trainer::set_page(Some(spawn));
        let classes = trainer_rows();
        assert_eq!(classes.len(), crate::trainer::VEHICLE_CLASSES.len());
        assert!(classes.iter().all(|i| matches!(i, Item::TrainerVehicle(_))));
        super::super::trainer::set_page(was);
        for c in crate::trainer::VEHICLE_CLASSES {
            let key = format!("trainer.vehicles.{}", c.key);
            assert!(darner_core::i18n::lookup(&key).is_some(), "{key} has no text");
            assert!(!c.vehicles.is_empty());
        }
        for key in [
            TRAINER_OPTIONS, "trainer.fold.about", "trainer.fold.value", "trainer.fold.bound_value", "trainer.fold.vehicles",
            "trainer.section.bound", "look.foot.set_hotkey", "trainer.tempt.label", "trainer.tempt.about", "trainer.tempt.ask_title",
            "trainer.tempt.ask_text", "trainer.vehicles.how", "trainer.vehicles.about",
        ] {
            assert!(darner_core::i18n::lookup(key).is_some(), "{key} has no text");
        }
    }

    #[test]
    fn set_hotkey_reads_a_combination_from_the_pad_or_the_keys() {
        let b = |n: &str| bindings::button_index(n).unwrap();
        let bit = |n: &str| bindings::BUTTONS[b(n)].bit;
        let (a, circle, view, x) = (bit("a"), bit("b"), bit("view"), bit("x"));
        let (create, paddle, touchpad) = (bit("create"), bit("paddle_r1"), bit("touchpad"));
        let pad = |modifier: Option<usize>, button: &str| Asked::Set(Hotkey::Pad(bindings::Combo { modifier, button: b(button) }));
        // Create held, then Square.
        assert_eq!(capture_step(create | x, create, &[], &[]), pad(Some(0), "x"));
        // View held, then B (the Xbox way).
        assert_eq!(capture_step(view | circle, view, &[], &[]), pad(Some(1), "b"));
        // Both at once: no modifier was held first, so a lone A, which needs one.
        assert_eq!(capture_step(create | a, 0, &[], &[]), Asked::NeedsModifier);
        // A modifier alone waits for the button.
        assert_eq!(capture_step(create, 0, &[], &[]), Asked::Nothing);
        // Lone: Circle cancels, Square clears, a paddle binds, Cross needs a modifier.
        assert_eq!(capture_step(circle, 0, &[], &[]), Asked::Cancel);
        assert_eq!(capture_step(x, 0, &[], &[]), Asked::Clear);
        assert_eq!(capture_step(paddle, 0, &[], &[]), pad(None, "paddle_r1"));
        assert_eq!(capture_step(a, 0, &[], &[]), Asked::NeedsModifier);
        // The touchpad's click (it gives View too) with Create: read as Create + touchpad (refused later).
        assert_eq!(capture_step(create | touchpad | view, create, &[], &[]), pad(Some(0), "touchpad"));
        // Keys: Ctrl + H, Esc, Delete; a modifier alone waits.
        assert_eq!(capture_step(0, 0, &[0xA2, 0x48], &[0xA2]), Asked::Set(Hotkey::Key(0x48 | crate::trainer::CTRL)));
        assert_eq!(capture_step(0, 0, &[0x1B], &[]), Asked::Cancel);
        assert_eq!(capture_step(0, 0, &[0x2E], &[]), Asked::Clear);
        assert_eq!(capture_step(0, 0, &[0xA0], &[]), Asked::Nothing);
        // A key held from before is no press.
        assert_eq!(capture_step(0, 0, &[0x48], &[0x48]), Asked::Nothing);
    }

    /// Back from a section's page with the focus on the bar closed the settings, which opened on that page again; and the tab
    /// itself, clicked, did nothing.
    #[test]
    fn a_trainer_page_is_left_from_the_bar_and_by_its_tab() {
        let _one = super::super::STATE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let was = super::super::trainer::page();
        let mut s = state();
        let tab = tabs(&s).iter().position(|t| t.name == TRAINER).expect("the Trainer tab");
        s.menu.look.tab = tab;
        super::super::trainer::set_page(Some(2));
        s.menu.look.bar = Some(BarSpot::Save);
        act_on(&mut s, BACK);
        assert_eq!((super::super::trainer::page(), s.menu.look.bar, s.menu.look.row[tab]), (None, None, 2), "on its card");
        super::super::trainer::set_page(Some(1));
        click(&mut s, dmenu::Hit::Tab(tab));
        assert_eq!((super::super::trainer::page(), s.menu.look.tab), (None, tab));
        super::super::trainer::set_page(Some(1));
        s.menu.look.tab = 0;
        click(&mut s, dmenu::Hit::Tab(tab));
        assert_eq!((super::super::trainer::page(), s.menu.look.tab), (Some(1), tab), "from another tab: where it was");
        super::super::trainer::set_page(was);
    }

    #[test]
    fn set_hotkey_refuses_darners_own_and_names_who_has_one() {
        let _one = super::super::STATE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let b = |n: &str| bindings::button_index(n).unwrap();
        let heal = crate::trainer::action_index("heal").unwrap();
        let flip = crate::trainer::action_index("flip").unwrap();
        let combo = |m: usize, n: &str| Hotkey::Pad(bindings::Combo { modifier: Some(m), button: b(n) });
        assert!(hotkey_owner(combo(0, "menu"), heal).is_err(), "Create + Options is the F1 menu");
        assert!(hotkey_owner(combo(0, "touchpad"), heal).is_err(), "Create + touchpad is first / third person");
        assert!(hotkey_owner(combo(1, "menu"), heal).is_err(), "View + Menu is the F1 menu");
        assert!(hotkey_owner(Hotkey::Key(0x70), heal).is_err(), "F1");
        assert_eq!(hotkey_owner(Hotkey::Key(0x70 | crate::trainer::CTRL), heal), Ok(None), "Ctrl + F1 is free");
        // A combination saved by the old Create list keeps working and shows on its row.
        bindings::load([("bind_create_x", "trainer:heal"), ("bind_view_a", "menu")]);
        assert_eq!(hotkey_shown(heal, true), "CREATE + SQUARE");
        assert_eq!(hotkey_shown(heal, false), "CREATE + X");
        assert_eq!(hotkey_owner(combo(0, "x"), flip), Ok(Some(super::super::trainer::label(heal))));
        assert_eq!(hotkey_owner(combo(0, "x"), heal), Ok(None), "its own");
        assert_eq!(hotkey_owner(combo(1, "a"), flip), Ok(Some(pad_action_name(Action::Menu))));
        bindings::load(std::iter::empty());
    }

    #[test]
    fn a_hotkey_set_moves_to_its_new_option_and_is_saved() {
        let _one = super::super::STATE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("darner-hotkey-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut s = state();
        s.path = dir.join("settings.ini");
        s.file = super::super::file::File::parse("[controller]\nbind_create_x = trainer:heal\n");
        bindings::load([("bind_create_x", "trainer:heal")]);
        let b = |n: &str| bindings::button_index(n).unwrap();
        let heal = crate::trainer::action_index("heal").unwrap();
        let flip = crate::trainer::action_index("flip").unwrap();
        let create_x = bindings::Combo { modifier: Some(0), button: b("x") };
        let view_y = bindings::Combo { modifier: Some(1), button: b("y") };
        // Flip takes Create + Square from heal; then View + Triangle replaces flip's.
        bind_hotkey(&mut s, flip, Hotkey::Pad(create_x));
        assert_eq!(bindings::combos_of(Action::Trainer(heal)), vec![]);
        assert_eq!(bindings::combos_of(Action::Trainer(flip)), vec![create_x]);
        bind_hotkey(&mut s, flip, Hotkey::Pad(view_y));
        assert_eq!(bindings::combos_of(Action::Trainer(flip)), vec![view_y]);
        let text = std::fs::read_to_string(&s.path).unwrap_or_default();
        // A key combination is kept in trainer.ini, beside it.
        bind_hotkey(&mut s, heal, Hotkey::Key(0x48 | crate::trainer::CTRL));
        let shown = hotkey_shown(heal, true);
        let ini = std::fs::read_to_string(dir.join("trainer.ini")).unwrap_or_default();
        // Back to how it was, for the other tests.
        crate::trainer::set_key(heal, 0);
        bindings::load(std::iter::empty());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text.contains("bind_create_x = default"), "{text}");
        assert!(text.contains("bind_view_y = trainer:flip"), "{text}");
        assert_eq!(shown, "CTRL+H");
        assert!(ini.contains("heal = Ctrl+H"), "{ini}");
    }

    #[test]
    fn key_bindings_list_every_control_with_a_label_in_every_language() {
        let mut tabs = vec![Tab { name: "look.tab.controls", sections: vec![Section { title: BINDINGS, items: Vec::new() }] }];
        fill_bindings(&mut tabs, mouse::Profile::Classic);
        let items = &tabs[0].sections[0].items;
        // The trainer's keys are set on its own tab (Set hotkey), not here.
        assert_eq!(items.len(), mouse::CONTROLS.len() + 3);
        assert_eq!(items[0], Item::Profile);
        assert_eq!(items[1], Item::KeybindPresets);
        assert_eq!(items[items.len() - 1], Item::ResetControls);
        let controls = &items[2..=mouse::CONTROLS.len() + 1];
        assert!(controls.iter().enumerate().all(|(i, item)| *item == Item::Bind(i)));
        for control in mouse::CONTROLS {
            let key = format!("look.bind.{}", control.key);
            assert!(darner_core::i18n::lookup(&key).is_some(), "{key} has no text");
        }
        for key in ["label", "value", "about", "title", "save_current", "load", "share", "delete"] {
            let key = format!("look.keybinds.{key}");
            assert!(darner_core::i18n::lookup(&key).is_some(), "{key} has no text");
        }
    }

    #[test]
    fn controller_bindings_list_find_then_every_button_and_every_text_is_there() {
        let mut tabs = vec![Tab { name: "look.tab.controls", sections: vec![Section { title: PAD_BINDINGS, items: Vec::new() }] }];
        fill_pad_bindings(&mut tabs);
        let items = &tabs[0].sections[0].items;
        assert_eq!(items[0], Item::PadFind);
        assert!(items[1..].iter().enumerate().all(|(i, item)| *item == Item::PadBind(i)));
        assert_eq!(items.len(), bindings::BUTTONS.len() + 1);
        assert!(darner_core::i18n::lookup("look.padbind.action.trainer").is_some());
        assert!(LAYOUT.iter().any(|(tab, sections)| *tab == "look.tab.controls" && sections.iter().any(|(t, _)| *t == PAD_BINDINGS)));
        for b in bindings::BUTTONS {
            let key = format!("look.padbind.button.{}", b.key);
            assert!(darner_core::i18n::lookup(&key).is_some(), "{key} has no text");
        }
        for key in ["default", "none", "menu", "stats_panel", "first_person", "macro", "pad"] {
            let key = format!("look.padbind.action.{key}");
            assert!(darner_core::i18n::lookup(&key).is_some(), "{key} has no text");
        }
        // Every action has a name of its own.
        let names: Vec<String> = bindings::ACTIONS.iter().map(|&a| pad_action_name(a)).collect();
        assert!(names.iter().enumerate().all(|(i, n)| !n.is_empty() && !names[..i].contains(n)), "{names:?}");
    }

    #[test]
    fn a_controller_binding_chosen_in_f1_is_kept_under_controller_in_the_file() {
        let _one = super::super::STATE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = state();
        s.path = std::env::temp_dir().join(format!("darner-padbind-{}.ini", std::process::id()));
        s.file = super::super::file::File::parse("[picture]\nresolution = default\n");
        let i = bindings::button_index("paddle_r1").unwrap();
        let was = bindings::binding(i);
        let menu = bindings::ACTIONS.iter().position(|&a| a == Action::Menu).unwrap();
        set_to(&mut s, Item::PadBind(i), menu);
        let now = bindings::binding(i);
        let text = std::fs::read_to_string(&s.path).unwrap_or_default();
        // Back to how it was, for the other tests.
        bindings::set_binding(i, was);
        let _ = std::fs::remove_file(&s.path);
        assert_eq!(now, Action::Menu);
        assert_eq!(text, "[picture]\nresolution = default\n\n[controller]\nbind_paddle_r1 = menu\n");
        assert_eq!(values_of(&s, &Item::PadBind(i)).map(|(n, _)| n), Some(bindings::ACTIONS.len()));
    }

    fn sample(ask_reset: bool) -> View {
        let row = |label: &str, control| Line::Row {
            label: label.into(),
            value: "b".into(),
            values: vec!["a".into(), "b".into()],
            control,
            dim: false,
            pending: true,
        };
        View {
            hover_tab: None,
            top: None,
            chinese: false,
            title: "DARNER SETTINGS".into(),
            tabs: (0..7).map(|i| format!("TAB NUMBER {i}")).collect(),
            tab: 5,
            lines: vec![Line::Heading("H".into()), row("one", Control::Choice), row("two", Control::Switch(true))],
            picked: 1,
            help_title: "T".into(),
            help_text: "some help text that wraps".into(),
            options: vec![("a".into(), true), ("b".into(), false)],
            choosing: None,
            notes: vec!["note\tplain".into()],
            foot_note: Some("pending".into()),
            pad: false,
            playstation: false,
            editing: false,
            ask_reset,
            see: 20,
            dock: false,
            dock_right: false,
            text: 1.0,
            words: Words {
                buttons: [('Y', "RESET ALL"), ('X', "RESET"), ('T', "TAB"), ('A', "SELECT"), ('B', "BACK")].map(|(k, w)| (w.to_owned(), k)),
                reset_title: "RESET?".into(),
                reset_text: "text".into(),
                yes: "YES".into(),
                no: "NO".into(),
            },
            tags: Vec::new(),
            kinds: Vec::new(),
            shortcut:None,phase:3,preview:false,scale:100,graph:Vec::new(),compact:false,
            expert: false,
            presets: None,
            quick: 0,
            search: None,
            live: None,
            waiting: None,
            bar: None,
            text_box: None,
        }
    }

    #[test]
    fn paints() {
        for ask in [false, true] {
            let (w, h, px) = paint(&sample(ask), 1280, 720).expect("painted");
            assert_eq!(px.len(), (w * h) as usize);
            assert!(px.iter().any(|p| p[3] == 255));
        }
        // The ground is see-through (20 %), the text is not.
        let (_, _, px) = paint(&sample(false), 1280, 720).unwrap();
        assert!(px.iter().any(|p| p[3] == 204) && px.iter().any(|p| p[3] == 255));
    }

    /// A picture of the look in `DARNER_MENU_SHOT` (a .ppm file), to compare with Darner's.
    #[test]
    #[ignore = "writes a picture; run with DARNER_MENU_SHOT"]
    fn look_picture() {
        let Some(path) = std::env::var_os("DARNER_MENU_SHOT") else { return };
        let mut s=state();
        s.menu.look.studio.phase=3;
        if std::env::var_os("DARNER_ADVISOR_SHOT").is_some(){studio::launch(&mut s,true);}
        let (w, h, px) = paint(&view(&s), 2560, 1440).unwrap();
        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
        for p in px {
            ppm.extend_from_slice(&p[..3]);
        }
        std::fs::write(path, ppm).unwrap();
    }

    /// The reviewer's case on #1038: a click on a tab and a second one in the same menu frame,
    /// on a spot that is a row of the old tab and empty on the new one. Only the tab is taken;
    /// tested against the old tab's places, the second click would step a setting of the new
    /// tab. A click that lands on nothing does not use up the frame's one click.
    #[test]
    fn a_menu_frame_takes_one_click_so_a_second_one_cannot_hit_the_old_tab() {
        let places = |((x, y), _): mouse::MenuClick| match (x, y) {
            (260, 120) => Some(dmenu::Hit::Tab(1)),
            (384, 168) => Some(dmenu::Hit::Row { row: 2, back: false, tag: false }),
            _ => None,
        };
        let size = (1280, 720);
        assert_eq!(first_hit(vec![((260, 120), size), ((384, 168), size)], places), Some(dmenu::Hit::Tab(1)));
        assert_eq!(first_hit(vec![((5, 5), size), ((384, 168), size)], places), Some(dmenu::Hit::Row { row: 2, back: false, tag: false }));
        assert_eq!(first_hit(vec![], places), None);
    }
}
