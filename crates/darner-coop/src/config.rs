//! Extracted from Menyoo DX12 v4.3.2 `src/config.rs` by joeplenty (MIT): the items its
//! multiplayer reaches, unchanged. See NOTICE.md and LICENSE-MIT.
#![allow(dead_code, unused_imports, unused_variables, unused_mut, clippy::all)]

//! Menyoo PC themes, typography presets, RGBA colors, and `menyooStuff/menyooConfig.ini`
//! persistence (matching MAFINS's original MenyooSP `Settings.cpp` & `MenuConfig.cpp`).
//!
//! Includes all 12 official MAFINS themes plus 4 GTA / DirectX 12 revamp themes.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Lock-free atomic flag read by `lib.rs` / `proxy/src/lib.rs` input hooks to block ALL game
/// keyboard, mouse & controller input while Menyoo is open (`default = true`, persisted in `menyooConfig.ini`).
pub static BLOCK_ALL_GAME_INPUT_WHILE_OPEN: AtomicBool = AtomicBool::new(true);

/// Lock-free toggle letting controller triggers & thumbsticks pass through to the game while the
/// Menyoo menu is open (`default = false`, persisted under `[controls]`).
pub static CONTROLLER_PASSTHROUGH_WHILE_OPEN: AtomicBool = AtomicBool::new(false);

/// Lock-free master switch disabling all closed-menu controller shortcut chords (`default = false`,
/// persisted under `[controls]`) while keeping controller menu navigation and open combo working.
pub static DISABLE_PAD_SHORTCUTS: AtomicBool = AtomicBool::new(false);

/// `#63`: Auto-claim newly spawned vehicles as Personal Vehicle (`default = false`).
pub static AUTO_CLAIM_SPAWNED_VEHICLE: AtomicBool = AtomicBool::new(false);

/// `v4.1.5`: Sanitizes `custom_font_path` from `menyooConfig.ini` or the in-game text prompt:
/// trims outer whitespace, strips matching surrounding quotes, strips NUL/control chars,
/// and caps length safely to `<= 512` UTF-8 bytes.
pub fn sanitize_custom_font_path(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s = s[1..s.len() - 1].trim();
    }
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_control() {
            continue;
        }
        if out.len() + ch.len_utf8() > 512 {
            break;
        }
        out.push(ch);
    }
    out.trim().to_owned()
}

/// `v4.2.0`: Sanitizes `custom_header_path` from `menyooConfig.ini` or the in-game text prompt:
/// trims outer whitespace, strips matching surrounding quotes, strips NUL/control chars,
/// and caps length safely to `<= 512` UTF-8 bytes.
pub fn sanitize_custom_header_path(raw: &str) -> String {
    sanitize_custom_font_path(raw)
}

/// `v4.1.4`: Sanitizes an optional reusable Co-Op room password / static lobby secret
/// (strips control chars, trims outer whitespace, caps safely to `<= 24` UTF-8 bytes).
pub fn sanitize_coop_room_password(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_control() {
            continue;
        }
        if out.len() + ch.len_utf8() > 24 {
            break;
        }
        out.push(ch);
    }
    out
}

/// `#54` / `v4.1.0` (`#1376`): Maximum configurable Co-Op synced NPC / Vehicle cap (`0..=64`).
pub const COOP_SYNC_CAP_MAX: u8 = 64;

/// `#54` / `v4.1.0`: Configurable Co-Op synced NPC cap (`0..=64`, default `12`).
pub static COOP_NPC_SYNC_CAP: AtomicU32 = AtomicU32::new(12);

/// `v4.1.0` (`#1376`): Configurable Co-Op synced world vehicle cap (`0..=64`, default `16`).
pub static COOP_VEH_SYNC_CAP: AtomicU32 = AtomicU32::new(16);

/// Wave 2 (`v3.4.4`, Discord `@debug3365`): Pin Karma / Temperament to a specific chosen score
/// continuously without forcing the game's native Irredeemable lock (`default = false`).
pub static KARMA_PIN_ENABLED: AtomicBool = AtomicBool::new(false);

pub static KARMA_PIN_SCORE_BITS: AtomicU32 = AtomicU32::new(0);

/// Stage 2 (`GH #86`): Auto-pause Custom 3rd-Person Camera on Aim, Scope, ATM & Phone (`default = true`)
/// and persisted Third-Person vertical FOV override (`0.0 = Default`, `20.0..=115.0 deg`).
pub static TP_CAM_AUTO_PAUSE_AIM_SCOPE: AtomicBool = AtomicBool::new(true);

pub static THIRD_PERSON_FOV_BITS: AtomicU32 = AtomicU32::new(0);

/// v4.1.0 (`GH #90 #2`): Continuously clears Gym / Workout & scripted interaction cooldowns (`default = false`).
pub static NO_GYM_COOLDOWN: AtomicBool = AtomicBool::new(false);

/// v4.1.0 (`GH #32`): Suppresses shocking/agitation events so shops & safehouses never auto-lock (`default = false`).
pub static PREVENT_SHOP_LOCKDOWN: AtomicBool = AtomicBool::new(false);

/// v4.1.1 (`GH #98`): Opt-out gates for DX12 vtable probe & late-attach hooks in `proxy/src/lib.rs` (`default = true`).
pub static DX12_VTABLE_PROBE: AtomicBool = AtomicBool::new(true);

pub static LATE_ATTACH_HOOKS: AtomicBool = AtomicBool::new(true);

/// v4.1.1 (`GH #95`): Invincibility for the AI partner protagonist (`default = false`).
pub static PARTNER_GOD_MODE: AtomicBool = AtomicBool::new(false);

/// v4.1.1 (`GH #91`): Apply donor Head + Hair only in Wear Appearance Mode so protagonist clothes stay usable (`default = false`).
pub static APPEARANCE_HEAD_HAIR_ONLY: AtomicBool = AtomicBool::new(false);

/// v4.1.1 UX: Lock-free mirror of `developer_mode` so name/diagnostic formatters hide hex IDs by default.
pub static DEVELOPER_MODE: AtomicBool = AtomicBool::new(false);

/// v4.1.1 UX (`#1435`): Lock Wanted Level at chosen star count (`0..=6`) & Lock Cash (freeze balance).
pub static LOCK_WANTED_LEVEL: AtomicBool = AtomicBool::new(false);

pub static LOCK_CASH: AtomicBool = AtomicBool::new(false);

/// v4.2.1: Independent Pocket Wallet lock (pay-from-$0 recovery) & BuckMe Checking floor lock (keep earnings).
pub static LOCK_WALLET: AtomicBool = AtomicBool::new(false);

pub static LOCK_BUCKME: AtomicBool = AtomicBool::new(false);

/// v4.2.1: Configurable Teleport-to-Waypoint hotkey (`0x75` = `F6` default, `0` = disabled).
pub static WAYPOINT_KEY_VK: AtomicU32 = AtomicU32::new(0x75);

/// v4.2.3: Keep protagonist identity when loading saved custom NPC outfits (`#ticket-0019`),
/// Free Purchases catalog price zeroing (`GH #102`), and Disable AFK Camera (`GH #134`).
pub static KEEP_PROTAG_ON_SAVED_NPC_OUTFIT: AtomicBool = AtomicBool::new(true);

pub static FREE_PURCHASES: AtomicBool = AtomicBool::new(false);

pub static DISABLE_AFK_CAM: AtomicBool = AtomicBool::new(false);

/// Valid digital gamepad bitmask (`Start..=R3`, 14 standard buttons in `BRIDGE.pad_buttons`).
pub const PAD_OPEN_COMBO_VALID_BITS: u32 = 0x3FFF;

/// Default controller menu open/close combo: **`RB / R1 (0x0800) + D-Pad Down (0x0080)`**
/// (avoids in-car radio `D-Pad Left` conflict reported in `#37`!).
pub const PAD_OPEN_COMBO_DEFAULT: u32 = 0x0800 | 0x0080;

/// Lock-free controller open combo toggle (`default = true`, persisted under `[controls]`).
pub static PAD_OPEN_COMBO_ENABLED: AtomicBool = AtomicBool::new(true);

/// Lock-free controller open combo bitmask (`BRIDGE.pad_buttons` format, default `RB + D-Pad Down`).
pub static PAD_OPEN_COMBO_MASK: AtomicU32 = AtomicU32::new(PAD_OPEN_COMBO_DEFAULT);

/// Lock-free ordered trigger button bit for asymmetric controller open combos (`#48`).
/// `0` means use the canonical rightmost displayed button of `PAD_OPEN_COMBO_MASK` (or symmetric
/// order-agnostic matching for `LB + RB` / `L3 + R3`).
pub static PAD_OPEN_COMBO_TRIGGER: AtomicU32 = AtomicU32::new(0);

/// Safe custom cash cap bounds per leaf slot (`$1,000 ..= $25,000,000`; across all 21 finite
/// story cash leaves `$525M < i32::MAX / 4` -> up to `$200M` Checking / `$125M` Savings with zero
/// signed-`i32` BuckMe `Limit $0K` overflow!).
pub const CUSTOM_CASH_CAP_MIN: i64 = 1_000;

pub const CUSTOM_CASH_CAP_MAX: i64 = 25_000_000;

pub const CUSTOM_CASH_CAP_DEFAULT: i64 = 25_000_000;

/// Returns `true` strictly for the symmetric 2-button combos that players naturally press together
/// in either order (`LB + RB` / `L1 + R1` and `L3 + R3`, `#48`).
#[inline]
pub const fn pad_combo_is_symmetric(mask: u32) -> bool {
    let clean = mask & PAD_OPEN_COMBO_VALID_BITS;
    clean == (0x0400 | 0x0800) || clean == (0x1000 | 0x2000)
}

#[inline]
pub fn sanitize_pad_open_combo_mask(raw: u32) -> u32 {
    let clean = raw & PAD_OPEN_COMBO_VALID_BITS;
    if clean.count_ones() >= 2 {
        clean
    } else {
        PAD_OPEN_COMBO_DEFAULT
    }
}

/// Sanitizes an explicit last-pressed trigger bit for `mask` (`#48`).
/// Returns `0` for symmetric combos (`LB+RB`, `L3+R3`) or when `raw_trigger` is not a single bit in `mask`.
#[inline]
pub fn sanitize_pad_open_combo_trigger(mask: u32, raw_trigger: u32) -> u32 {
    let m = sanitize_pad_open_combo_mask(mask);
    if pad_combo_is_symmetric(m) {
        return 0;
    }
    let clean = raw_trigger & m;
    if clean.count_ones() == 1 { clean } else { 0 }
}

#[inline]
pub fn pad_open_combo_enabled() -> bool {
    PAD_OPEN_COMBO_ENABLED.load(Ordering::Relaxed)
}

#[inline]
pub fn pad_open_combo_mask() -> u32 {
    sanitize_pad_open_combo_mask(PAD_OPEN_COMBO_MASK.load(Ordering::Relaxed))
}

/// Returns the stored explicit ordered trigger bit (`0` = canonical rightmost button or symmetric).
#[inline]
pub fn pad_open_combo_trigger() -> u32 {
    sanitize_pad_open_combo_trigger(
        pad_open_combo_mask(),
        PAD_OPEN_COMBO_TRIGGER.load(Ordering::Relaxed),
    )
}

#[inline]
pub fn block_all_game_input_while_open() -> bool {
    BLOCK_ALL_GAME_INPUT_WHILE_OPEN.load(Ordering::Relaxed)
}

#[inline]
pub fn controller_passthrough_while_open() -> bool {
    CONTROLLER_PASSTHROUGH_WHILE_OPEN.load(Ordering::Relaxed)
}

#[inline]
pub fn disable_pad_shortcuts() -> bool {
    DISABLE_PAD_SHORTCUTS.load(Ordering::Relaxed)
}

#[inline]
pub fn auto_claim_spawned_vehicle() -> bool {
    AUTO_CLAIM_SPAWNED_VEHICLE.load(Ordering::Relaxed)
}

#[inline]
pub fn coop_npc_sync_cap() -> u8 {
    COOP_NPC_SYNC_CAP
        .load(Ordering::Relaxed)
        .min(u32::from(COOP_SYNC_CAP_MAX)) as u8
}

#[inline]
pub fn coop_veh_sync_cap() -> u8 {
    COOP_VEH_SYNC_CAP
        .load(Ordering::Relaxed)
        .min(u32::from(COOP_SYNC_CAP_MAX)) as u8
}

#[inline]
pub fn tp_cam_auto_pause_aim_scope() -> bool {
    TP_CAM_AUTO_PAUSE_AIM_SCOPE.load(Ordering::Relaxed)
}

#[inline]
pub fn third_person_fov() -> f32 {
    let v = f32::from_bits(THIRD_PERSON_FOV_BITS.load(Ordering::Relaxed));
    if !v.is_finite() || v <= 1.0 {
        0.0
    } else {
        v.clamp(20.0, 115.0)
    }
}

#[inline]
pub fn no_gym_cooldown() -> bool {
    NO_GYM_COOLDOWN.load(Ordering::Relaxed)
}

#[inline]
pub fn prevent_shop_lockdown() -> bool {
    PREVENT_SHOP_LOCKDOWN.load(Ordering::Relaxed)
}

#[inline]
pub fn dx12_vtable_probe() -> bool {
    DX12_VTABLE_PROBE.load(Ordering::Relaxed)
}

#[inline]
pub fn late_attach_hooks() -> bool {
    LATE_ATTACH_HOOKS.load(Ordering::Relaxed)
}

#[inline]
pub fn partner_god_mode() -> bool {
    PARTNER_GOD_MODE.load(Ordering::Relaxed)
}

#[inline]
pub fn appearance_head_hair_only() -> bool {
    APPEARANCE_HEAD_HAIR_ONLY.load(Ordering::Relaxed)
}

#[inline]
pub fn developer_mode() -> bool {
    DEVELOPER_MODE.load(Ordering::Relaxed)
}

#[inline]
pub fn lock_wanted_level() -> bool {
    LOCK_WANTED_LEVEL.load(Ordering::Relaxed)
}

#[inline]
pub fn lock_cash() -> bool {
    LOCK_CASH.load(Ordering::Relaxed)
}

#[inline]
pub fn lock_wallet() -> bool {
    LOCK_WALLET.load(Ordering::Relaxed)
}

#[inline]
pub fn lock_buckme() -> bool {
    LOCK_BUCKME.load(Ordering::Relaxed)
}

#[inline]
pub fn waypoint_key_vk() -> u8 {
    WAYPOINT_KEY_VK.load(Ordering::Relaxed) as u8
}

#[inline]
pub fn keep_protag_on_saved_npc_outfit() -> bool {
    KEEP_PROTAG_ON_SAVED_NPC_OUTFIT.load(Ordering::Relaxed)
}

#[inline]
pub fn free_purchases() -> bool {
    FREE_PURCHASES.load(Ordering::Relaxed)
}

#[inline]
pub fn disable_afk_cam() -> bool {
    DISABLE_AFK_CAM.load(Ordering::Relaxed)
}

#[inline]
pub fn set_coop_npc_sync_cap(cap: u8) {
    COOP_NPC_SYNC_CAP.store(u32::from(cap.min(COOP_SYNC_CAP_MAX)), Ordering::Relaxed);
}

#[inline]
pub fn set_coop_veh_sync_cap(cap: u8) {
    COOP_VEH_SYNC_CAP.store(u32::from(cap.min(COOP_SYNC_CAP_MAX)), Ordering::Relaxed);
}

#[inline]
pub fn karma_pin_enabled() -> bool {
    KARMA_PIN_ENABLED.load(Ordering::Relaxed)
}

#[inline]
pub fn karma_pin_score() -> f32 {
    let v = f32::from_bits(KARMA_PIN_SCORE_BITS.load(Ordering::Relaxed));
    if v.is_finite() { v.clamp(-10_000.0, 10_000.0) } else { 0.0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// GTA V / Menyoo font identifiers (`GTAfont` in `MenyooSP/Scripting/enums.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum MenuFont {
    /// GTA Font 0 (`ChaletLondon` / "Normalish")
    Arial = 0,
    /// GTA Font 1 (`HouseScript` / "Italic")
    Italic = 1,
    /// GTA Font 2 (`Monospace` / "Caps")
    Caps = 2,
    /// GTA Font 4 (`ChaletComprimeCologne` / "Impactish")
    Impact = 4,
    /// GTA Font 7 (`Pricedown` — classic GTA heavy display font)
    Pricedown = 7,
}

impl MenuFont {
    pub const ALL: [MenuFont; 5] = [
        MenuFont::Arial,
        MenuFont::Impact,
        MenuFont::Italic,
        MenuFont::Pricedown,
        MenuFont::Caps,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Arial => "Normalish (Chalet)",
            Self::Impact => "Impactish (Comprime)",
            Self::Italic => "Italic (HouseScript)",
            Self::Pricedown => "Pricedown (GTA)",
            Self::Caps => "Caps (Display)",
        }
    }

    pub fn from_id(id: u8) -> Self {
        match id {
            0 => Self::Arial,
            1 => Self::Italic,
            2 => Self::Caps,
            7 => Self::Pricedown,
            _ => Self::Impact,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenyooTheme {
    pub name: &'static str,
    pub gradients: bool,
    pub rainbow: bool,
    pub thin_line_over_footer: bool,
    pub titlebox: Rgba,
    pub bg: Rgba,
    pub titletext: Rgba,
    pub optiontext: Rgba,
    pub selectedtext: Rgba,
    pub optionbreaks: Rgba,
    pub optioncount: Rgba,
    pub selectionhi: Rgba,
    pub accent: Rgba,
    pub font_title: MenuFont,
    pub font_options: MenuFont,
    pub font_selection: MenuFont,
    pub font_breaks: MenuFont,
}

/// Full catalog: 1:1 Classic Menyoo Cyan default + GTA Neon themes + all 12 exact `Settings.cpp` MAFINS themes!
pub const THEMES: &[MenyooTheme] = &[
    // 0: Exact MAFINS Menu.cpp lines 150-158 1:1 original Menyoo PC default!
    MenyooTheme {
        name: "Menyoo Classic Cyan",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: true,
        titlebox: Rgba::new(0, 255, 255, 247),
        bg: Rgba::new(10, 10, 10, 200),
        titletext: Rgba::new(255, 255, 255, 255),
        optiontext: Rgba::new(255, 255, 255, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(255, 255, 255, 240),
        optioncount: Rgba::new(255, 255, 255, 255),
        selectionhi: Rgba::new(255, 255, 255, 211),
        accent: Rgba::new(93, 182, 229, 255),
        font_title: MenuFont::Pricedown,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    // 1: GTA Neon Revamp (Cyan + Neon magenta accent)
    MenyooTheme {
        name: "GTA Neon Revamp",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: true,
        titlebox: Rgba::new(0, 224, 245, 245),
        bg: Rgba::new(10, 10, 14, 212),
        titletext: Rgba::new(255, 255, 255, 255),
        optiontext: Rgba::new(255, 255, 255, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(255, 130, 210, 245),
        optioncount: Rgba::new(255, 255, 255, 255),
        selectionhi: Rgba::new(255, 255, 255, 222),
        accent: Rgba::new(255, 68, 168, 255),
        font_title: MenuFont::Pricedown,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    // 2: Coastal City Sunset
    MenyooTheme {
        name: "Coastal City Sunset",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: true,
        titlebox: Rgba::new(235, 48, 140, 245),
        bg: Rgba::new(14, 8, 20, 212),
        titletext: Rgba::new(255, 255, 255, 255),
        optiontext: Rgba::new(255, 245, 252, 255),
        selectedtext: Rgba::new(12, 6, 18, 255),
        optionbreaks: Rgba::new(255, 198, 92, 245),
        optioncount: Rgba::new(255, 255, 255, 255),
        selectionhi: Rgba::new(255, 232, 244, 224),
        accent: Rgba::new(255, 178, 72, 255),
        font_title: MenuFont::Pricedown,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    // 3: Midnight Neon
    MenyooTheme {
        name: "Midnight Neon",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: true,
        titlebox: Rgba::new(42, 18, 96, 250),
        bg: Rgba::new(8, 10, 18, 218),
        titletext: Rgba::new(92, 242, 255, 255),
        optiontext: Rgba::new(238, 246, 255, 255),
        selectedtext: Rgba::new(10, 12, 22, 255),
        optionbreaks: Rgba::new(255, 96, 188, 245),
        optioncount: Rgba::new(92, 242, 255, 255),
        selectionhi: Rgba::new(88, 236, 255, 220),
        accent: Rgba::new(255, 86, 180, 255),
        font_title: MenuFont::Pricedown,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    // --- Official MAFINS MenyooSP Settings.cpp lines 442-455 themes ---
    MenyooTheme {
        name: "Black & Green",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(0, 0, 0, 255),
        bg: Rgba::new(0, 0, 0, 130),
        titletext: Rgba::new(0, 255, 100, 255),
        optiontext: Rgba::new(0, 255, 100, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(0, 255, 100, 255),
        optioncount: Rgba::new(0, 255, 100, 255),
        selectionhi: Rgba::new(0, 255, 100, 210),
        accent: Rgba::new(0, 255, 100, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "Black & Teal",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(0, 0, 0, 255),
        bg: Rgba::new(0, 0, 0, 165),
        titletext: Rgba::new(0, 255, 255, 255),
        optiontext: Rgba::new(0, 255, 255, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(0, 255, 255, 255),
        optioncount: Rgba::new(0, 255, 255, 255),
        selectionhi: Rgba::new(0, 255, 255, 185),
        accent: Rgba::new(0, 255, 255, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "Black & Red",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(0, 0, 0, 255),
        bg: Rgba::new(0, 0, 0, 180),
        titletext: Rgba::new(255, 32, 32, 255),
        optiontext: Rgba::new(255, 64, 64, 255),
        selectedtext: Rgba::new(255, 255, 255, 255),
        optionbreaks: Rgba::new(255, 48, 48, 255),
        optioncount: Rgba::new(255, 48, 48, 255),
        selectionhi: Rgba::new(220, 20, 20, 165),
        accent: Rgba::new(255, 50, 50, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "Black & White",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(0, 0, 0, 255),
        bg: Rgba::new(0, 0, 0, 140),
        titletext: Rgba::new(255, 255, 255, 255),
        optiontext: Rgba::new(255, 255, 255, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(255, 255, 255, 255),
        optioncount: Rgba::new(255, 255, 255, 255),
        selectionhi: Rgba::new(255, 255, 255, 190),
        accent: Rgba::new(220, 220, 220, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "Black & Yellow",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(0, 0, 0, 255),
        bg: Rgba::new(0, 0, 0, 140),
        titletext: Rgba::new(255, 255, 100, 255),
        optiontext: Rgba::new(255, 255, 100, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(255, 255, 100, 255),
        optioncount: Rgba::new(255, 255, 100, 255),
        selectionhi: Rgba::new(255, 255, 100, 190),
        accent: Rgba::new(255, 240, 80, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "White & Green",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(255, 255, 255, 255),
        bg: Rgba::new(0, 0, 0, 145),
        titletext: Rgba::new(0, 210, 85, 255),
        optiontext: Rgba::new(0, 255, 100, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(0, 255, 100, 255),
        optioncount: Rgba::new(0, 180, 75, 255),
        selectionhi: Rgba::new(0, 255, 125, 185),
        accent: Rgba::new(0, 255, 100, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "White & Teal",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(255, 255, 255, 255),
        bg: Rgba::new(0, 0, 0, 145),
        titletext: Rgba::new(0, 195, 215, 255),
        optiontext: Rgba::new(0, 255, 255, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(0, 255, 255, 255),
        optioncount: Rgba::new(0, 185, 200, 255),
        selectionhi: Rgba::new(0, 255, 255, 185),
        accent: Rgba::new(0, 235, 255, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "White & Red",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(255, 255, 255, 255),
        bg: Rgba::new(0, 0, 0, 180),
        titletext: Rgba::new(225, 16, 16, 255),
        optiontext: Rgba::new(255, 255, 255, 255),
        selectedtext: Rgba::new(255, 255, 255, 255),
        optionbreaks: Rgba::new(255, 48, 48, 255),
        optioncount: Rgba::new(210, 16, 16, 255),
        selectionhi: Rgba::new(225, 20, 20, 185),
        accent: Rgba::new(255, 40, 40, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "White & Black",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(255, 255, 255, 255),
        bg: Rgba::new(0, 0, 0, 165),
        titletext: Rgba::new(0, 0, 0, 255),
        optiontext: Rgba::new(255, 255, 255, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(225, 225, 225, 255),
        optioncount: Rgba::new(0, 0, 0, 255),
        selectionhi: Rgba::new(255, 255, 255, 200),
        accent: Rgba::new(160, 160, 160, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "White & Yellow",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(255, 255, 255, 255),
        bg: Rgba::new(0, 0, 0, 145),
        titletext: Rgba::new(210, 175, 0, 255),
        optiontext: Rgba::new(255, 255, 100, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(255, 255, 100, 255),
        optioncount: Rgba::new(180, 150, 0, 255),
        selectionhi: Rgba::new(255, 255, 100, 185),
        accent: Rgba::new(255, 235, 80, 255),
        font_title: MenuFont::Italic,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "Halloween",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: false,
        titlebox: Rgba::new(22, 161, 18, 255),
        bg: Rgba::new(96, 62, 148, 185),
        titletext: Rgba::new(255, 51, 0, 255),
        optiontext: Rgba::new(255, 255, 255, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(255, 255, 255, 255),
        optioncount: Rgba::new(255, 51, 0, 255),
        selectionhi: Rgba::new(255, 92, 24, 195),
        accent: Rgba::new(255, 90, 0, 255),
        font_title: MenuFont::Pricedown,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
    MenyooTheme {
        name: "Elegant Purple",
        gradients: true,
        rainbow: false,
        thin_line_over_footer: true,
        titlebox: Rgba::new(102, 0, 204, 255),
        bg: Rgba::new(10, 10, 10, 235),
        titletext: Rgba::new(255, 255, 255, 255),
        optiontext: Rgba::new(255, 255, 255, 255),
        selectedtext: Rgba::new(0, 0, 0, 255),
        optionbreaks: Rgba::new(255, 255, 255, 240),
        optioncount: Rgba::new(255, 255, 255, 255),
        selectionhi: Rgba::new(255, 255, 255, 211),
        accent: Rgba::new(178, 92, 255, 255),
        font_title: MenuFont::Pricedown,
        font_options: MenuFont::Impact,
        font_selection: MenuFont::Impact,
        font_breaks: MenuFont::Italic,
    },
];

/// Available open/close hotkeys (default: F7 = 0x76, keeping F8 free for Host shader capture).
pub const OPEN_KEYS: &[(&str, u8)] = &[
    ("F7 (Default)", 0x76),
    ("F8 (Classic Menyoo)", 0x77),
    ("F4", 0x73),
    ("F5", 0x74),
    ("F6", 0x75),
    ("F9", 0x78),
    ("F10", 0x79),
    ("F11", 0x7A),
    ("F12", 0x7B),
    ("Insert", 0x2D),
    ("Numpad *", 0x6A),
];

/// Available Teleport-to-Waypoint hotkeys (`0x75` = F6 default, `0x00` = Disabled).
pub const WAYPOINT_KEYS: &[(&str, u8)] = &[
    ("F6 (Default)", 0x75),
    ("None (Disabled)", 0x00),
    ("F4", 0x73),
    ("F5", 0x74),
    ("F8", 0x77),
    ("F9", 0x78),
    ("F10", 0x79),
    ("F11", 0x7A),
    ("F12", 0x7B),
    ("Insert", 0x2D),
    ("Home", 0x24),
    ("End", 0x23),
];

/// Per-scenario First-Person camera offset (meters) and vertical FOV (`0.0` = Native default).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FpScenarioProfile {
    pub off_x: f32,
    pub off_y: f32,
    pub off_z: f32,
    pub fov: f32,
}

impl FpScenarioProfile {
    pub const NATIVE_DEFAULT: Self = Self {
        off_x: 0.0,
        off_y: 0.0,
        off_z: 0.0,
        fov: 0.0,
    };

    pub const CUSTOM_DEFAULT: Self = Self {
        off_x: 0.0,
        off_y: 0.14,
        off_z: 0.66,
        fov: 82.0,
    };

    #[inline]
    pub fn clamped(self) -> Self {
        let clamp_f = |v: f32, lo: f32, hi: f32, def: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { def }
        };
        let fov = if !self.fov.is_finite() || self.fov <= 1.0 {
            0.0
        } else {
            self.fov.clamp(20.0, 120.0)
        };
        Self {
            off_x: clamp_f(self.off_x, -0.60, 0.60, 0.0),
            off_y: clamp_f(self.off_y, -0.60, 0.85, 0.0),
            off_z: clamp_f(self.off_z, -0.50, 1.35, 0.0),
            fov,
        }
    }
}

pub const FP_SCENARIO_COUNT: usize = 4;

pub const FP_SCENARIO_INI_SLUGS: [&str; FP_SCENARIO_COUNT] = [
    "walk",
    "armed",
    "aim",
    "drive",
];

/// Sanitizes a persisted body height override (`0` = untouched vanilla default, else `120..=240 cm`).
#[inline]
pub fn sanitize_body_height_cm(cm: u32) -> u32 {
    if cm == 0 { 0 } else { cm.clamp(120, 240) }
}

/// Auto-migrates legacy configs that wrote `height_cm = 180` alongside untouched `scale = 1.00`
/// back to `0` (vanilla default) so neither protagonist gets silently resized on load (`GH #115`).
#[inline]
pub fn migrate_legacy_default_height_cm(height_cm: u32, scale: f32) -> u32 {
    if height_cm == 180 && (!scale.is_finite() || (scale - 1.0).abs() < 0.01) {
        0
    } else {
        sanitize_body_height_cm(height_cm)
    }
}

/// Independent persisted per-protagonist body physique profile (`0=Protag A, 1=Protag B, 2=Custom`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyProfileConfig {
    /// Custom height override in centimetres (`0` = untouched vanilla default, else `120..=240 cm`).
    pub height_cm: u32,
    pub fat: f32,
    pub muscle: f32,
    pub muscle_def: f32,
    pub scale: f32,
}

impl BodyProfileConfig {
    pub const DEFAULT: Self = Self {
        height_cm: 0,
        fat: 0.0,
        muscle: 0.0,
        muscle_def: 0.0,
        scale: 1.0,
    };

    #[inline]
    pub fn clamped(self) -> Self {
        let cf = |v: f32, lo: f32, hi: f32, def: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { def }
        };
        Self {
            height_cm: sanitize_body_height_cm(self.height_cm),
            fat: cf(self.fat, -1.0, 1.0, 0.0),
            muscle: cf(self.muscle, -0.5, 1.0, 0.0),
            muscle_def: cf(self.muscle_def, 0.0, 1.5, 0.0),
            scale: cf(self.scale, 0.50, 2.00, 1.0),
        }
    }
}

pub const BODY_PROFILE_COUNT: usize = 3;

pub const BODY_PROFILE_SLUGS: [&str; BODY_PROFILE_COUNT] = ["protag_a", "protag_b", "custom"];

/// Persistent Menyoo configuration saved to `menyooStuff/menyooConfig.ini`.
#[derive(Clone, Debug)]
pub struct MenyooConfig {
    pub sync_with_config: bool,
    pub open_key_vk: u8,
    pub menu_pos_x: f32,
    pub menu_pos_y: f32,
    pub titlebox_globe: bool,
    pub centre_title: bool,
    pub centre_options: bool,
    pub centre_breaks: bool,
    pub gradients: bool,
    pub rainbow_mode: bool,
    pub thin_line_over_footer: bool,

    pub titlebox: Rgba,
    pub bg: Rgba,
    pub titletext: Rgba,
    pub optiontext: Rgba,
    pub selectedtext: Rgba,
    pub optionbreaks: Rgba,
    pub optioncount: Rgba,
    pub selectionhi: Rgba,
    pub accent: Rgba,

    pub font_title: MenuFont,
    pub font_options: MenuFont,
    pub font_selection: MenuFont,
    pub font_breaks: MenuFont,
    /// Optional custom `.ttf` / `.otf` / `.ttc` filename inside `menyooStuff/Fonts/` or full path
    /// (`v4.1.5`, blank = built-in font chain; safe automatic fallback if missing/invalid).
    pub custom_font_path: String,
    /// Optional custom `.png` / `.jpg` / `.jpeg` header banner inside `menyooStuff/Headers/` or full path
    /// (`v4.2.0`, blank = default header; safe automatic fallback if missing/invalid).
    pub custom_header_path: String,

    pub sound_enabled: bool,
    pub classic_cues: bool,
    pub sound_volume: u32,

    pub display_fps: bool,
    pub display_telemetry: bool,
    pub display_clock: bool,
    pub display_analogue_clock: bool,
    pub display_speedo: bool,
    pub speedo_kph: bool,
    pub display_compass: bool,
    pub display_xyzh: bool,
    pub keep_spawned_vehicles: bool,
    pub spawn_inside_vehicle: bool,
    pub clock_24h: bool,
    pub cinematic_bars: bool,
    pub crosshair_style: usize,
    pub show_notifications: bool,
    pub startup_toast: bool,
    pub show_instructional: bool,
    pub show_description_bar: bool,
    pub uptime_badge: bool,
    pub quick_hotkeys: bool,

    pub vision_preset: usize,
    pub vision_strength: f32,
    pub vision_exposure: f32,
    pub vision_contrast: f32,
    pub vision_saturation: f32,
    pub mouse_support: bool,
    pub category_banners: bool,
    pub show_previews: bool,
    pub fps_cap_idx: usize,

    // Customizable FreeCam / No-Clip keybinds (Win32 VK codes; 0 = unbound).
    pub freecam_fwd_vk: u8,
    pub freecam_back_vk: u8,
    pub freecam_left_vk: u8,
    pub freecam_right_vk: u8,
    pub freecam_up_vk: u8,
    pub freecam_down_vk: u8,
    pub freecam_turbo_vk: u8,
    pub freecam_toggle_vk: u8,
    /// `v4.2.7` Classic Menyoo `F9` Cinematic Free Cam slow-speed key (`0x11` = Ctrl), hotkey (`0x78` = F9),
    /// auto-hide HUD & menu toggle (`true`), and `Q/E` Up/Down classic layout (`true`).
    pub freecam_slow_vk: u8,
    pub detached_cam_hotkey_vk: u8,
    pub freecam_auto_hide_hud: bool,
    pub detached_cam_qe_ud: bool,
    /// `v4.2.9` (`@dsr1234`, `@blade707lavish`): Configurable controller combo preset for Cinematic Free Cam:
    /// `0 = Off`, `1 = RB + D-Pad Left` (default), `2 = RB + D-Pad Right`, `3 = LB + D-Pad Right`.
    pub detached_cam_pad_combo: u8,
    /// `v4.3.2` (`GH #203`): Optional controller combo preset for Teleport to Waypoint:
    /// `0 = Off` (default), `1 = RB + D-Pad Up`, `2 = LB + D-Pad Down`, `3 = RB + D-Pad Down`.
    pub waypoint_pad_combo: u8,
    /// `v4.2.9` (`@scortyshow`): F9 primary mode (`0 = Object Spooner [Classic F9]`, `1 = Cinematic Free Cam`).
    pub f9_mode: u8,

    // Persisted world population & proxy diagnostic settings.
    pub disable_all_npcs: bool,
    pub disable_all_traffic: bool,
    pub ped_density: f32,
    pub veh_density: f32,
    pub proxy_log_enabled: bool,
    /// Modern rounded-glass Revamp UI (true, default) vs Classic sharp-rect MenyooSP UI (false).
    pub modern_ui: bool,

    // Persisted Gravity Gun & Vehicle Launch Gun tuning (clamped on load/save).
    pub gravity_gun_dist: f32,
    pub gravity_gun_force: f32,
    pub gravity_gun_include_props: bool,
    pub car_launch_speed: f32,
    pub car_launch_random: bool,

    // Persisted Permanent Protagonist Skin Override (Gameplay & Cutscenes).
    pub permanent_skin_enabled: bool,
    pub permanent_skin_hash64: u64,

    // Persisted Vehicle Clone Key / Immobilizer bypass (Wave 6).
    pub disable_clone_key: bool,

    // Persisted Native Rust Plugin Loader toggle (`[plugins] enabled`, Wave 7).
    pub plugins_enabled: bool,

    /// Controller prompt glyph style (`0` = Auto, `1` = Xbox, `2` = PlayStation PS5).
    pub controller_glyphs: u8,

    /// Auto-apply `menyooStuff/startup_preset.ini` once live player ped loads on boot.
    pub startup_preset_auto_apply: bool,

    /// Active menu language code (`[ui] language = en`, Wave 10C external JSON language packs).
    pub language: String,

    /// Snapshot and restore held weapons & ammo automatically across player model swaps (`[gameplay]`).
    pub keep_weapons_on_model_change: bool,

    /// Persists full-map reveal (`set_minimap_fow_enabled(0, 0)`), NPC/Animal attack hotkey,
    /// animal jump & Tap R3 for Random Voice (NPC/Animal).
    pub reveal_full_map: bool,
    pub npc_animal_attack_hotkey: bool,
    pub animal_jump: bool,
    pub r3_random_voice: bool,
    /// Unflinchable / No Hit Reactions toggle under `[gameplay]`.
    pub no_hit_reactions: bool,
    /// Block ALL game keyboard, mouse & controller input while Menyoo is open (`[settings]`, default `true`).
    pub block_all_game_input_while_open: bool,
    /// Enable/disable the gamepad open/close button chord (`[controls]`, default `true`, `#37`).
    pub pad_open_combo_enabled: bool,
    /// Remappable gamepad open/close button chord bitmask (`BRIDGE.pad_buttons`, default `RB + D-Pad Down`, `#37`).
    pub pad_open_combo_mask: u32,
    /// Explicit last-pressed trigger button bit for custom-ordered asymmetric open combos (`0` = canonical rightmost, `#48`).
    pub pad_open_combo_trigger: u32,
    /// Custom Story Mode cash cap target (`$1,000 ..= $250,000,000`, default `$250,000,000`, `#39`).
    pub custom_cash_cap: i64,
    /// Optional dedicated Phone Savings cap override (`0` = follow `custom_cash_cap`, or `$1,000..=$250M`, `#39`).
    pub custom_savings_cap: i64,
    /// Re-apply configured custom Cash / Phone Savings caps automatically on startup (`default = false`, `#39`).
    pub keep_custom_cash_caps: bool,
    /// Keep world time scale at `1.0x` during unwanted death/arrest/crash/killcam slow-motion (`[gameplay]`).
    pub disable_cinematic_slowmo: bool,
    /// FreeCam Mouse-Look toggle & sensitivity (`0.2..=3.0`, default `1.0`) under `[camera]`.
    pub freecam_mouse_look: bool,
    pub freecam_mouse_sens: f32,
    /// Native Disable Vehicle Camera Auto-Center toggle under `[camera]` (default `false`).
    pub disable_veh_cam_autocenter: bool,
    /// God Mode: keep dirt, blood & battle wounds instead of calling `ped_replenish_silent` (`[gameplay]`).
    pub god_keep_dirt_blood: bool,
    /// Hold Crouch (`LCtrl` / `C` / `L3` >= 300ms) enters native Prone / Commando crawl instead of Rest (`[gameplay]`).
    pub hold_crouch_prone: bool,
    /// Allow Telekinesis to activate on unarmed controller `LT` lock-on (`[gameplay]`, default `false` so `LT` greetings never ragdoll NPCs).
    pub telekinesis_unarmed_lt: bool,
    /// Nearby NPC health / toughness multiplier (`1.0..=10.0`, default `1.0`) under `[gameplay]`.
    pub npc_health_mult: f32,
    /// Custom per-feature keyboard shortcut VKs (`0` = unbound) persisted under `[keybinds]`:
    /// `[0]=ragdoll, [1]=noclip, [2]=godmode, [3]=tp_waypoint, [4]=repair_veh, [5]=clean_player, [6]=clear_wanted, [7]=super_jump, [8]=telekinesis, [9]=spawn_last_veh`.
    pub custom_binds: [u8; 10],
    /// Online Co-Op display name, persistent 32-hex UID, last joined `[IPv6]:port` peer, port, & session settings.
    pub coop_player_name: String,
    /// `v4.2.6`: Persistent 32-char lowercase hex player UID for dedicated server persistence & admin auth.
    pub coop_player_uid: String,
    pub coop_last_peer: String,
    pub coop_port: u16,
    pub coop_relay_addr: String,
    pub coop_auto_tp_host: bool,
    pub coop_accept_summons: bool,
    pub coop_friendly_fire: bool,
    pub coop_story_sync: bool,
    pub coop_show_compass: bool,
    pub coop_show_chat: bool,
    /// v3.4.0 Multiplayer Free-Roam HUD & Public Lobby settings (`[coop]`).
    pub coop_show_session_bar: bool,
    pub coop_show_minimap_blips: bool,
    pub coop_show_killfeed: bool,
    pub coop_lobby_public: bool,
    pub coop_lobby_name: String,
    /// `v4.1.4`: Optional reusable lobby password / static room-code secret (`<= 24` UTF-8 bytes).
    /// Empty string = random ephemeral room code with no password. Never logged or printed in HUD!
    pub coop_room_password: String,
    pub coop_lobby_max_players: u8,
    /// `v4.3.0`: Preferred 1-click Story Mode Co-Op party size (`2` = 2P Classic Duo, `4` = 4P Squad).
    pub coop_story_party_size: u8,
    pub coop_fair_play: bool,
    /// Per-scenario First-Person camera X/Y/Z & FOV tables (`0=Walking, 1=Armed, 2=Aiming, 3=Driving`)
    /// for BOTH Native First-Person and Custom First-Person Mode (`[camera]`).
    pub native_fp_profiles: [FpScenarioProfile; FP_SCENARIO_COUNT],
    pub custom_fp_profiles: [FpScenarioProfile; FP_SCENARIO_COUNT],
    /// Exponential transition blend rate between FP scenarios (`2.0..=25.0`, default `10.0`).
    pub fp_blend_speed: f32,
    /// Dynamic Vehicle Braking & Acceleration longitudinal camera inertia shift (`[camera]`).
    pub veh_cam_shift_enabled: bool,
    pub veh_cam_brake_shift: f32,
    pub veh_cam_accel_shift: f32,
    pub veh_cam_shift_damping: f32,
    pub veh_cam_shift_3p: bool,
    /// True 4K / 1440p Monitor Support (`[display]`): Menu UI scale, Native-DPI canvas mode
    /// (`0=Native DPI Auto`, `1=1080p`, `2=1440p`, `3=4K`), RCAS crisp scaling, aspect-safe 16:9
    /// projection, and HDR paper-white nits (`100..=400`).
    pub menu_scale: f32,
    pub ui_render_res_mode: u8,
    pub crisp_4k_mode: u8,
    pub aspect_safe_ui: bool,
    pub hdr_ui_nits: u16,
    /// v3.3.6 persisted gameplay options: No Recoil & Perfect Accuracy, Multi-Dismemberment filter
    /// mode (`0 = All Weapons`, `1 = Heavy & Shotguns Only`, `2 = Limbs Only (No Head Pop)`),
    /// native Infinite Fuel, and Carry Dismembered Corpses.
    pub no_recoil_perfect_acc: bool,
    pub dismember_filter_mode: u8,
    pub infinite_fuel: bool,
    pub carry_dismembered_corpses: bool,
    /// v3.3.9: Auto-enable Native First-Person strictly while inside a vehicle (`[camera]`).
    pub first_person_in_vehicle_only: bool,
    /// v3.3.9: Keep independent body physique profiles per protagonist slot (`[player]`, default ON).
    pub separate_protag_body_profiles: bool,
    /// v3.3.9: Persisted per-protagonist body profiles (`[0]=Protag A, [1]=Protag B, [2]=Custom`).
    pub body_profiles: [BodyProfileConfig; BODY_PROFILE_COUNT],
    /// v3.3.9 Phase 2B: Native PostFX overrides (`#49`), Snow coverage, Big Minimap / Radar Zoom & Infinite Nitro.
    pub disable_vignette: bool,
    pub disable_dof: bool,
    /// v3.6.2 (`#49`/`#73`) + v4.0.0 (`GH #86`): Lens flare, Custom 3rd-Person Camera X/Y/Z offsets,
    /// Third-Person FOV (`0.0 = Default`, `20.0..=115.0 deg`), Aim/Scope/ATM Auto-Pause, and `[Persistent]` pins.
    pub disable_lens_flare: bool,
    pub tp_cam_enabled: bool,
    pub tp_cam_offset_x: f32,
    pub tp_cam_offset_y: f32,
    pub tp_cam_offset_z: f32,
    pub tp_cam_auto_pause_aim_scope: bool,
    pub third_person_fov: f32,
    pub persistent: PersistentOptions,
    pub snow_coverage: f32,
    pub big_minimap: bool,
    pub radar_zoom_scale: f32,
    pub veh_infinite_nitro: bool,
    /// v3.4.3 (`#60`, `#62`, `#59`, `#63`, `#54`, Discord QoL):
    /// Keyboard-Only Mode (`controller_support = false` disables all controller/HID hooks & polling).
    pub controller_support: bool,
    /// Allow controller triggers & thumbsticks to pass through to the game while Menyoo is open.
    pub controller_passthrough_while_open: bool,
    /// Disable all closed-menu controller shortcut chords while keeping menu navigation & open combo active.
    pub disable_pad_shortcuts: bool,
    /// `#62`: Reopen Menyoo on the exact last visited submenu & highlighted row.
    pub remember_last_menu: bool,
    /// Show the HUD speedometer strictly while inside a vehicle.
    pub speedo_in_vehicle_only: bool,
    /// `v4.2.8` (`@nicolau_we`): Auto-show digital speedometer while driving in First-Person (`default = true`).
    pub speedo_in_fp: bool,
    /// `v4.2.8` (`@nicolau_we`): First-Person player body visibility mode (`0 = Head Only [Real Body]`, `1 = Hide Whole Body`, `2 = Show Full Body`).
    pub fp_body_mode: u8,
    /// `#59`: Automatically cycle world weather on a configurable interval (`30..=3600` seconds).
    pub auto_weather_cycle: bool,
    pub auto_weather_interval_secs: u32,
    /// `#63`: Automatically claim newly spawned vehicles as Personal Vehicle.
    pub auto_claim_spawned_vehicle: bool,
    /// `#54` / `v4.1.0`: Configurable Co-Op synced ambient NPC cap (`0..=64`, default `12`).
    pub coop_npc_sync_cap: u8,
    /// `v4.1.0` (`#1376`): Configurable Co-Op synced world vehicle cap (`0..=64`, default `16`).
    pub coop_veh_sync_cap: u8,
    /// `v3.5.0`: Persisted Co-Op relay region slug (`"auto"`, `"us-east"`, `"eu-central"`, `"sa"`, `"ap-east"`, `"custom"`, `"local-lan"`).
    pub coop_relay_region: String,
    /// `v3.5.0`: Opt-in Story Mode Co-Op wanted-level synchronization (`false` = independent police wanted level).
    pub coop_story_sync_wanted: bool,
    /// `v3.7.2` Wave 9: Up to 5 recently used Custom Relay endpoints (`[coop] recent_relays`).
    pub coop_recent_relays: Vec<String>,
    /// Wave 2 (`v3.4.4`): Pin Karma to a specific score (`-10000..=10000`) without forcing Irredeemable.
    pub karma_pin_enabled: bool,
    pub karma_pin_score: f32,
    /// `v3.5.0`: Opt-in Developer & Diagnostics menu visibility (hidden by default for clean UX).
    pub developer_mode: bool,
    /// `v3.7.1` Wave 8 (`GH #77`): Hold `LB+RB` 1s controller toggle for Manual Transmission (`[vehicle]`),
    /// dedicated Native First-Person vertical FOV (`0.0 = Default` or `45.0..=115.0`, `[camera]`),
    /// and clean Gamepad First-Person toggle (`D-Pad Down + RS`, `[camera]`).
    pub manual_trans_pad_toggle: bool,
    pub native_fp_fov_deg: f32,
    pub fp_pad_toggle: bool,
    /// `v3.7.2` Wave 9 (`#ticket-0016`, `#suggestions`, `GH #81`): Closet-Safe Custom Hair &
    /// Grooming Lock, Front-Facing Wardrobe/Skin Preview Camera, Strip NPCs Gender Filter
    /// (`0=All`, `1=Female Only`, `2=Male Only`), Disable Hunger & Tiredness, Hide Long Arms
    /// on Back, and All-Weapons Drive-By.
    pub lock_custom_grooming: bool,
    pub wardrobe_preview_cam: bool,
    pub strip_npc_gender_filter: u8,
    pub disable_hunger_tiredness: bool,
    pub hide_back_weapons: bool,
    pub all_weapons_driveby: bool,
    /// `v4.1.0` (`GH #90 #2`, `GH #32`): Bypass gym workout cooldowns & prevent shop/safehouse disturbance lockdowns.
    pub no_gym_cooldown: bool,
    pub prevent_shop_lockdown: bool,
    /// `v4.1.1` (`GH #98`, `GH #95`, `GH #91`): Proxy DX12 probe/late-attach opt-outs, Partner Protagonist God Mode,
    /// and Wear Appearance Head + Hair Only filter.
    pub dx12_vtable_probe: bool,
    pub late_attach_hooks: bool,
    pub partner_god_mode: bool,
    pub appearance_head_hair_only: bool,
    /// `v4.1.1` UX (`#1435`): Hold wanted level at selected star rating & freeze player cash.
    pub lock_wanted_level: bool,
    pub lock_cash: bool,
    /// `v4.2.1`: Separate Pocket Wallet pin & BuckMe Checking floor lock + rebindable/disableable Waypoint hotkey.
    pub lock_wallet: bool,
    pub lock_buckme: bool,
    pub waypoint_key_vk: u8,
    /// `v4.2.3`: Keep Protagonist on Saved NPC Outfits (`#ticket-0019`), Free Purchases (`GH #102`), Disable AFK Camera (`GH #134`).
    pub keep_protag_on_saved_npc_outfit: bool,
    pub free_purchases: bool,
    pub disable_afk_cam: bool,
}

pub const CUSTOM_KEYBIND_COUNT: usize = 10;

pub const CUSTOM_KEYBIND_INI_KEYS: [&str; CUSTOM_KEYBIND_COUNT] = [
    "ragdoll",
    "noclip",
    "godmode",
    "tp_waypoint",
    "repair_veh",
    "clean_player",
    "clear_wanted",
    "super_jump",
    "telekinesis",
    "spawn_last_veh",
];

/// Human-readable label for any Win32 virtual-key code (used in FreeCam UI & INI).
pub fn vk_name(vk: u8) -> String {
    match vk {
        0 => "None".into(),
        0x41..=0x5A => (vk as char).to_string(),
        0x30..=0x39 => (vk as char).to_string(),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x6A => "Num*".into(),
        0x6B => "Num+".into(),
        0x6D => "Num-".into(),
        0x6F => "Num/".into(),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        0x20 => "Space".into(),
        0x11 | 0xA2 | 0xA3 => "Ctrl".into(),
        0x10 | 0xA0 | 0xA1 => "Shift".into(),
        0x12 | 0xA4 | 0xA5 => "Alt".into(),
        0x09 => "Tab".into(),
        0x14 => "CapsLock".into(),
        0x26 => "Up".into(),
        0x28 => "Down".into(),
        0x25 => "Left".into(),
        0x27 => "Right".into(),
        0x21 => "PgUp".into(),
        0x22 => "PgDn".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        other => format!("0x{other:02X}"),
    }
}

/// Parses a key name (`W`, `Z`, `SPACE`, `CTRL`, `PGUP`, `F9`, `NONE`), hex (`0x57`), or decimal VK.
pub fn parse_vk_any(v: &str) -> Option<u8> {
    let s = v.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return u8::from_str_radix(hex, 16).ok();
    }
    if let Ok(n) = s.parse::<u8>() {
        return Some(n);
    }
    let up = s.to_ascii_uppercase();
    if up.len() == 1 {
        let b = up.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Some(b);
        }
    }
    match up.as_str() {
        "NONE" | "UNBOUND" | "OFF" | "DISABLED" | "FALSE" => Some(0),
        "SPACE" | "SPACEBAR" => Some(0x20),
        "CTRL" | "CONTROL" | "LCTRL" | "RCTRL" => Some(0x11),
        "SHIFT" | "LSHIFT" | "RSHIFT" => Some(0x10),
        "ALT" | "MENU" | "LALT" | "RALT" => Some(0x12),
        "TAB" => Some(0x09),
        "CAPSLOCK" | "CAPS" => Some(0x14),
        "UP" | "UPARROW" => Some(0x26),
        "DOWN" | "DOWNARROW" => Some(0x28),
        "LEFT" | "LEFTARROW" => Some(0x25),
        "RIGHT" | "RIGHTARROW" => Some(0x27),
        "PGUP" | "PAGEUP" => Some(0x21),
        "PGDN" | "PAGEDOWN" => Some(0x22),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "INS" | "INSERT" => Some(0x2D),
        "DEL" | "DELETE" => Some(0x2E),
        "NUM0" | "NUMPAD0" => Some(0x60),
        "NUM1" | "NUMPAD1" => Some(0x61),
        "NUM2" | "NUMPAD2" => Some(0x62),
        "NUM3" | "NUMPAD3" => Some(0x63),
        "NUM4" | "NUMPAD4" => Some(0x64),
        "NUM5" | "NUMPAD5" => Some(0x65),
        "NUM6" | "NUMPAD6" => Some(0x66),
        "NUM7" | "NUMPAD7" => Some(0x67),
        "NUM8" | "NUMPAD8" => Some(0x68),
        "NUM9" | "NUMPAD9" => Some(0x69),
        "NUM*" | "NUMPAD*" | "MULTIPLY" => Some(0x6A),
        "NUM+" | "NUMPAD+" | "ADD" => Some(0x6B),
        "NUM-" | "NUMPAD-" | "SUB" | "SUBTRACT" => Some(0x6D),
        "NUM/" | "NUMPAD/" | "DIV" | "DIVIDE" => Some(0x6F),
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        _ => None,
    }
}

impl Default for MenyooConfig {
    fn default() -> Self {
        let t = &THEMES[0];
        Self {
            sync_with_config: true,
            open_key_vk: 0x76, // VK_F7
            menu_pos_x: 0.0,
            menu_pos_y: 0.0,
            titlebox_globe: true,
            centre_title: true,
            centre_options: false,
            centre_breaks: true,
            gradients: t.gradients,
            rainbow_mode: t.rainbow,
            thin_line_over_footer: t.thin_line_over_footer,
            titlebox: t.titlebox,
            bg: t.bg,
            titletext: t.titletext,
            optiontext: t.optiontext,
            selectedtext: t.selectedtext,
            optionbreaks: t.optionbreaks,
            optioncount: t.optioncount,
            selectionhi: t.selectionhi,
            accent: t.accent,
            font_title: t.font_title,
            font_options: t.font_options,
            font_selection: t.font_selection,
            font_breaks: t.font_breaks,
            custom_font_path: String::new(),
            custom_header_path: String::new(),
            sound_enabled: true,
            classic_cues: false,
            sound_volume: 75,
            display_fps: false,
            display_telemetry: false,
            display_clock: false,
            display_analogue_clock: false,
            display_speedo: false,
            speedo_kph: false,
            display_compass: false,
            display_xyzh: false,
            keep_spawned_vehicles: true,
            spawn_inside_vehicle: false,
            clock_24h: true,
            cinematic_bars: false,
            crosshair_style: 0,
            show_notifications: true,
            startup_toast: true,
            show_instructional: true,
            show_description_bar: true,
            uptime_badge: false,
            quick_hotkeys: true,
            vision_preset: 0,
            vision_strength: 0.75,
            vision_exposure: 0.0,
            vision_contrast: 1.0,
            vision_saturation: 1.0,
            mouse_support: true,
            category_banners: true,
            show_previews: true,
            fps_cap_idx: 0,
            freecam_fwd_vk: 0x57,    // W
            freecam_back_vk: 0x53,   // S
            freecam_left_vk: 0x41,   // A
            freecam_right_vk: 0x44,  // D
            freecam_up_vk: 0x20,     // Space
            freecam_down_vk: 0x11,   // Ctrl
            freecam_turbo_vk: 0x10,  // Shift
            freecam_toggle_vk: 0x00, // None
            freecam_slow_vk: 0x11,   // Ctrl
            detached_cam_hotkey_vk: 0x78, // F9
            freecam_auto_hide_hud: true,
            detached_cam_qe_ud: true,
            detached_cam_pad_combo: 0, // Off (opt-in; enable RB+Left / RB+Right / LB+Right in Controls)
            waypoint_pad_combo: 0,     // Off (opt-in; enable RB+Up / LB+Down / RB+Down in Controls)
            f9_mode: 0, // 0 = Object Spooner (Classic F9), 1 = Cinematic Free Cam
            disable_all_npcs: false,
            disable_all_traffic: false,
            ped_density: 1.0,
            veh_density: 1.0,
            proxy_log_enabled: true,
            modern_ui: true,
            gravity_gun_dist: 8.5,
            gravity_gun_force: 65.0,
            gravity_gun_include_props: true,
            car_launch_speed: 85.0,
            car_launch_random: true,
            permanent_skin_enabled: false,
            permanent_skin_hash64: 0,
            disable_clone_key: false,
            plugins_enabled: true,
            controller_glyphs: 0,
            startup_preset_auto_apply: true,
            language: "en".to_owned(),
            keep_weapons_on_model_change: true,
            reveal_full_map: false,
            npc_animal_attack_hotkey: true,
            animal_jump: true,
            r3_random_voice: false,
            no_hit_reactions: false,
            block_all_game_input_while_open: true,
            pad_open_combo_enabled: true,
            pad_open_combo_mask: PAD_OPEN_COMBO_DEFAULT,
            pad_open_combo_trigger: 0,
            custom_cash_cap: CUSTOM_CASH_CAP_DEFAULT,
            custom_savings_cap: 0,
            keep_custom_cash_caps: false,
            disable_cinematic_slowmo: false,
            freecam_mouse_look: true,
            freecam_mouse_sens: 1.0,
            disable_veh_cam_autocenter: false,
            god_keep_dirt_blood: false,
            hold_crouch_prone: false,
            telekinesis_unarmed_lt: false,
            npc_health_mult: 1.0,
            custom_binds: [0u8; CUSTOM_KEYBIND_COUNT],
            coop_player_name: "Player".to_owned(),
            coop_player_uid: String::new(),
            coop_last_peer: "[::1]:7788".to_owned(),
            coop_port: 7788,
            coop_relay_addr: "127.0.0.1:27019".to_owned(),
            coop_auto_tp_host: true,
            coop_accept_summons: true,
            coop_friendly_fire: false,
            coop_story_sync: true,
            coop_show_compass: true,
            coop_show_chat: true,
            coop_show_session_bar: true,
            coop_show_minimap_blips: true,
            coop_show_killfeed: true,
            coop_lobby_public: false,
            coop_lobby_name: "Metro Free-Roam".to_owned(),
            coop_room_password: String::new(),
            coop_lobby_max_players: 8,
            coop_story_party_size: 2,
            coop_fair_play: false,
            native_fp_profiles: [FpScenarioProfile::NATIVE_DEFAULT; FP_SCENARIO_COUNT],
            custom_fp_profiles: [FpScenarioProfile::CUSTOM_DEFAULT; FP_SCENARIO_COUNT],
            fp_blend_speed: 10.0,
            veh_cam_shift_enabled: false,
            veh_cam_brake_shift: 0.22,
            veh_cam_accel_shift: 0.14,
            veh_cam_shift_damping: 1.0,
            veh_cam_shift_3p: true,
            menu_scale: 1.0,
            ui_render_res_mode: 0,
            crisp_4k_mode: 0,
            aspect_safe_ui: true,
            hdr_ui_nits: 200,
            no_recoil_perfect_acc: false,
            dismember_filter_mode: 0,
            infinite_fuel: false,
            carry_dismembered_corpses: false,
            first_person_in_vehicle_only: false,
            separate_protag_body_profiles: true,
            body_profiles: [BodyProfileConfig::DEFAULT; BODY_PROFILE_COUNT],
            disable_vignette: false,
            disable_dof: false,
            disable_lens_flare: false,
            tp_cam_enabled: false,
            tp_cam_offset_x: 0.0,
            tp_cam_offset_y: 0.0,
            tp_cam_offset_z: 0.0,
            tp_cam_auto_pause_aim_scope: true,
            third_person_fov: 0.0,
            persistent: PersistentOptions::default(),
            snow_coverage: 0.0,
            big_minimap: false,
            radar_zoom_scale: 1.0,
            veh_infinite_nitro: false,
            controller_support: true,
            controller_passthrough_while_open: false,
            disable_pad_shortcuts: false,
            remember_last_menu: false,
            speedo_in_vehicle_only: false,
            speedo_in_fp: true,
            fp_body_mode: 0,
            auto_weather_cycle: false,
            auto_weather_interval_secs: 300,
            auto_claim_spawned_vehicle: false,
            coop_npc_sync_cap: 12,
            coop_veh_sync_cap: 16,
            coop_relay_region: "auto".to_owned(),
            coop_story_sync_wanted: false,
            coop_recent_relays: Vec::new(),
            karma_pin_enabled: false,
            karma_pin_score: 0.0,
            developer_mode: false,
            manual_trans_pad_toggle: false,
            native_fp_fov_deg: 0.0,
            fp_pad_toggle: false,
            lock_custom_grooming: false,
            wardrobe_preview_cam: false,
            strip_npc_gender_filter: 0,
            disable_hunger_tiredness: false,
            hide_back_weapons: false,
            all_weapons_driveby: false,
            no_gym_cooldown: false,
            prevent_shop_lockdown: false,
            dx12_vtable_probe: true,
            late_attach_hooks: true,
            partner_god_mode: false,
            appearance_head_hair_only: false,
            lock_wanted_level: false,
            lock_cash: false,
            lock_wallet: false,
            lock_buckme: false,
            waypoint_key_vk: 0x75, // VK_F6
            keep_protag_on_saved_npc_outfit: true,
            free_purchases: false,
            disable_afk_cam: false,
        }
    }
}

impl MenyooConfig {
    pub fn apply_theme(&mut self, theme: &MenyooTheme) {
        self.gradients = theme.gradients;
        self.rainbow_mode = theme.rainbow;
        self.thin_line_over_footer = theme.thin_line_over_footer;
        self.titlebox = theme.titlebox;
        self.bg = theme.bg;
        self.titletext = theme.titletext;
        self.optiontext = theme.optiontext;
        self.selectedtext = theme.selectedtext;
        self.optionbreaks = theme.optionbreaks;
        self.optioncount = theme.optioncount;
        self.selectionhi = theme.selectionhi;
        self.accent = theme.accent;
        self.font_title = theme.font_title;
        self.font_options = theme.font_options;
        self.font_selection = theme.font_selection;
        self.font_breaks = theme.font_breaks;
    }

    pub fn matches_theme(&self, theme: &MenyooTheme) -> bool {
        self.gradients == theme.gradients
            && self.rainbow_mode == theme.rainbow
            && self.thin_line_over_footer == theme.thin_line_over_footer
            && self.titlebox == theme.titlebox
            && self.bg == theme.bg
            && self.titletext == theme.titletext
            && self.optiontext == theme.optiontext
            && self.selectedtext == theme.selectedtext
            && self.optionbreaks == theme.optionbreaks
            && self.optioncount == theme.optioncount
            && self.selectionhi == theme.selectionhi
            && self.font_title == theme.font_title
            && self.font_options == theme.font_options
    }

    pub fn open_key_label(&self) -> &'static str {
        OPEN_KEYS
            .iter()
            .find(|&&(_, vk)| vk == self.open_key_vk)
            .map_or("F7", |&(label, _)| label)
    }

    pub fn waypoint_key_label(&self) -> &'static str {
        WAYPOINT_KEYS
            .iter()
            .find(|&&(_, vk)| vk == self.waypoint_key_vk)
            .map_or("F6 (Default)", |&(label, _)| label)
    }

    pub fn open_key_short(&self) -> &'static str {
        match self.open_key_vk {
            0x70 => "F1",
            0x71 => "F2",
            0x72 => "F3",
            0x73 => "F4",
            0x74 => "F5",
            0x75 => "F6",
            0x76 => "F7",
            0x77 => "F8",
            0x78 => "F9",
            0x79 => "F10",
            0x7A => "F11",
            0x7B => "F12",
            0x2D => "INS",
            0x24 => "HOME",
            0x23 => "END",
            0x6A => "NUM*",
            _ => "KEY",
        }
    }

    pub fn controller_glyphs_label(&self) -> &'static str {
        match self.controller_glyphs {
            1 => "Xbox",
            2 => "PlayStation (PS5)",
            _ => "Auto",
        }
    }

    pub fn controller_glyphs_ini(&self) -> &'static str {
        match self.controller_glyphs {
            1 => "xbox",
            2 => "playstation",
            _ => "auto",
        }
    }

    pub const fn ui_render_res_label(&self) -> &'static str {
        match self.ui_render_res_mode {
            1 => "1080p",
            2 => "1440p (1.33x)",
            3 => "4K (2.0x)",
            _ => "Native (Auto)",
        }
    }

    pub const fn ui_render_res_ini(&self) -> &'static str {
        match self.ui_render_res_mode {
            1 => "1080p",
            2 => "1440p",
            3 => "4k",
            _ => "auto",
        }
    }

    /// Resolves the physical 16:9 UI canvas dimensions `(phys_w, phys_h)` for the active display
    /// resolution `(sc_w, sc_h)` and user `ui_render_res_mode` (`#40` Native DPI 1440p/4K!).
    /// - `0 = Native DPI (Auto)`: `>= 2160p -> 3840x2160`, `>= 1400p -> 2560x1440`, else `1920x1080`.
    /// - `1 = 1080p Classic`: `1920x1080`
    /// - `2 = 1440p Crisp`: `2560x1440`
    /// - `3 = 4K Ultra`: `3840x2160`
    #[inline]
    pub const fn resolve_target_canvas_dims(sc_w: u32, sc_h: u32, mode: u8) -> (usize, usize) {
        let _ = sc_w;
        match mode {
            1 => (1920, 1080),
            2 => (2560, 1440),
            3 => (3840, 2160),
            _ => {
                if sc_h >= 2160 {
                    (3840, 2160)
                } else if sc_h >= 1400 {
                    (2560, 1440)
                } else {
                    (1920, 1080)
                }
            }
        }
    }

    pub const fn crisp_4k_label(&self) -> &'static str {
        match self.crisp_4k_mode {
            1 => "Always ON",
            2 => "OFF",
            _ => "Auto (>1080p)",
        }
    }

    pub const fn crisp_4k_ini(&self) -> &'static str {
        match self.crisp_4k_mode {
            1 => "on",
            2 => "off",
            _ => "auto",
        }
    }

    fn parse_vk(v: &str) -> Option<u8> {
        let s = v.trim();
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            return u8::from_str_radix(hex, 16).ok().filter(|&k| k != 0);
        }
        if let Ok(n) = s.parse::<u8>() {
            return (n != 0).then_some(n);
        }
        match s.to_ascii_uppercase().as_str() {
            "F1" => Some(0x70),
            "F2" => Some(0x71),
            "F3" => Some(0x72),
            "F4" => Some(0x73),
            "F5" => Some(0x74),
            "F6" => Some(0x75),
            "F7" => Some(0x76),
            "F8" => Some(0x77),
            "F9" => Some(0x78),
            "F10" => Some(0x79),
            "F11" => Some(0x7A),
            "F12" => Some(0x7B),
            "INS" | "INSERT" => Some(0x2D),
            "HOME" => Some(0x24),
            "END" => Some(0x23),
            "NUM*" | "MULTIPLY" | "NUMPAD*" => Some(0x6A),
            _ => None,
        }
    }

    pub fn load(dir: &Path) -> Self {
        let path = dir.join("menyooConfig.ini");
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        Self::parse_ini(&text)
    }

    pub fn parse_ini(text: &str) -> Self {
        let mut cfg = Self::default();
        let mut section = String::new();
        // Strip UTF-8 BOM (`\u{FEFF}`) written by Windows Notepad / PowerShell 5.1 `Set-Content -Encoding UTF8`
        // so `[settings]` on line 1 is never silently ignored!
        for raw in text.trim_start_matches('\u{FEFF}').lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                section = s.trim().to_ascii_lowercase();
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            let b = || matches!(v, "1" | "true" | "True" | "TRUE");
            match (section.as_str(), k) {
                ("settings", "sync_with_config_at_intervals") => cfg.sync_with_config = b(),
                ("settings", "open_key") | ("settings", "startup_key") | ("", "open_key") | ("", "startup_key") => {
                    if let Some(vk) = Self::parse_vk(v) {
                        cfg.open_key_vk = vk;
                    }
                }
                ("settings", "waypoint_key") | ("settings", "teleport_waypoint_key") | ("controls", "waypoint_key") | ("", "waypoint_key") => {
                    let up = v.trim().to_ascii_uppercase();
                    if matches!(up.as_str(), "0" | "0X0" | "0X00" | "NONE" | "OFF" | "DISABLED" | "FALSE") {
                        cfg.waypoint_key_vk = 0;
                    } else if let Some(vk) = Self::parse_vk(v) {
                        cfg.waypoint_key_vk = vk;
                    }
                }
                ("settings", "menuPosX") => {
                    if let Ok(x) = v.parse::<f32>()
                        && x.is_finite()
                    {
                        cfg.menu_pos_x = x.clamp(-0.055, 0.72);
                    }
                }
                ("settings", "menuPosY") => {
                    if let Ok(y) = v.parse::<f32>()
                        && y.is_finite()
                    {
                        cfg.menu_pos_y = y.clamp(-0.065, 0.55);
                    }
                }
                ("settings", "Titlebox_Globe") => cfg.titlebox_globe = b(),
                ("settings", "centre_title") | ("settings", "center_title") => cfg.centre_title = b(),
                ("settings", "centre_options") | ("settings", "center_options") => cfg.centre_options = b(),
                ("settings", "centre_breaks") | ("settings", "center_breaks") => cfg.centre_breaks = b(),
                ("settings", "sounds") => cfg.sound_enabled = b(),
                ("settings", "button_instructions") => cfg.show_instructional = b(),
                ("settings", "rainbow_theme") => cfg.rainbow_mode = b(),
                ("settings", "display_fps") => cfg.display_fps = b(),
                ("settings", "display_telemetry") => cfg.display_telemetry = b(),
                ("settings", "display_clock") => cfg.display_clock = b(),
                ("settings", "display_xyzh") => cfg.display_xyzh = b(),
                // Never restore `cinematic_bars = true` across restarts so users never get stuck with black bars.
                ("settings", "cinematic_bars") => cfg.cinematic_bars = false,
                ("settings", "mouse_support") => cfg.mouse_support = b(),
                ("settings", "category_banners") => cfg.category_banners = b(),
                ("settings", "show_previews") => cfg.show_previews = b(),
                ("colours", "gradients") => cfg.gradients = b(),
                ("colours", "rainbow_mode") => cfg.rainbow_mode = b(),
                ("colours", "thin_line_over_footer") => cfg.thin_line_over_footer = b(),
                ("colours", "titlebox_R") => parse_u8(v, &mut cfg.titlebox.r),
                ("colours", "titlebox_G") => parse_u8(v, &mut cfg.titlebox.g),
                ("colours", "titlebox_B") => parse_u8(v, &mut cfg.titlebox.b),
                ("colours", "titlebox_A") => parse_u8(v, &mut cfg.titlebox.a),
                ("colours", "BG_R") => parse_u8(v, &mut cfg.bg.r),
                ("colours", "BG_G") => parse_u8(v, &mut cfg.bg.g),
                ("colours", "BG_B") => parse_u8(v, &mut cfg.bg.b),
                ("colours", "BG_A") => parse_u8(v, &mut cfg.bg.a),
                ("colours", "titletext_R") => parse_u8(v, &mut cfg.titletext.r),
                ("colours", "titletext_G") => parse_u8(v, &mut cfg.titletext.g),
                ("colours", "titletext_B") => parse_u8(v, &mut cfg.titletext.b),
                ("colours", "titletext_A") => parse_u8(v, &mut cfg.titletext.a),
                ("colours", "optiontext_R") => parse_u8(v, &mut cfg.optiontext.r),
                ("colours", "optiontext_G") => parse_u8(v, &mut cfg.optiontext.g),
                ("colours", "optiontext_B") => parse_u8(v, &mut cfg.optiontext.b),
                ("colours", "optiontext_A") => parse_u8(v, &mut cfg.optiontext.a),
                ("colours", "selectedtext_R") => parse_u8(v, &mut cfg.selectedtext.r),
                ("colours", "selectedtext_G") => parse_u8(v, &mut cfg.selectedtext.g),
                ("colours", "selectedtext_B") => parse_u8(v, &mut cfg.selectedtext.b),
                ("colours", "selectedtext_A") => parse_u8(v, &mut cfg.selectedtext.a),
                ("colours", "optionbreaks_R") => parse_u8(v, &mut cfg.optionbreaks.r),
                ("colours", "optionbreaks_G") => parse_u8(v, &mut cfg.optionbreaks.g),
                ("colours", "optionbreaks_B") => parse_u8(v, &mut cfg.optionbreaks.b),
                ("colours", "optionbreaks_A") => parse_u8(v, &mut cfg.optionbreaks.a),
                ("colours", "optioncount_R") => parse_u8(v, &mut cfg.optioncount.r),
                ("colours", "optioncount_G") => parse_u8(v, &mut cfg.optioncount.g),
                ("colours", "optioncount_B") => parse_u8(v, &mut cfg.optioncount.b),
                ("colours", "optioncount_A") => parse_u8(v, &mut cfg.optioncount.a),
                ("colours", "selectionhi_R") => parse_u8(v, &mut cfg.selectionhi.r),
                ("colours", "selectionhi_G") => parse_u8(v, &mut cfg.selectionhi.g),
                ("colours", "selectionhi_B") => parse_u8(v, &mut cfg.selectionhi.b),
                ("colours", "selectionhi_A") => parse_u8(v, &mut cfg.selectionhi.a),
                ("colours", "accent_R") => parse_u8(v, &mut cfg.accent.r),
                ("colours", "accent_G") => parse_u8(v, &mut cfg.accent.g),
                ("colours", "accent_B") => parse_u8(v, &mut cfg.accent.b),
                ("fonts", "title") => {
                    if let Ok(id) = v.parse::<u8>() {
                        cfg.font_title = MenuFont::from_id(id);
                    }
                }
                ("fonts", "options") => {
                    if let Ok(id) = v.parse::<u8>() {
                        cfg.font_options = MenuFont::from_id(id);
                    }
                }
                ("fonts", "selection") => {
                    if let Ok(id) = v.parse::<u8>() {
                        cfg.font_selection = MenuFont::from_id(id);
                    }
                }
                ("fonts", "breaks") => {
                    if let Ok(id) = v.parse::<u8>() {
                        cfg.font_breaks = MenuFont::from_id(id);
                    }
                }
                ("fonts", "custom_font_path")
                | ("display", "custom_font_path")
                | ("settings", "custom_font_path")
                | ("", "custom_font_path") => {
                    cfg.custom_font_path = sanitize_custom_font_path(v);
                }
                ("audio", "enabled") => cfg.sound_enabled = b(),
                ("audio", "classic_cues") => cfg.classic_cues = b(),
                ("audio", "volume") => {
                    if let Ok(vol) = v.parse::<u32>() {
                        cfg.sound_volume = vol.min(100);
                    }
                }
                ("hud", "display_fps") => cfg.display_fps = b(),
                ("hud", "display_telemetry") => cfg.display_telemetry = b(),
                ("hud", "display_clock") => cfg.display_clock = b(),
                ("hud", "display_analogue_clock") => cfg.display_analogue_clock = b(),
                ("hud", "display_speedo") => cfg.display_speedo = b(),
                ("hud", "speedo_kph") => cfg.speedo_kph = b(),
                ("hud", "display_compass") => cfg.display_compass = b(),
                ("hud", "display_xyzh") => cfg.display_xyzh = b(),
                ("settings", "keep_spawned_vehicles") => cfg.keep_spawned_vehicles = b(),
                ("settings", "spawn_inside_vehicle") => cfg.spawn_inside_vehicle = b(),
                ("hud", "clock_24h") => cfg.clock_24h = b(),
                // Never restore `cinematic_bars = true` across restarts so users never get stuck with black bars.
                ("hud", "cinematic_bars") => cfg.cinematic_bars = false,
                ("hud", "crosshair_style") => {
                    if let Ok(idx) = v.parse::<usize>() {
                        cfg.crosshair_style = idx.min(3);
                    }
                }
                ("hud", "show_notifications") => cfg.show_notifications = b(),
                ("hud", "startup_toast")
                | ("settings", "startup_toast")
                | ("", "startup_toast") => cfg.startup_toast = b(),
                ("hud", "show_instructional") => cfg.show_instructional = b(),
                ("hud", "show_description_bar") => cfg.show_description_bar = b(),
                ("hud", "uptime_badge") => cfg.uptime_badge = b(),
                ("hud", "big_minimap") | ("settings", "big_minimap") => cfg.big_minimap = b(),
                ("hud", "radar_zoom_scale") | ("settings", "radar_zoom_scale") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.radar_zoom_scale = val.clamp(0.25, 4.0);
                    }
                }
                ("settings", "quick_hotkeys") => cfg.quick_hotkeys = b(),
                ("freecam", "forward") => if let Some(vk) = parse_vk_any(v) { cfg.freecam_fwd_vk = vk; },
                ("freecam", "backward") => if let Some(vk) = parse_vk_any(v) { cfg.freecam_back_vk = vk; },
                ("freecam", "left") => if let Some(vk) = parse_vk_any(v) { cfg.freecam_left_vk = vk; },
                ("freecam", "right") => if let Some(vk) = parse_vk_any(v) { cfg.freecam_right_vk = vk; },
                ("freecam", "up") => if let Some(vk) = parse_vk_any(v) { cfg.freecam_up_vk = vk; },
                ("freecam", "down") => if let Some(vk) = parse_vk_any(v) { cfg.freecam_down_vk = vk; },
                ("freecam", "turbo") => if let Some(vk) = parse_vk_any(v) { cfg.freecam_turbo_vk = vk; },
                ("freecam", "toggle") => if let Some(vk) = parse_vk_any(v) { cfg.freecam_toggle_vk = vk; },
                ("freecam", "slow") | ("camera", "freecam_slow_vk") => {
                    if let Some(vk) = parse_vk_any(v) {
                        cfg.freecam_slow_vk = vk;
                    }
                }
                ("freecam", "detached_cam_hotkey")
                | ("freecam", "detached_cam_hotkey_vk")
                | ("freecam", "spooner_hotkey")
                | ("freecam", "f9_hotkey")
                | ("camera", "detached_cam_hotkey")
                | ("camera", "detached_cam_hotkey_vk")
                | ("camera", "spooner_hotkey")
                | ("camera", "f9_hotkey")
                | ("settings", "detached_cam_hotkey")
                | ("settings", "detached_cam_hotkey_vk")
                | ("settings", "spooner_hotkey")
                | ("settings", "f9_hotkey")
                | ("controls", "detached_cam_hotkey")
                | ("controls", "detached_cam_hotkey_vk")
                | ("controls", "spooner_hotkey")
                | ("controls", "f9_hotkey")
                | ("spooner", "detached_cam_hotkey")
                | ("spooner", "detached_cam_hotkey_vk")
                | ("spooner", "spooner_hotkey")
                | ("spooner", "f9_hotkey")
                | ("keybinds", "detached_cam_hotkey")
                | ("keybinds", "detached_cam_hotkey_vk")
                | ("keybinds", "spooner_hotkey")
                | ("keybinds", "f9_hotkey")
                | ("", "detached_cam_hotkey")
                | ("", "detached_cam_hotkey_vk")
                | ("", "spooner_hotkey")
                | ("", "f9_hotkey") => {
                    let t = v.trim().to_ascii_uppercase();
                    if matches!(
                        t.as_str(),
                        "NONE" | "OFF" | "0" | "0X0" | "0X00" | "DISABLED" | "UNBOUND" | "FALSE"
                    ) {
                        cfg.detached_cam_hotkey_vk = 0;
                    } else if let Some(vk) = parse_vk_any(v) {
                        cfg.detached_cam_hotkey_vk = vk;
                    }
                }
                ("freecam", "auto_hide_hud") | ("camera", "freecam_auto_hide_hud") => {
                    cfg.freecam_auto_hide_hud = b();
                }
                ("freecam", "qe_ud")
                | ("freecam", "detached_cam_qe_ud")
                | ("camera", "detached_cam_qe_ud") => {
                    cfg.detached_cam_qe_ud = b();
                }
                ("freecam", "pad_combo")
                | ("freecam", "detached_cam_pad_combo")
                | ("camera", "detached_cam_pad_combo")
                | ("controls", "detached_cam_pad_combo") => {
                    let lv = v.trim().to_ascii_lowercase().replace([' ', '-'], "");
                    cfg.detached_cam_pad_combo = match lv.as_str() {
                        "0" | "off" | "none" | "disabled" => 0,
                        "1" | "rb_left" | "rb+left" | "rb+dpadleft" | "r1_left" | "r1+left" => 1,
                        "2" | "rb_right" | "rb+right" | "rb+dpadright" | "r1_right" | "r1+right" => 2,
                        "3" | "lb_right" | "lb+right" | "lb+dpadright" | "l1_right" | "l1+right" => 3,
                        _ => lv
                            .parse::<u8>()
                            .map(|n| n.min(3))
                            .unwrap_or(cfg.detached_cam_pad_combo),
                    };
                }
                ("freecam", "f9_mode")
                | ("camera", "f9_mode")
                | ("spooner", "f9_mode")
                | ("settings", "f9_mode") => {
                    let lv = v.trim().to_ascii_lowercase().replace([' ', '-'], "_");
                    cfg.f9_mode = match lv.as_str() {
                        "0" | "spooner" | "object_spooner" | "classic" => 0,
                        "1" | "freecam" | "cinematic" | "cinematic_freecam" | "photo" => 1,
                        _ => lv.parse::<u8>().map(|n| n.min(1)).unwrap_or(cfg.f9_mode),
                    };
                }
                ("settings", "proxy_log_enabled")
                | ("settings", "proxy_log")
                | ("debug", "proxy_log_enabled")
                | ("", "proxy_log_enabled") => cfg.proxy_log_enabled = b(),
                ("settings", "modern_ui")
                | ("colours", "modern_ui")
                | ("", "modern_ui") => cfg.modern_ui = b(),
                ("world", "disable_all_npcs")
                | ("population", "disable_all_npcs")
                | ("settings", "disable_all_npcs")
                | ("", "disable_all_npcs") => cfg.disable_all_npcs = b(),
                ("world", "disable_all_traffic")
                | ("population", "disable_all_traffic")
                | ("settings", "disable_all_traffic")
                | ("", "disable_all_traffic") => cfg.disable_all_traffic = b(),
                ("world", "ped_density")
                | ("population", "ped_density")
                | ("settings", "ped_density")
                | ("", "ped_density") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.ped_density = val.clamp(0.0, 3.0);
                    }
                }
                ("world", "veh_density")
                | ("population", "veh_density")
                | ("settings", "veh_density")
                | ("", "veh_density") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.veh_density = val.clamp(0.0, 3.0);
                    }
                }
                ("world", "snow_coverage") | ("settings", "snow_coverage") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.snow_coverage = val.clamp(0.0, 1.0);
                    }
                }
                ("weapons", "gravity_gun_dist") | ("settings", "gravity_gun_dist") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.gravity_gun_dist = val.clamp(4.0, 25.0);
                    }
                }
                ("weapons", "gravity_gun_force") | ("settings", "gravity_gun_force") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.gravity_gun_force = val.clamp(25.0, 150.0);
                    }
                }
                ("weapons", "gravity_gun_include_props")
                | ("settings", "gravity_gun_include_props") => {
                    cfg.gravity_gun_include_props = b();
                }
                ("weapons", "car_launch_speed") | ("settings", "car_launch_speed") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.car_launch_speed = val.clamp(40.0, 150.0);
                    }
                }
                ("weapons", "car_launch_random") | ("settings", "car_launch_random") => {
                    cfg.car_launch_random = b();
                }
                ("weapons", "no_recoil_perfect_acc")
                | ("gameplay", "no_recoil_perfect_acc")
                | ("settings", "no_recoil_perfect_acc") => {
                    cfg.no_recoil_perfect_acc = b();
                }
                ("weapons", "dismember_filter_mode")
                | ("gameplay", "dismember_filter_mode")
                | ("settings", "dismember_filter_mode") => {
                    match v.trim().to_ascii_lowercase().as_str() {
                        "0" | "all" => cfg.dismember_filter_mode = 0,
                        "1" | "heavy" | "heavy_shotguns" => cfg.dismember_filter_mode = 1,
                        "2" | "limbs" | "no_head" => cfg.dismember_filter_mode = 2,
                        other => {
                            if let Ok(m) = other.parse::<u8>() {
                                cfg.dismember_filter_mode = m.min(2);
                            }
                        }
                    }
                }
                ("player", "permanent_skin_enabled")
                | ("settings", "permanent_skin_enabled") => {
                    cfg.permanent_skin_enabled = b();
                }
                ("player", "permanent_skin_hash64") | ("settings", "permanent_skin_hash64") => {
                    let s = v.trim();
                    let parsed = if let Some(hex) =
                        s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"))
                    {
                        u64::from_str_radix(hex, 16).ok()
                    } else {
                        s.parse::<u64>().ok()
                    };
                    if let Some(h) = parsed {
                        cfg.permanent_skin_hash64 = h;
                    }
                }
                ("player", "separate_protag_body_profiles")
                | ("settings", "separate_protag_body_profiles") => {
                    cfg.separate_protag_body_profiles = b();
                }
                ("player", "lock_custom_grooming")
                | ("gameplay", "lock_custom_grooming")
                | ("settings", "lock_custom_grooming") => {
                    cfg.lock_custom_grooming = b();
                }
                ("player", "disable_hunger_tiredness")
                | ("gameplay", "disable_hunger_tiredness")
                | ("settings", "disable_hunger_tiredness") => {
                    cfg.disable_hunger_tiredness = b();
                }
                ("player", "strip_npc_gender_filter")
                | ("world", "strip_npc_gender_filter")
                | ("gameplay", "strip_npc_gender_filter")
                | ("settings", "strip_npc_gender_filter") => {
                    cfg.strip_npc_gender_filter = match v.trim().to_ascii_lowercase().as_str() {
                        "1" | "f" | "female" | "female_only" => 1,
                        "2" | "m" | "male" | "male_only" => 2,
                        raw => raw.parse::<u8>().map(|n| n.min(2)).unwrap_or(0),
                    };
                }
                ("weapons", "hide_back_weapons")
                | ("gameplay", "hide_back_weapons")
                | ("settings", "hide_back_weapons") => {
                    cfg.hide_back_weapons = b();
                }
                ("weapons", "all_weapons_driveby")
                | ("gameplay", "all_weapons_driveby")
                | ("settings", "all_weapons_driveby") => {
                    cfg.all_weapons_driveby = b();
                }
                ("player", pk) if pk.starts_with("body_profile_") => {
                    if let Some(rest) = pk.strip_prefix("body_profile_") {
                        for (idx, &slug) in BODY_PROFILE_SLUGS.iter().enumerate() {
                            if let Some(field) = rest.strip_prefix(slug).and_then(|r| r.strip_prefix('_')) {
                                let slot = &mut cfg.body_profiles[idx];
                                match field {
                                    "height_cm" => {
                                        if let Ok(cm) = v.trim().parse::<u32>() {
                                            slot.height_cm = sanitize_body_height_cm(cm);
                                        }
                                    }
                                    "fat" => {
                                        if let Ok(val) = v.trim().parse::<f32>() && val.is_finite() {
                                            slot.fat = val.clamp(-1.0, 1.0);
                                        }
                                    }
                                    "muscle" => {
                                        if let Ok(val) = v.trim().parse::<f32>() && val.is_finite() {
                                            slot.muscle = val.clamp(-0.5, 1.0);
                                        }
                                    }
                                    "muscle_def" => {
                                        if let Ok(val) = v.trim().parse::<f32>() && val.is_finite() {
                                            slot.muscle_def = val.clamp(0.0, 1.5);
                                        }
                                    }
                                    "scale" => {
                                        if let Ok(val) = v.trim().parse::<f32>() && val.is_finite() {
                                            slot.scale = val.clamp(0.50, 2.00);
                                        }
                                    }
                                    _ => {}
                                }
                                break;
                            }
                        }
                    }
                }
                ("vehicle", "disable_clone_key") | ("settings", "disable_clone_key") => {
                    cfg.disable_clone_key = b();
                }
                ("vehicle", "infinite_fuel")
                | ("gameplay", "infinite_fuel")
                | ("settings", "infinite_fuel") => {
                    cfg.infinite_fuel = b();
                }
                ("vehicle", "infinite_nitro")
                | ("vehicle", "veh_infinite_nitro")
                | ("gameplay", "infinite_nitro")
                | ("settings", "infinite_nitro") => {
                    cfg.veh_infinite_nitro = b();
                }
                ("vehicle", "manual_trans_pad_toggle")
                | ("gameplay", "manual_trans_pad_toggle")
                | ("controls", "manual_trans_pad_toggle")
                | ("settings", "manual_trans_pad_toggle") => {
                    cfg.manual_trans_pad_toggle = b();
                }
                ("plugins", "enabled")
                | ("plugins", "plugins_enabled")
                | ("settings", "plugins_enabled")
                | ("", "plugins_enabled") => {
                    cfg.plugins_enabled = b();
                }
                ("controls", "controller_glyphs")
                | ("settings", "controller_glyphs")
                | ("", "controller_glyphs") => {
                    cfg.controller_glyphs = match v.trim().to_ascii_lowercase().as_str() {
                        "1" | "xbox" | "xinput" => 1,
                        "2" | "playstation" | "ps" | "ps4" | "ps5" | "dualsense" => 2,
                        _ => 0,
                    };
                }
                ("startup_preset", "auto_apply")
                | ("settings", "startup_preset_auto_apply")
                | ("", "startup_preset_auto_apply") => {
                    cfg.startup_preset_auto_apply = b();
                }
                ("ui", "language") | ("settings", "language") | ("", "language") => {
                    let lang: String = v
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
                    if !lang.is_empty() && lang.len() <= 24 {
                        cfg.language = lang;
                    }
                }
                ("gameplay", "keep_weapons_on_model_change")
                | ("settings", "keep_weapons_on_model_change")
                | ("", "keep_weapons_on_model_change") => {
                    cfg.keep_weapons_on_model_change = b();
                }
                ("world", "reveal_full_map")
                | ("settings", "reveal_full_map")
                | ("", "reveal_full_map") => {
                    cfg.reveal_full_map = b();
                }
                ("gameplay", "npc_animal_attack_hotkey")
                | ("settings", "npc_animal_attack_hotkey") => {
                    cfg.npc_animal_attack_hotkey = b();
                }
                ("gameplay", "animal_jump") | ("settings", "animal_jump") => {
                    cfg.animal_jump = b();
                }
                ("gameplay", "r3_random_voice") | ("settings", "r3_random_voice") => {
                    cfg.r3_random_voice = b();
                }
                ("gameplay", "no_hit_reactions")
                | ("player", "no_hit_reactions")
                | ("settings", "no_hit_reactions") => {
                    cfg.no_hit_reactions = b();
                }
                ("settings", "block_all_game_input_while_open")
                | ("gameplay", "block_all_game_input_while_open")
                | ("controls", "block_all_game_input_while_open")
                | ("", "block_all_game_input_while_open")
                | ("settings", "block_all_game_input")
                | ("gameplay", "block_all_game_input")
                | ("controls", "block_all_game_input")
                | ("", "block_all_game_input") => {
                    cfg.block_all_game_input_while_open = b();
                }
                ("controls", "pad_open_combo_enabled")
                | ("settings", "pad_open_combo_enabled")
                | ("", "pad_open_combo_enabled") => {
                    cfg.pad_open_combo_enabled = b();
                }
                ("controls", "pad_open_combo_mask")
                | ("settings", "pad_open_combo_mask")
                | ("", "pad_open_combo_mask") => {
                    let s = v.trim();
                    let parsed = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        s.parse::<u32>().ok()
                    };
                    if let Some(m) = parsed {
                        cfg.pad_open_combo_mask = sanitize_pad_open_combo_mask(m);
                    }
                }
                ("controls", "pad_open_combo_trigger")
                | ("settings", "pad_open_combo_trigger")
                | ("", "pad_open_combo_trigger") => {
                    let s = v.trim();
                    let parsed = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        s.parse::<u32>().ok()
                    };
                    if let Some(t) = parsed {
                        cfg.pad_open_combo_trigger = t & PAD_OPEN_COMBO_VALID_BITS;
                    }
                }
                ("gameplay", "custom_cash_cap")
                | ("player", "custom_cash_cap")
                | ("cheats", "custom_cash_cap")
                | ("", "custom_cash_cap") => {
                    if let Ok(val) = v.trim().replace(',', "").parse::<i64>() {
                        cfg.custom_cash_cap = val.clamp(CUSTOM_CASH_CAP_MIN, CUSTOM_CASH_CAP_MAX);
                    }
                }
                ("gameplay", "custom_savings_cap")
                | ("player", "custom_savings_cap")
                | ("", "custom_savings_cap") => {
                    let clean = v.trim().replace(',', "");
                    if clean == "0" || clean.eq_ignore_ascii_case("auto") || clean.eq_ignore_ascii_case("follow") {
                        cfg.custom_savings_cap = 0;
                    } else if let Ok(val) = clean.parse::<i64>() {
                        cfg.custom_savings_cap = if val <= 0 {
                            0
                        } else {
                            val.clamp(CUSTOM_CASH_CAP_MIN, CUSTOM_CASH_CAP_MAX)
                        };
                    }
                }
                ("gameplay", "keep_custom_cash_caps")
                | ("player", "keep_custom_cash_caps")
                | ("", "keep_custom_cash_caps") => {
                    cfg.keep_custom_cash_caps = b();
                }
                ("gameplay", "disable_cinematic_slowmo")
                | ("settings", "disable_cinematic_slowmo")
                | ("", "disable_cinematic_slowmo") => {
                    cfg.disable_cinematic_slowmo = b();
                }
                ("camera", "freecam_mouse_look")
                | ("freecam", "mouse_look")
                | ("settings", "freecam_mouse_look") => {
                    cfg.freecam_mouse_look = b();
                }
                ("camera", "freecam_mouse_sens")
                | ("freecam", "mouse_sens")
                | ("settings", "freecam_mouse_sens") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.freecam_mouse_sens = val.clamp(0.2, 3.0);
                    }
                }
                ("camera", "disable_veh_cam_autocenter")
                | ("vehicle", "disable_veh_cam_autocenter")
                | ("settings", "disable_veh_cam_autocenter")
                | ("", "disable_veh_cam_autocenter") => {
                    cfg.disable_veh_cam_autocenter = b();
                }
                ("gameplay", "god_keep_dirt_blood") | ("player", "god_keep_dirt_blood") => {
                    cfg.god_keep_dirt_blood = b();
                }
                ("gameplay", "hold_crouch_prone") | ("player", "hold_crouch_prone") => {
                    cfg.hold_crouch_prone = b();
                }
                ("gameplay", "telekinesis_unarmed_lt") | ("player", "telekinesis_unarmed_lt") => {
                    cfg.telekinesis_unarmed_lt = b();
                }
                ("gameplay", "carry_dismembered_corpses")
                | ("player", "carry_dismembered_corpses")
                | ("settings", "carry_dismembered_corpses") => {
                    cfg.carry_dismembered_corpses = b();
                }
                ("gameplay", "npc_health_mult") | ("world", "npc_health_mult") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.npc_health_mult = val.clamp(1.0, 10.0);
                    }
                }
                ("keybinds", kb) => {
                    if let Some(idx) = CUSTOM_KEYBIND_INI_KEYS.iter().position(|&k| k == kb)
                        && let Some(vk) = parse_vk_any(v)
                    {
                        cfg.custom_binds[idx] = vk;
                    }
                }
                ("coop", "player_name") => {
                    let n: String = v
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
                    if !n.is_empty() && n.len() <= 24 {
                        cfg.coop_player_name = n;
                    }
                }
                ("coop", "player_uid") | ("settings", "coop_player_uid") => {
                    let uid = sanitize_coop_player_uid(v);
                    if !uid.is_empty() {
                        cfg.coop_player_uid = uid;
                    }
                }
                ("coop", "last_peer") => {
                    let p: String = v
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
                    if !p.is_empty() && p.len() <= 96 {
                        cfg.coop_last_peer = p;
                    }
                }
                ("coop", "port") => {
                    if let Ok(port) = v.trim().parse::<u16>()
                        && port >= 1024
                    {
                        cfg.coop_port = port;
                    }
                }
                ("coop", "relay_addr") => {
                    let r: String = v
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .collect();
                    if !r.is_empty() && r.len() <= 96 {
                        cfg.coop_relay_addr = r;
                    }
                }
                ("coop", "auto_tp_host") => {
                    cfg.coop_auto_tp_host = b();
                }
                ("coop", "accept_summons") | ("settings", "coop_accept_summons") => {
                    cfg.coop_accept_summons = b();
                }
                ("coop", "friendly_fire") => {
                    cfg.coop_friendly_fire = b();
                }
                ("coop", "story_sync") => {
                    cfg.coop_story_sync = b();
                }
                ("coop", "show_compass") => {
                    cfg.coop_show_compass = b();
                }
                ("coop", "show_chat") => {
                    cfg.coop_show_chat = b();
                }
                ("coop", "show_session_bar") | ("settings", "coop_show_session_bar") => {
                    cfg.coop_show_session_bar = b();
                }
                ("coop", "show_minimap_blips") | ("settings", "coop_show_minimap_blips") => {
                    cfg.coop_show_minimap_blips = b();
                }
                ("coop", "show_killfeed") | ("settings", "coop_show_killfeed") => {
                    cfg.coop_show_killfeed = b();
                }
                ("coop", "lobby_public") | ("settings", "coop_lobby_public") => {
                    cfg.coop_lobby_public = b();
                }
                ("coop", "lobby_name") | ("settings", "coop_lobby_name") => {
                    let clean: String = v
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(24)
                        .collect();
                    if !clean.is_empty() {
                        cfg.coop_lobby_name = clean;
                    }
                }
                ("coop", "room_password") | ("settings", "coop_room_password") => {
                    cfg.coop_room_password = sanitize_coop_room_password(v);
                }
                ("coop", "lobby_max_players") | ("settings", "coop_lobby_max_players") => {
                    if let Ok(m) = v.trim().parse::<u8>() {
                        cfg.coop_lobby_max_players = m.clamp(2, 16);
                    }
                }
                ("coop", "story_party_size") | ("settings", "coop_story_party_size") => {
                    let clean = v.trim().to_ascii_lowercase();
                    if clean.starts_with("4") || clean.contains("squad") {
                        cfg.coop_story_party_size = 4;
                    } else if clean.starts_with("2") || clean.contains("duo") {
                        cfg.coop_story_party_size = 2;
                    } else if let Ok(m) = clean.parse::<u8>() {
                        cfg.coop_story_party_size = if m >= 4 { 4 } else { 2 };
                    }
                }
                ("coop", "fair_play")
                | ("coop", "fair_play_no_godmode")
                | ("settings", "coop_fair_play") => {
                    cfg.coop_fair_play = b();
                }
                ("coop", "coop_relay_region")
                | ("coop", "relay_region")
                | ("settings", "coop_relay_region") => {
                    let clean = v.trim().to_ascii_lowercase();
                    if matches!(
                        clean.as_str(),
                        "auto"
                            | "us-east"
                            | "eu-central"
                            | "sa"
                            | "ap-east"
                            | "custom"
                            | "local-lan"
                            | "lan"
                    ) {
                        cfg.coop_relay_region = if clean == "lan" {
                            "local-lan".to_owned()
                        } else {
                            clean
                        };
                    }
                }
                ("coop", "coop_story_sync_wanted")
                | ("coop", "story_sync_wanted")
                | ("settings", "coop_story_sync_wanted") => {
                    cfg.coop_story_sync_wanted = b();
                }
                ("coop", "recent_relays")
                | ("coop", "coop_recent_relays")
                | ("settings", "coop_recent_relays") => {
                    let mut list: Vec<String> = Vec::new();
                    for raw_ep in v.split(',') {
                        let clean: String = raw_ep
                            .trim()
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(96)
                            .collect();
                        if !clean.is_empty()
                            && !list.iter().any(|x| x.eq_ignore_ascii_case(&clean))
                        {
                            list.push(clean);
                            if list.len() >= 5 {
                                break;
                            }
                        }
                    }
                    cfg.coop_recent_relays = list;
                }
                ("camera", "fp_blend_speed") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.fp_blend_speed = val.clamp(2.0, 25.0);
                    }
                }
                ("camera", "veh_cam_shift_enabled") => {
                    cfg.veh_cam_shift_enabled = b();
                }
                ("camera", "veh_cam_brake_shift") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.veh_cam_brake_shift = val.clamp(0.0, 0.45);
                    }
                }
                ("camera", "veh_cam_accel_shift") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.veh_cam_accel_shift = val.clamp(-0.45, 0.45);
                    }
                }
                ("camera", "veh_cam_shift_damping") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.veh_cam_shift_damping = val.clamp(0.25, 2.50);
                    }
                }
                ("camera", "veh_cam_shift_3p") => {
                    cfg.veh_cam_shift_3p = b();
                }
                ("camera", "first_person_in_vehicle_only")
                | ("settings", "first_person_in_vehicle_only") => {
                    cfg.first_person_in_vehicle_only = b();
                }
                ("camera", "native_fp_fov_deg")
                | ("camera", "native_fp_fov")
                | ("settings", "native_fp_fov_deg") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.native_fp_fov_deg = if val <= 1.0 {
                            0.0
                        } else {
                            val.clamp(45.0, 115.0)
                        };
                    }
                }
                ("camera", "fp_pad_toggle")
                | ("controls", "fp_pad_toggle")
                | ("settings", "fp_pad_toggle") => {
                    cfg.fp_pad_toggle = b();
                }
                ("camera", "fp_body_mode") | ("settings", "fp_body_mode") => {
                    let lv = v.trim().to_ascii_lowercase();
                    cfg.fp_body_mode = match lv.as_str() {
                        "0" | "head" | "head_only" | "real_body" => 0,
                        "1" | "whole" | "hide" | "hide_whole" => 1,
                        "2" | "full" | "show" | "none" => 2,
                        _ => lv.parse::<u8>().map(|n| n.min(2)).unwrap_or(cfg.fp_body_mode),
                    };
                }
                ("camera", "fp_hide_ped") | ("settings", "fp_hide_ped") => {
                    // Backward-compatible legacy bool: `true` -> Head Only (0), `false` -> Show Full Body (2).
                    cfg.fp_body_mode = if b() { 0 } else { 2 };
                }
                ("camera", "speedo_in_fp") => {
                    cfg.speedo_in_fp = b();
                }
                ("camera", "wardrobe_preview_cam")
                | ("player", "wardrobe_preview_cam")
                | ("settings", "wardrobe_preview_cam") => {
                    cfg.wardrobe_preview_cam = b();
                }
                ("camera", "disable_vignette")
                | ("visuals", "disable_vignette")
                | ("settings", "disable_vignette") => {
                    cfg.disable_vignette = b();
                }
                ("camera", "disable_dof")
                | ("visuals", "disable_dof")
                | ("settings", "disable_dof") => {
                    cfg.disable_dof = b();
                }
                ("camera", "disable_lens_flare")
                | ("visuals", "disable_lens_flare")
                | ("vision", "disable_lens_flare")
                | ("settings", "disable_lens_flare") => {
                    cfg.disable_lens_flare = b();
                }
                ("camera", "tp_cam_enabled") => {
                    cfg.tp_cam_enabled = b();
                }
                ("camera", "tp_cam_offset_x") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.tp_cam_offset_x = val.clamp(-2.5, 2.5);
                    }
                }
                ("camera", "tp_cam_offset_y") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.tp_cam_offset_y = val.clamp(-3.0, 5.0);
                    }
                }
                ("camera", "tp_cam_offset_z") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.tp_cam_offset_z = val.clamp(-1.5, 2.5);
                    }
                }
                ("camera", "tp_cam_auto_pause_aim_scope") => {
                    cfg.tp_cam_auto_pause_aim_scope = b();
                }
                ("camera", "third_person_fov") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.third_person_fov = if val <= 1.0 { 0.0 } else { val.clamp(20.0, 115.0) };
                    }
                }
                ("persistent", "god_mode") => {
                    cfg.persistent.god_mode = b();
                }
                ("persistent", "never_wanted") => {
                    cfg.persistent.never_wanted = b();
                }
                ("persistent", "infinite_ammo") => {
                    cfg.persistent.infinite_ammo = b();
                }
                ("persistent", "no_reload") => {
                    cfg.persistent.no_reload = b();
                }
                ("persistent", "auto_fix_vehicle") => {
                    cfg.persistent.auto_fix_vehicle = b();
                }
                ("persistent", "vehicle_invincible") => {
                    cfg.persistent.vehicle_invincible = b();
                }
                ("persistent", "super_jump") => {
                    cfg.persistent.super_jump = b();
                }
                ("persistent", "super_run") => {
                    cfg.persistent.super_run = b();
                }
                ("persistent", "infinite_stamina") => {
                    cfg.persistent.infinite_stamina = b();
                }
                ("persistent", "hurt_protected_npcs") => {
                    cfg.persistent.hurt_protected_npcs = b();
                }
                ("persistent", "weapons_anywhere") => {
                    cfg.persistent.weapons_anywhere = b();
                }
                ("persistent", "multi_dismember") => {
                    cfg.persistent.multi_dismember = b();
                }
                ("persistent", "custom_tp_cam") => {
                    cfg.persistent.custom_tp_cam = b();
                }
                ("persistent", "third_person_fov") => {
                    cfg.persistent.third_person_fov = b();
                }
                ("persistent", "no_gym_cooldown") => {
                    cfg.persistent.no_gym_cooldown = b();
                }
                ("persistent", "prevent_shop_lockdown") => {
                    cfg.persistent.prevent_shop_lockdown = b();
                }
                ("persistent", "partner_god_mode") => {
                    cfg.persistent.partner_god_mode = b();
                }
                ("camera", "disable_afk_cam") => {
                    cfg.disable_afk_cam = b();
                }
                ("camera", ck) => {
                    let parsed_f = v.parse::<f32>().ok().filter(|x| x.is_finite());
                    if let Some(val) = parsed_f {
                        let (is_custom, rest) = if let Some(r) = ck.strip_prefix("native_fp_") {
                            (false, Some(r))
                        } else if let Some(r) = ck.strip_prefix("custom_fp_") {
                            (true, Some(r))
                        } else {
                            (false, None)
                        };
                        if let Some(rest) = rest
                            && let Some((slug, field)) = rest.rsplit_once('_')
                            && let Some(idx) = FP_SCENARIO_INI_SLUGS.iter().position(|&s| s == slug)
                        {
                            let slot = if is_custom {
                                &mut cfg.custom_fp_profiles[idx]
                            } else {
                                &mut cfg.native_fp_profiles[idx]
                            };
                            match field {
                                "x" => slot.off_x = val.clamp(-0.60, 0.60),
                                "y" => slot.off_y = val.clamp(-0.60, 0.85),
                                "z" => slot.off_z = val.clamp(-0.50, 1.35),
                                "fov" => {
                                    slot.fov = if val <= 1.0 { 0.0 } else { val.clamp(20.0, 120.0) };
                                }
                                _ => {}
                            }
                        }
                    }
                }
                ("display", "menu_scale") | ("settings", "menu_scale") => {
                    if let Ok(val) = v.parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.menu_scale = val.clamp(0.75, 1.40);
                    }
                }
                ("display", "ui_render_res_mode") | ("settings", "ui_render_res_mode") => {
                    cfg.ui_render_res_mode = match v.trim().to_ascii_lowercase().as_str() {
                        "1" | "1080" | "1080p" | "classic" => 1,
                        "2" | "1440" | "1440p" | "qhd" => 2,
                        "3" | "2160" | "2160p" | "4k" | "uhd" => 3,
                        _ => 0,
                    };
                }
                ("display", "crisp_4k_mode") | ("settings", "crisp_4k_mode") => {
                    cfg.crisp_4k_mode = match v.trim().to_ascii_lowercase().as_str() {
                        "1" | "on" | "always" | "true" => 1,
                        "2" | "off" | "false" => 2,
                        _ => 0,
                    };
                }
                ("display", "aspect_safe_ui") | ("settings", "aspect_safe_ui") => {
                    cfg.aspect_safe_ui = b();
                }
                ("display", "hdr_ui_nits") | ("settings", "hdr_ui_nits") => {
                    if let Ok(val) = v.trim().parse::<u16>() {
                        cfg.hdr_ui_nits = val.clamp(100, 400);
                    }
                }
                ("display", "custom_header_path")
                | ("headers", "custom_header_path")
                | ("settings", "custom_header_path")
                | ("", "custom_header_path") => {
                    cfg.custom_header_path = sanitize_custom_header_path(v);
                }
                ("controls", "controller_support") | ("settings", "controller_support") => {
                    cfg.controller_support = b();
                }
                ("controls", "controller_passthrough_while_open")
                | ("settings", "controller_passthrough_while_open") => {
                    cfg.controller_passthrough_while_open = b();
                }
                ("controls", "disable_pad_shortcuts")
                | ("settings", "disable_pad_shortcuts")
                | ("", "disable_pad_shortcuts") => {
                    cfg.disable_pad_shortcuts = b();
                }
                ("controls", "waypoint_pad_combo")
                | ("settings", "waypoint_pad_combo")
                | ("teleport", "waypoint_pad_combo")
                | ("", "waypoint_pad_combo") => {
                    let lv = v.trim().to_ascii_lowercase().replace([' ', '-'], "");
                    cfg.waypoint_pad_combo = match lv.as_str() {
                        "0" | "off" | "none" | "disabled" => 0,
                        "1" | "rb_up" | "rb+up" | "rb+dpadup" | "r1_up" | "r1+up" => 1,
                        "2" | "lb_down" | "lb+down" | "lb+dpaddown" | "l1_down" | "l1+down" => 2,
                        "3" | "rb_down" | "rb+down" | "rb+dpaddown" | "r1_down" | "r1+down" => 3,
                        _ => lv
                            .parse::<u8>()
                            .map(|n| n.min(3))
                            .unwrap_or(cfg.waypoint_pad_combo),
                    };
                }
                ("settings", "remember_last_menu")
                | ("ui", "remember_last_menu")
                | ("settings", "remember_menu_page")
                | ("ui", "remember_menu_page") => {
                    cfg.remember_last_menu = b();
                }
                ("hud", "speedo_in_vehicle_only") | ("settings", "speedo_in_vehicle_only") => {
                    cfg.speedo_in_vehicle_only = b();
                }
                ("hud", "speedo_in_fp") | ("settings", "speedo_in_fp") => {
                    cfg.speedo_in_fp = b();
                }
                ("world", "auto_weather_cycle") | ("settings", "auto_weather_cycle") => {
                    cfg.auto_weather_cycle = b();
                }
                ("world", "auto_weather_interval_secs")
                | ("settings", "auto_weather_interval_secs") => {
                    if let Ok(secs) = v.trim().parse::<u32>() {
                        cfg.auto_weather_interval_secs = secs.clamp(30, 3600);
                    }
                }
                ("settings", "auto_claim_spawned_vehicle")
                | ("vehicle", "auto_claim_spawned_vehicle") => {
                    cfg.auto_claim_spawned_vehicle = b();
                }
                ("coop", "npc_sync_cap") | ("settings", "coop_npc_sync_cap") => {
                    if let Ok(cap) = v.trim().parse::<u8>() {
                        cfg.coop_npc_sync_cap = cap.min(COOP_SYNC_CAP_MAX);
                    }
                }
                ("coop", "veh_sync_cap") | ("settings", "coop_veh_sync_cap") => {
                    if let Ok(cap) = v.trim().parse::<u8>() {
                        cfg.coop_veh_sync_cap = cap.min(COOP_SYNC_CAP_MAX);
                    }
                }
                ("player", "karma_pin_enabled") | ("gameplay", "karma_pin_enabled") => {
                    cfg.karma_pin_enabled = b();
                }
                ("player", "karma_pin_score") | ("gameplay", "karma_pin_score") => {
                    if let Ok(val) = v.trim().parse::<f32>()
                        && val.is_finite()
                    {
                        cfg.karma_pin_score = val.clamp(-10_000.0, 10_000.0);
                    }
                }
                ("player", "no_gym_cooldown") | ("gameplay", "no_gym_cooldown") => {
                    cfg.no_gym_cooldown = b();
                }
                ("player", "prevent_shop_lockdown")
                | ("gameplay", "prevent_shop_lockdown")
                | ("weapons", "prevent_shop_lockdown") => {
                    cfg.prevent_shop_lockdown = b();
                }
                ("player", "partner_god_mode") | ("gameplay", "partner_god_mode") => {
                    cfg.partner_god_mode = b();
                }
                ("player", "appearance_head_hair_only")
                | ("gameplay", "appearance_head_hair_only") => {
                    cfg.appearance_head_hair_only = b();
                }
                ("player", "lock_wanted_level") | ("gameplay", "lock_wanted_level") => {
                    cfg.lock_wanted_level = b();
                }
                ("player", "lock_cash") | ("gameplay", "lock_cash") => {
                    cfg.lock_cash = b();
                }
                ("player", "lock_wallet") | ("gameplay", "lock_wallet") => {
                    cfg.lock_wallet = b();
                }
                ("player", "lock_buckme") | ("gameplay", "lock_buckme") => {
                    cfg.lock_buckme = b();
                }
                ("player", "keep_protag_on_saved_npc_outfit")
                | ("gameplay", "keep_protag_on_saved_npc_outfit") => {
                    cfg.keep_protag_on_saved_npc_outfit = b();
                }
                ("player", "free_purchases") | ("gameplay", "free_purchases") => {
                    cfg.free_purchases = b();
                }
                ("player", "disable_afk_cam")
                | ("gameplay", "disable_afk_cam") => {
                    cfg.disable_afk_cam = b();
                }
                ("general", "developer_mode") | ("settings", "developer_mode") => {
                    cfg.developer_mode = b();
                }
                ("general", "dx12_vtable_probe")
                | ("settings", "dx12_vtable_probe")
                | ("", "dx12_vtable_probe") => {
                    cfg.dx12_vtable_probe = b();
                }
                ("general", "late_attach_hooks")
                | ("settings", "late_attach_hooks")
                | ("", "late_attach_hooks") => {
                    cfg.late_attach_hooks = b();
                }
                _ => {}
            }
        }
        cfg.pad_open_combo_trigger =
            sanitize_pad_open_combo_trigger(cfg.pad_open_combo_mask, cfg.pad_open_combo_trigger);
        for bp in &mut cfg.body_profiles {
            bp.height_cm = migrate_legacy_default_height_cm(bp.height_cm, bp.scale);
        }
        cfg
    }

    pub fn format_ini(&self) -> String {
        let b = |v: bool| if v { "true" } else { "false" };
        format!(
            "; Menyoo DX12 — Native DirectX 12 Overlay Configuration\n\
             [settings]\n\
             sync_with_config_at_intervals = {}\n\
             open_key = {}\n\
             waypoint_key = {}\n\
             menuPosX = {:.4}\n\
             menuPosY = {:.4}\n\
             Titlebox_Globe = {}\n\
             centre_title = {}\n\
             centre_options = {}\n\
             centre_breaks = {}\n\
             mouse_support = {}\n\
             category_banners = {}\n\
             show_previews = {}\n\
             quick_hotkeys = {}\n\
             keep_spawned_vehicles = {}\n\
             spawn_inside_vehicle = {}\n\
             auto_claim_spawned_vehicle = {}\n\
             remember_last_menu = {}\n\
             proxy_log_enabled = {}\n\
             modern_ui = {}\n\n\
             [colours]\n\
             gradients = {}\n\
             rainbow_mode = {}\n\
             thin_line_over_footer = {}\n\
             titlebox_R = {}\n\
             titlebox_G = {}\n\
             titlebox_B = {}\n\
             titlebox_A = {}\n\
             BG_R = {}\n\
             BG_G = {}\n\
             BG_B = {}\n\
             BG_A = {}\n\
             titletext_R = {}\n\
             titletext_G = {}\n\
             titletext_B = {}\n\
             titletext_A = {}\n\
             optiontext_R = {}\n\
             optiontext_G = {}\n\
             optiontext_B = {}\n\
             optiontext_A = {}\n\
             selectedtext_R = {}\n\
             selectedtext_G = {}\n\
             selectedtext_B = {}\n\
             selectedtext_A = {}\n\
             optionbreaks_R = {}\n\
             optionbreaks_G = {}\n\
             optionbreaks_B = {}\n\
             optionbreaks_A = {}\n\
             optioncount_R = {}\n\
             optioncount_G = {}\n\
             optioncount_B = {}\n\
             optioncount_A = {}\n\
             selectionhi_R = {}\n\
             selectionhi_G = {}\n\
             selectionhi_B = {}\n\
             selectionhi_A = {}\n\
             accent_R = {}\n\
             accent_G = {}\n\
             accent_B = {}\n\n\
             [fonts]\n\
             title = {}\n\
             options = {}\n\
             selection = {}\n\
             breaks = {}\n\
             custom_font_path = {}\n\n\
             [audio]\n\
             classic_cues = {}\n\
             enabled = {}\n\
             volume = {}\n\n\
             [hud]\n\
             display_fps = {}\n\
             display_telemetry = {}\n\
             display_clock = {}\n\
             display_analogue_clock = {}\n\
             display_speedo = {}\n\
             speedo_kph = {}\n\
             speedo_in_vehicle_only = {}\n\
             speedo_in_fp = {}\n\
             display_compass = {}\n\
             display_xyzh = {}\n\
             clock_24h = {}\n\
             cinematic_bars = {}\n\
             crosshair_style = {}\n\
             show_notifications = {}\n\
             startup_toast = {}\n\
             show_instructional = {}\n\
             show_description_bar = {}\n\
             uptime_badge = {}\n\
             big_minimap = {}\n\
             radar_zoom_scale = {:.2}\n\n\
             [freecam]\n\
             forward = {}\n\
             backward = {}\n\
             left = {}\n\
             right = {}\n\
             up = {}\n\
             down = {}\n\
             turbo = {}\n\
             toggle = {}\n\
             slow = {}\n\
             detached_cam_hotkey = {}\n\
             auto_hide_hud = {}\n\
             qe_ud = {}\n\
             pad_combo = {}\n\
             f9_mode = {}\n\n\
             [world]\n\
             disable_all_npcs = {}\n\
             disable_all_traffic = {}\n\
             ped_density = {:.2}\n\
             veh_density = {:.2}\n\
             reveal_full_map = {}\n\
             snow_coverage = {:.2}\n\
             auto_weather_cycle = {}\n\
             auto_weather_interval_secs = {}\n\n\
             [weapons]\n\
             gravity_gun_dist = {:.1}\n\
             gravity_gun_force = {:.1}\n\
             gravity_gun_include_props = {}\n\
             car_launch_speed = {:.1}\n\
             car_launch_random = {}\n\
             no_recoil_perfect_acc = {}\n\
             dismember_filter_mode = {}\n\
             hide_back_weapons = {}\n\
             all_weapons_driveby = {}\n\n\
             [player]\n\
             permanent_skin_enabled = {}\n\
             permanent_skin_hash64 = 0x{:016X}\n\
             separate_protag_body_profiles = {}\n\
             lock_custom_grooming = {}\n\
             disable_hunger_tiredness = {}\n\
             strip_npc_gender_filter = {}\n\
             body_profile_protag_a_height_cm = {}\n\
             body_profile_protag_a_fat = {:.2}\n\
             body_profile_protag_a_muscle = {:.2}\n\
             body_profile_protag_a_muscle_def = {:.2}\n\
             body_profile_protag_a_scale = {:.2}\n\
             body_profile_protag_b_height_cm = {}\n\
             body_profile_protag_b_fat = {:.2}\n\
             body_profile_protag_b_muscle = {:.2}\n\
             body_profile_protag_b_muscle_def = {:.2}\n\
             body_profile_protag_b_scale = {:.2}\n\
             body_profile_custom_height_cm = {}\n\
             body_profile_custom_fat = {:.2}\n\
             body_profile_custom_muscle = {:.2}\n\
             body_profile_custom_muscle_def = {:.2}\n\
             body_profile_custom_scale = {:.2}\n\
             karma_pin_enabled = {}\n\
             karma_pin_score = {:.1}\n\
             no_gym_cooldown = {}\n\
             prevent_shop_lockdown = {}\n\
             partner_god_mode = {}\n\
             appearance_head_hair_only = {}\n\
             lock_wanted_level = {}\n\
             lock_cash = {}\n\
             lock_wallet = {}\n\
             lock_buckme = {}\n\
             keep_protag_on_saved_npc_outfit = {}\n\
             free_purchases = {}\n\
             disable_afk_cam = {}\n\n\
             [vehicle]\n\
             disable_clone_key = {}\n\
             infinite_fuel = {}\n\
             infinite_nitro = {}\n\
             manual_trans_pad_toggle = {}\n\n\
             [plugins]\n\
             enabled = {}\n\n\
             [controls]\n\
             controller_support = {}\n\
             controller_passthrough_while_open = {}\n\
             controller_glyphs = {}\n\
             pad_open_combo_enabled = {}\n\
             pad_open_combo_mask = 0x{:04X}\n\
             pad_open_combo_trigger = 0x{:04X}\n\
             disable_pad_shortcuts = {}\n\
             waypoint_pad_combo = {}\n\n\
             [startup_preset]\n\
             auto_apply = {}\n\n\
             [ui]\n\
             language = {}\n\n\
             [gameplay]\n\
             keep_weapons_on_model_change = {}\n\
             npc_animal_attack_hotkey = {}\n\
             animal_jump = {}\n\
             r3_random_voice = {}\n\
             no_hit_reactions = {}\n\
             disable_cinematic_slowmo = {}\n\
             block_all_game_input_while_open = {}\n\
             god_keep_dirt_blood = {}\n\
             hold_crouch_prone = {}\n\
             telekinesis_unarmed_lt = {}\n\
             carry_dismembered_corpses = {}\n\
             npc_health_mult = {:.2}\n\
             custom_cash_cap = {}\n\
             custom_savings_cap = {}\n\
             keep_custom_cash_caps = {}\n\n\
             [keybinds]\n\
             ragdoll = {}\n\
             noclip = {}\n\
             godmode = {}\n\
             tp_waypoint = {}\n\
             repair_veh = {}\n\
             clean_player = {}\n\
             clear_wanted = {}\n\
             super_jump = {}\n\
             telekinesis = {}\n\
             spawn_last_veh = {}\n\n\
             [camera]\n\
             freecam_mouse_look = {}\n\
             freecam_mouse_sens = {:.1}\n\
             disable_veh_cam_autocenter = {}\n\
             first_person_in_vehicle_only = {}\n\
             native_fp_fov_deg = {:.1}\n\
             fp_pad_toggle = {}\n\
             fp_body_mode = {}\n\
             wardrobe_preview_cam = {}\n\
             disable_vignette = {}\n\
             disable_dof = {}\n\
             disable_lens_flare = {}\n\
             tp_cam_enabled = {}\n\
             tp_cam_offset_x = {:.2}\n\
             tp_cam_offset_y = {:.2}\n\
             tp_cam_offset_z = {:.2}\n\
             tp_cam_auto_pause_aim_scope = {}\n\
             third_person_fov = {:.1}\n\
             fp_blend_speed = {:.2}\n\
             veh_cam_shift_enabled = {}\n\
             veh_cam_brake_shift = {:.3}\n\
             veh_cam_accel_shift = {:.3}\n\
             veh_cam_shift_damping = {:.2}\n\
             veh_cam_shift_3p = {}\n\
             native_fp_walk_x = {:.3}\n\
             native_fp_walk_y = {:.3}\n\
             native_fp_walk_z = {:.3}\n\
             native_fp_walk_fov = {:.1}\n\
             native_fp_armed_x = {:.3}\n\
             native_fp_armed_y = {:.3}\n\
             native_fp_armed_z = {:.3}\n\
             native_fp_armed_fov = {:.1}\n\
             native_fp_aim_x = {:.3}\n\
             native_fp_aim_y = {:.3}\n\
             native_fp_aim_z = {:.3}\n\
             native_fp_aim_fov = {:.1}\n\
             native_fp_drive_x = {:.3}\n\
             native_fp_drive_y = {:.3}\n\
             native_fp_drive_z = {:.3}\n\
             native_fp_drive_fov = {:.1}\n\
             custom_fp_walk_x = {:.3}\n\
             custom_fp_walk_y = {:.3}\n\
             custom_fp_walk_z = {:.3}\n\
             custom_fp_walk_fov = {:.1}\n\
             custom_fp_armed_x = {:.3}\n\
             custom_fp_armed_y = {:.3}\n\
             custom_fp_armed_z = {:.3}\n\
             custom_fp_armed_fov = {:.1}\n\
             custom_fp_aim_x = {:.3}\n\
             custom_fp_aim_y = {:.3}\n\
             custom_fp_aim_z = {:.3}\n\
             custom_fp_aim_fov = {:.1}\n\
             custom_fp_drive_x = {:.3}\n\
             custom_fp_drive_y = {:.3}\n\
             custom_fp_drive_z = {:.3}\n\
             custom_fp_drive_fov = {:.1}\n\n\
             [display]\n\
             menu_scale = {:.2}\n\
             ui_render_res_mode = {}\n\
             crisp_4k_mode = {}\n\
             aspect_safe_ui = {}\n\
             hdr_ui_nits = {}\n\
             custom_header_path = {}\n\n\
             [coop]\n\
             player_name = {}\n\
             player_uid = {}\n\
             last_peer = {}\n\
             port = {}\n\
             relay_addr = {}\n\
             auto_tp_host = {}\n\
             accept_summons = {}\n\
             friendly_fire = {}\n\
             story_sync = {}\n\
             show_compass = {}\n\
             show_chat = {}\n\
             show_session_bar = {}\n\
             show_minimap_blips = {}\n\
             show_killfeed = {}\n\
             lobby_public = {}\n\
             lobby_name = {}\n\
             room_password = {}\n\
             lobby_max_players = {}\n\
             story_party_size = {}\n\
             fair_play = {}\n\
             npc_sync_cap = {}\n\
             veh_sync_cap = {}\n\
             coop_relay_region = {}\n\
             coop_story_sync_wanted = {}\n\
             recent_relays = {}\n\n\
             [general]\n\
             developer_mode = {}\n\
             dx12_vtable_probe = {}\n\
             late_attach_hooks = {}\n\n\
             [Persistent]\n\
             god_mode = {}\n\
             never_wanted = {}\n\
             infinite_ammo = {}\n\
             no_reload = {}\n\
             auto_fix_vehicle = {}\n\
             vehicle_invincible = {}\n\
             super_jump = {}\n\
             super_run = {}\n\
             infinite_stamina = {}\n\
             hurt_protected_npcs = {}\n\
             weapons_anywhere = {}\n\
             multi_dismember = {}\n\
             custom_tp_cam = {}\n\
             third_person_fov = {}\n\
             no_gym_cooldown = {}\n\
             prevent_shop_lockdown = {}\n\
             partner_god_mode = {}\n",
            b(self.sync_with_config),
            self.open_key_vk,
            self.waypoint_key_vk,
            self.menu_pos_x,
            self.menu_pos_y,
            b(self.titlebox_globe),
            b(self.centre_title),
            b(self.centre_options),
            b(self.centre_breaks),
            b(self.mouse_support),
            b(self.category_banners),
            b(self.show_previews),
            b(self.quick_hotkeys),
            b(self.keep_spawned_vehicles),
            b(self.spawn_inside_vehicle),
            b(self.auto_claim_spawned_vehicle),
            b(self.remember_last_menu),
            b(self.proxy_log_enabled),
            b(self.modern_ui),
            b(self.gradients),
            b(self.rainbow_mode),
            b(self.thin_line_over_footer),
            self.titlebox.r,
            self.titlebox.g,
            self.titlebox.b,
            self.titlebox.a,
            self.bg.r,
            self.bg.g,
            self.bg.b,
            self.bg.a,
            self.titletext.r,
            self.titletext.g,
            self.titletext.b,
            self.titletext.a,
            self.optiontext.r,
            self.optiontext.g,
            self.optiontext.b,
            self.optiontext.a,
            self.selectedtext.r,
            self.selectedtext.g,
            self.selectedtext.b,
            self.selectedtext.a,
            self.optionbreaks.r,
            self.optionbreaks.g,
            self.optionbreaks.b,
            self.optionbreaks.a,
            self.optioncount.r,
            self.optioncount.g,
            self.optioncount.b,
            self.optioncount.a,
            self.selectionhi.r,
            self.selectionhi.g,
            self.selectionhi.b,
            self.selectionhi.a,
            self.accent.r,
            self.accent.g,
            self.accent.b,
            self.font_title as u8,
            self.font_options as u8,
            self.font_selection as u8,
            self.font_breaks as u8,
            sanitize_custom_font_path(&self.custom_font_path),
            b(self.classic_cues),
            b(self.sound_enabled),
            self.sound_volume,
            b(self.display_fps),
            b(self.display_telemetry),
            b(self.display_clock),
            b(self.display_analogue_clock),
            b(self.display_speedo),
            b(self.speedo_kph),
            b(self.speedo_in_vehicle_only),
            b(self.speedo_in_fp),
            b(self.display_compass),
            b(self.display_xyzh),
            b(self.clock_24h),
            b(false), // Never persist cinematic letterbox bars across restarts!
            self.crosshair_style,
            b(self.show_notifications),
            b(self.startup_toast),
            b(self.show_instructional),
            b(self.show_description_bar),
            b(self.uptime_badge),
            b(self.big_minimap),
            self.radar_zoom_scale.clamp(0.25, 4.0),
            vk_name(self.freecam_fwd_vk),
            vk_name(self.freecam_back_vk),
            vk_name(self.freecam_left_vk),
            vk_name(self.freecam_right_vk),
            vk_name(self.freecam_up_vk),
            vk_name(self.freecam_down_vk),
            vk_name(self.freecam_turbo_vk),
            vk_name(self.freecam_toggle_vk),
            vk_name(self.freecam_slow_vk),
            vk_name(self.detached_cam_hotkey_vk),
            b(self.freecam_auto_hide_hud),
            b(self.detached_cam_qe_ud),
            match self.detached_cam_pad_combo.min(3) {
                0 => "off",
                2 => "rb_right",
                3 => "lb_right",
                _ => "rb_left",
            },
            if self.f9_mode == 1 { "freecam" } else { "spooner" },
            b(self.disable_all_npcs),
            b(self.disable_all_traffic),
            self.ped_density.clamp(0.0, 3.0),
            self.veh_density.clamp(0.0, 3.0),
            b(self.reveal_full_map),
            self.snow_coverage.clamp(0.0, 1.0),
            b(self.auto_weather_cycle),
            self.auto_weather_interval_secs.clamp(30, 3600),
            self.gravity_gun_dist.clamp(4.0, 25.0),
            self.gravity_gun_force.clamp(25.0, 150.0),
            b(self.gravity_gun_include_props),
            self.car_launch_speed.clamp(40.0, 150.0),
            b(self.car_launch_random),
            b(self.no_recoil_perfect_acc),
            self.dismember_filter_mode.min(2),
            b(self.hide_back_weapons),
            b(self.all_weapons_driveby),
            b(self.permanent_skin_enabled),
            self.permanent_skin_hash64,
            b(self.separate_protag_body_profiles),
            b(self.lock_custom_grooming),
            b(self.disable_hunger_tiredness),
            self.strip_npc_gender_filter.min(2),
            self.body_profiles[0].clamped().height_cm,
            self.body_profiles[0].clamped().fat,
            self.body_profiles[0].clamped().muscle,
            self.body_profiles[0].clamped().muscle_def,
            self.body_profiles[0].clamped().scale,
            self.body_profiles[1].clamped().height_cm,
            self.body_profiles[1].clamped().fat,
            self.body_profiles[1].clamped().muscle,
            self.body_profiles[1].clamped().muscle_def,
            self.body_profiles[1].clamped().scale,
            self.body_profiles[2].clamped().height_cm,
            self.body_profiles[2].clamped().fat,
            self.body_profiles[2].clamped().muscle,
            self.body_profiles[2].clamped().muscle_def,
            self.body_profiles[2].clamped().scale,
            b(self.karma_pin_enabled),
            if self.karma_pin_score.is_finite() {
                self.karma_pin_score.clamp(-10_000.0, 10_000.0)
            } else {
                0.0
            },
            b(self.no_gym_cooldown),
            b(self.prevent_shop_lockdown),
            b(self.partner_god_mode),
            b(self.appearance_head_hair_only),
            b(self.lock_wanted_level),
            b(self.lock_cash),
            b(self.lock_wallet),
            b(self.lock_buckme),
            b(self.keep_protag_on_saved_npc_outfit),
            b(self.free_purchases),
            b(self.disable_afk_cam),
            b(self.disable_clone_key),
            b(self.infinite_fuel),
            b(self.veh_infinite_nitro),
            b(self.manual_trans_pad_toggle),
            b(self.plugins_enabled),
            b(self.controller_support),
            b(self.controller_passthrough_while_open),
            self.controller_glyphs_ini(),
            b(self.pad_open_combo_enabled),
            sanitize_pad_open_combo_mask(self.pad_open_combo_mask),
            sanitize_pad_open_combo_trigger(self.pad_open_combo_mask, self.pad_open_combo_trigger),
            b(self.disable_pad_shortcuts),
            match self.waypoint_pad_combo.min(3) {
                1 => "rb_up",
                2 => "lb_down",
                3 => "rb_down",
                _ => "off",
            },
            b(self.startup_preset_auto_apply),
            if self.language.trim().is_empty() { "en" } else { self.language.trim() },
            b(self.keep_weapons_on_model_change),
            b(self.npc_animal_attack_hotkey),
            b(self.animal_jump),
            b(self.r3_random_voice),
            b(self.no_hit_reactions),
            b(self.disable_cinematic_slowmo),
            b(self.block_all_game_input_while_open),
            b(self.god_keep_dirt_blood),
            b(self.hold_crouch_prone),
            b(self.telekinesis_unarmed_lt),
            b(self.carry_dismembered_corpses),
            self.npc_health_mult.clamp(1.0, 10.0),
            self.custom_cash_cap.clamp(CUSTOM_CASH_CAP_MIN, CUSTOM_CASH_CAP_MAX),
            if self.custom_savings_cap <= 0 {
                0
            } else {
                self.custom_savings_cap.clamp(CUSTOM_CASH_CAP_MIN, CUSTOM_CASH_CAP_MAX)
            },
            b(self.keep_custom_cash_caps),
            vk_name(self.custom_binds[0]),
            vk_name(self.custom_binds[1]),
            vk_name(self.custom_binds[2]),
            vk_name(self.custom_binds[3]),
            vk_name(self.custom_binds[4]),
            vk_name(self.custom_binds[5]),
            vk_name(self.custom_binds[6]),
            vk_name(self.custom_binds[7]),
            vk_name(self.custom_binds[8]),
            vk_name(self.custom_binds[9]),
            b(self.freecam_mouse_look),
            self.freecam_mouse_sens.clamp(0.2, 3.0),
            b(self.disable_veh_cam_autocenter),
            b(self.first_person_in_vehicle_only),
            if !self.native_fp_fov_deg.is_finite() || self.native_fp_fov_deg <= 1.0 {
                0.0
            } else {
                self.native_fp_fov_deg.clamp(45.0, 115.0)
            },
            b(self.fp_pad_toggle),
            self.fp_body_mode.min(2),
            b(self.wardrobe_preview_cam),
            b(self.disable_vignette),
            b(self.disable_dof),
            b(self.disable_lens_flare),
            b(self.tp_cam_enabled),
            self.tp_cam_offset_x.clamp(-2.5, 2.5),
            self.tp_cam_offset_y.clamp(-3.0, 5.0),
            self.tp_cam_offset_z.clamp(-1.5, 2.5),
            b(self.tp_cam_auto_pause_aim_scope),
            if !self.third_person_fov.is_finite() || self.third_person_fov <= 1.0 {
                0.0
            } else {
                self.third_person_fov.clamp(20.0, 115.0)
            },
            self.fp_blend_speed.clamp(2.0, 25.0),
            b(self.veh_cam_shift_enabled),
            self.veh_cam_brake_shift.clamp(0.0, 0.45),
            self.veh_cam_accel_shift.clamp(-0.45, 0.45),
            self.veh_cam_shift_damping.clamp(0.25, 2.50),
            b(self.veh_cam_shift_3p),
            self.native_fp_profiles[0].off_x,
            self.native_fp_profiles[0].off_y,
            self.native_fp_profiles[0].off_z,
            self.native_fp_profiles[0].fov,
            self.native_fp_profiles[1].off_x,
            self.native_fp_profiles[1].off_y,
            self.native_fp_profiles[1].off_z,
            self.native_fp_profiles[1].fov,
            self.native_fp_profiles[2].off_x,
            self.native_fp_profiles[2].off_y,
            self.native_fp_profiles[2].off_z,
            self.native_fp_profiles[2].fov,
            self.native_fp_profiles[3].off_x,
            self.native_fp_profiles[3].off_y,
            self.native_fp_profiles[3].off_z,
            self.native_fp_profiles[3].fov,
            self.custom_fp_profiles[0].off_x,
            self.custom_fp_profiles[0].off_y,
            self.custom_fp_profiles[0].off_z,
            self.custom_fp_profiles[0].fov,
            self.custom_fp_profiles[1].off_x,
            self.custom_fp_profiles[1].off_y,
            self.custom_fp_profiles[1].off_z,
            self.custom_fp_profiles[1].fov,
            self.custom_fp_profiles[2].off_x,
            self.custom_fp_profiles[2].off_y,
            self.custom_fp_profiles[2].off_z,
            self.custom_fp_profiles[2].fov,
            self.custom_fp_profiles[3].off_x,
            self.custom_fp_profiles[3].off_y,
            self.custom_fp_profiles[3].off_z,
            self.custom_fp_profiles[3].fov,
            self.menu_scale.clamp(0.75, 1.40),
            self.ui_render_res_ini(),
            self.crisp_4k_ini(),
            b(self.aspect_safe_ui),
            self.hdr_ui_nits.clamp(100, 400),
            sanitize_custom_header_path(&self.custom_header_path),
            if self.coop_player_name.trim().is_empty() { "Player" } else { self.coop_player_name.trim() },
            sanitize_coop_player_uid(&self.coop_player_uid),
            if self.coop_last_peer.trim().is_empty() { "[::1]:7788" } else { self.coop_last_peer.trim() },
            if self.coop_port < 1024 { 7788 } else { self.coop_port },
            if self.coop_relay_addr.trim().is_empty() { "127.0.0.1:27019" } else { self.coop_relay_addr.trim() },
            b(self.coop_auto_tp_host),
            b(self.coop_accept_summons),
            b(self.coop_friendly_fire),
            b(self.coop_story_sync),
            b(self.coop_show_compass),
            b(self.coop_show_chat),
            b(self.coop_show_session_bar),
            b(self.coop_show_minimap_blips),
            b(self.coop_show_killfeed),
            b(self.coop_lobby_public),
            if self.coop_lobby_name.trim().is_empty() {
                "Metro Free-Roam"
            } else {
                self.coop_lobby_name.trim()
            },
            sanitize_coop_room_password(&self.coop_room_password),
            self.coop_lobby_max_players.clamp(2, 16),
            if self.coop_story_party_size >= 4 { 4 } else { 2 },
            b(self.coop_fair_play),
            self.coop_npc_sync_cap.min(COOP_SYNC_CAP_MAX),
            self.coop_veh_sync_cap.min(COOP_SYNC_CAP_MAX),
            if self.coop_relay_region.trim().is_empty() {
                "auto"
            } else {
                self.coop_relay_region.trim()
            },
            b(self.coop_story_sync_wanted),
            self.coop_recent_relays
                .iter()
                .filter_map(|s| {
                    let clean: String = s
                        .trim()
                        .chars()
                        .filter(|c| !c.is_control() && *c != ',')
                        .take(96)
                        .collect();
                    (!clean.is_empty()).then_some(clean)
                })
                .take(5)
                .collect::<Vec<_>>()
                .join(","),
            b(self.developer_mode),
            b(self.dx12_vtable_probe),
            b(self.late_attach_hooks),
            b(self.persistent.god_mode),
            b(self.persistent.never_wanted),
            b(self.persistent.infinite_ammo),
            b(self.persistent.no_reload),
            b(self.persistent.auto_fix_vehicle),
            b(self.persistent.vehicle_invincible),
            b(self.persistent.super_jump),
            b(self.persistent.super_run),
            b(self.persistent.infinite_stamina),
            b(self.persistent.hurt_protected_npcs),
            b(self.persistent.weapons_anywhere),
            b(self.persistent.multi_dismember),
            b(self.persistent.custom_tp_cam),
            b(self.persistent.third_person_fov),
            b(self.persistent.no_gym_cooldown),
            b(self.persistent.prevent_shop_lockdown),
            b(self.persistent.partner_god_mode),
        )
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let _ = std::fs::create_dir_all(dir.join("Sounds"));
        let path = dir.join("menyooConfig.ini");
        std::fs::write(&path, self.format_ini())?;
        Ok(path)
    }
}

/// Per-feature startup pin flags saved under `[Persistent]` in `menyooConfig.ini` (`GH #86`).
/// Every pin defaults `false` so unpinned launches stay 100% vanilla until opted in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PersistentOptions {
    pub god_mode: bool,
    pub never_wanted: bool,
    pub infinite_ammo: bool,
    pub no_reload: bool,
    pub auto_fix_vehicle: bool,
    pub vehicle_invincible: bool,
    pub super_jump: bool,
    pub super_run: bool,
    pub infinite_stamina: bool,
    pub hurt_protected_npcs: bool,
    pub weapons_anywhere: bool,
    pub multi_dismember: bool,
    pub custom_tp_cam: bool,
    pub third_person_fov: bool,
    pub no_gym_cooldown: bool,
    pub prevent_shop_lockdown: bool,
    pub partner_god_mode: bool,
}

impl PersistentOptions {
    pub fn any_enabled(&self) -> bool {
        self.enabled_count() > 0
    }

    pub fn enabled_count(&self) -> usize {
        [
            self.god_mode,
            self.never_wanted,
            self.infinite_ammo,
            self.no_reload,
            self.auto_fix_vehicle,
            self.vehicle_invincible,
            self.super_jump,
            self.super_run,
            self.infinite_stamina,
            self.hurt_protected_npcs,
            self.weapons_anywhere,
            self.multi_dismember,
            self.custom_tp_cam,
            self.third_person_fov,
            self.no_gym_cooldown,
            self.prevent_shop_lockdown,
            self.partner_god_mode,
        ]
        .into_iter()
        .filter(|&v| v)
        .count()
    }
}

fn parse_u8(v: &str, out: &mut u8) {
    if let Ok(n) = v.parse::<u8>() {
        *out = n;
    }
}

use std::sync::OnceLock;

static DEFAULT_STUFF_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Resolves the `menyooStuff` directory beside the configured data dir, proxy DLL, or exe.
pub fn resolve_stuff_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("MENYOO_DX12_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(data) = std::env::var_os("MENYOO_DX12_DATA_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(data).join("menyooStuff");
    }
    if let Some(dir) = DEFAULT_STUFF_DIR.get() {
        return dir.clone();
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("menyooStuff")))
        .unwrap_or_else(|| PathBuf::from("menyooStuff"))
}

/// Validates and normalizes a persistent 32-character lowercase hex Co-Op player UID.
/// Returns an empty string if the input does not contain 32 hexadecimal digits.
pub fn sanitize_coop_player_uid(raw: &str) -> String {
    let clean: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase();
    if clean.len() == 32 {
        clean
    } else {
        String::new()
    }
}

include!("../darner_config.rs");
