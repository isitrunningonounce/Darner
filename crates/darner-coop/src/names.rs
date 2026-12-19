//! Extracted from Menyoo DX12 v4.3.2 `src/names.rs` by joeplenty (MIT): the items its
//! multiplayer reaches, unchanged. See NOTICE.md and LICENSE-MIT.
#![allow(dead_code, unused_imports, unused_variables, unused_mut, clippy::all)]

//! Cleanroom external catalog name database (`<menyooStuff>/names.json`).
//!
//! Zero game-specific names or hashes are embedded in source: all human-readable
//! labels for peds, vehicles, weapons, and outfits are loaded dynamically (and
//! hot-reloaded on `Ctrl+F7`) from `<menyooStuff>/names.json`.
//!
//! Uses a small self-contained std-only JSON parser so compile times stay fast
//! and zero extra crate dependencies are required.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, RwLock};

mod embedded_names_gen {
    include!(concat!(env!("OUT_DIR"), "/embedded_names_gen.rs"));
}

static LOADED_FROM_EMBEDDED: AtomicBool = AtomicBool::new(false);

/// Returns `true` when this binary was built with a compact uncompressed UTF-8 fallback catalog.
pub fn has_embedded_names() -> bool {
    embedded_names_gen::HAS_EMBEDDED_NAMES && !embedded_names_gen::EMBEDDED_NAMES_JSON.is_empty()
}

/// Returns the optional build-time embedded compact UTF-8 `names.json` catalog without copying.
pub fn embedded_names_str() -> Option<&'static str> {
    has_embedded_names().then_some(embedded_names_gen::EMBEDDED_NAMES_JSON)
}

/// Broad catalog category used for filtering and badging ped entries in the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PedCatalogCategory {
    Player,
    Npc,
    Animal,
}

/// Fine-grained exhaustive skin group for Ped Spawner & Model Changer tabs.
///
/// Every ped entry maps to exactly one `PedSkinGroup` so zero models are ever
/// silently dropped when switching separated skin categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PedSkinGroup {
    Player,
    StoryMission,
    LawAndService,
    GangAndHostile,
    MaleCivilian,
    FemaleCivilian,
    Animal,
    OtherNpc,
}

impl PedSkinGroup {
    /// Deterministic display order of all separated Ped Spawner skin groups.
    pub const ALL: &'static [PedSkinGroup] = &[
        Self::Player,
        Self::StoryMission,
        Self::LawAndService,
        Self::GangAndHostile,
        Self::MaleCivilian,
        Self::FemaleCivilian,
        Self::Animal,
        Self::OtherNpc,
    ];

    /// Human-readable category filter title for menus and headers.
    pub fn label(self) -> &'static str {
        match self {
            Self::Player => "Protagonists",
            Self::StoryMission => "Story & Mission",
            Self::LawAndService => "Law & Service",
            Self::GangAndHostile => "Gangs & Hostiles",
            Self::MaleCivilian => "Male Civilians",
            Self::FemaleCivilian => "Female Civilians",
            Self::Animal => "Animals & Wildlife",
            Self::OtherNpc => "Other NPCs",
        }
    }

    /// Compact badge tag for spawner footers and list rows.
    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Player => "Player",
            Self::StoryMission => "Story",
            Self::LawAndService => "Law/Svc",
            Self::GangAndHostile => "Gang",
            Self::MaleCivilian => "Civ (M)",
            Self::FemaleCivilian => "Civ (F)",
            Self::Animal => "Animal",
            Self::OtherNpc => "NPC",
        }
    }
}

impl PedCatalogCategory {
    /// Short human-readable label for UI tags and filters.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Player => "Player",
            Self::Npc => "NPC",
            Self::Animal => "Animal",
        }
    }

    /// Parses a category string from `names.json` (case-insensitive; defaults to `Npc`).
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "player" | "protagonist" | "story" | "main" => Self::Player,
            "animal" | "wildlife" | "creature" | "pet" | "bird" | "fish" | "reptile" | "mammal"
            | "amphibian" => Self::Animal,
            _ => Self::Npc,
        }
    }
}

/// Resolved name metadata for a ped model hash (`hash64`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PedNameEntry {
    /// Canonical model identifier (e.g. `example_ped_01`), if known.
    pub model: String,
    /// Human-readable display name shown in the menu.
    pub name: String,
    /// Catalog category (`Player`, `Npc`, or `Animal`).
    pub category: PedCatalogCategory,
}

/// Resolved name & gender metadata for a wardrobe outfit (`hash32`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutfitNameEntry {
    pub name: String,
    /// Normalized engine gender code: `"M"` (Male), `"F"` (Female), or `"U"` (Unisex/Shared).
    pub gender: String,
}

/// Verified animation clip entry loaded from external `names.json` (`"animations"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimCatalogEntry {
    pub category: String,
    pub name: String,
    pub dict_hash: u32,
    pub clip_hash: u32,
    pub looped: bool,
    pub upper_body: bool,
}

/// Verified individual clothing/hair/accessory catalog entry loaded from external `names.json` (`"wardrobe_items"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WardrobeItemEntry {
    pub slot: String,
    pub name: String,
    pub item_hash: u32,
    pub cat_hash: u32,
    /// Normalized engine gender code: `"M"` (Male), `"F"` (Female), or `"U"` (Unisex/Any).
    pub gender: String,
    /// `true` for hairstyle and facial-hair grooming slots (`hair`, `beard`, `mustache`, `stubble`).
    pub grooming: bool,
}

/// Verified inventory consumable / buff / tool / valuable entry loaded from external `names.json` (`"items"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryItemEntry {
    pub category: String,
    pub name: String,
    pub desc: String,
    pub item_hash: u32,
    pub default_qty: u32,
}

/// Verified world atlas / landmark / interior coordinate entry loaded from external `names.json` (`"locations"`).
#[derive(Clone, Debug, PartialEq)]
pub struct LocationEntry {
    pub category: String,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub desc: String,
}

/// Verified mission script entry loaded from external `names.json` (`"missions"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissionCatalogEntry {
    pub chapter: String,
    pub name: String,
    pub description: String,
    pub script_hash: u32,
}

/// Verified body morph expression entry loaded from external `names.json` (`"body_morphs"`).
#[derive(Clone, Debug, PartialEq)]
pub struct BodyMorphEntry {
    pub region: String,
    pub name: String,
    pub expr_hash: u32,
    pub min: f32,
    pub max: f32,
}

/// Verified tattoo catalog entry loaded from external `names.json` (`"tattoos"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TattooEntry {
    pub zone: String,
    pub slot: String,
    pub name: String,
    pub item_hash: u32,
    pub cat_hash: u32,
    pub gender: String,
}

#[derive(Clone, Debug, Default)]
struct NameTable {
    peds: HashMap<u64, PedNameEntry>,
    vehicles: HashMap<u64, String>,
    weapons: HashMap<u32, String>,
    outfits: HashMap<u32, OutfitNameEntry>,
    animations: Vec<AnimCatalogEntry>,
    wardrobe_items: Vec<WardrobeItemEntry>,
    wardrobe_by_hash: HashMap<u32, usize>,
    wardrobe_var_overrides: HashMap<u32, u32>,
    missions: Vec<MissionCatalogEntry>,
    stats_map: HashMap<u32, (String, String)>,
    body_morphs: Vec<BodyMorphEntry>,
    tattoos: Vec<TattooEntry>,
    tattoos_by_hash: HashMap<u32, usize>,
    tattoo_cat_hashes: Vec<u32>,
    items: Vec<InventoryItemEntry>,
    items_by_hash: HashMap<u32, usize>,
    locations: Vec<LocationEntry>,
    vehicle_mod_items: HashMap<u32, String>,
}

impl NameTable {
    fn total(&self) -> usize {
        self.peds.len()
            + self.vehicles.len()
            + self.weapons.len()
            + self.outfits.len()
            + self.animations.len()
            + self.wardrobe_items.len()
            + self.missions.len()
            + self.stats_map.len()
            + self.body_morphs.len()
            + self.tattoos.len()
            + self.items.len()
            + self.locations.len()
            + self.vehicle_mod_items.len()
    }

    fn parse_json(raw: &str) -> Self {
        let mut table = Self::default();
        let trimmed = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
        let Some(JsonValue::Object(root)) = JsonParser::new(trimmed).parse() else {
            return table;
        };

        for (section, value) in root {
            match section.as_str() {
                "peds" => parse_peds_section(value, &mut table.peds),
                "vehicles" => parse_u64_name_section(value, &mut table.vehicles),
                "weapons" => parse_u32_name_section(value, &mut table.weapons),
                "outfits" => parse_outfits_section(value, &mut table.outfits),
                "animations" => parse_animations_section(value, &mut table.animations),
                "wardrobe_items" => parse_wardrobe_items_section(
                    value,
                    &mut table.wardrobe_items,
                    &mut table.wardrobe_by_hash,
                    &mut table.wardrobe_var_overrides,
                ),
                "missions" => parse_missions_section(value, &mut table.missions),
                "stats" => parse_stats_section(value, &mut table.stats_map),
                "body_morphs" => parse_body_morphs_section(value, &mut table.body_morphs),
                "tattoos" => parse_tattoos_section(
                    value,
                    &mut table.tattoos,
                    &mut table.tattoos_by_hash,
                    &mut table.tattoo_cat_hashes,
                ),
                "items" | "inventory_items" => parse_inventory_items_section(
                    value,
                    &mut table.items,
                    &mut table.items_by_hash,
                ),
                "locations" => parse_locations_section(value, &mut table.locations),
                "vehicle_mod_items" => {
                    parse_u32_name_section(value, &mut table.vehicle_mod_items)
                }
                _ => {}
            }
        }
        table
    }
}

static NAME_TABLE: OnceLock<RwLock<NameTable>> = OnceLock::new();

fn global_table() -> &'static RwLock<NameTable> {
    NAME_TABLE.get_or_init(|| RwLock::new(NameTable::default()))
}

#[cfg(windows)]
fn current_module_dir() -> Option<PathBuf> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleExW(
            dw_flags: u32,
            lp_module_name: *const c_void,
            ph_module: *mut *mut c_void,
        ) -> i32;
        fn GetModuleFileNameW(h_module: *mut c_void, lp_filename: *mut u16, n_size: u32) -> u32;
    }

    const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x0000_0004;
    const GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT: u32 = 0x0000_0002;
    let mut hmod: *mut c_void = std::ptr::null_mut();
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            current_module_dir as *const c_void,
            &mut hmod,
        )
    };
    if ok == 0 || hmod.is_null() {
        return None;
    }
    let mut buf = vec![0u16; 1024];
    let n = unsafe { GetModuleFileNameW(hmod, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
    path.parent().map(Path::to_path_buf)
}

#[cfg(not(windows))]
fn current_module_dir() -> Option<PathBuf> {
    None
}

fn push_unique_candidate(out: &mut Vec<PathBuf>, p: PathBuf) {
    if !out.iter().any(|existing| existing == &p) {
        out.push(p);
    }
}

/// Loads (or hot-reloads) `<dir>/names.json` into the global lookup cache.
///
/// Mirrors `RvaTable::load` search fallbacks (`<dir>/names.json`, sibling
/// `menyooStuff/names.json`, `config/names.json`, DLL-relative, executable-relative,
/// and working-directory `menyooStuff/names.json`), preferring the first candidate
/// containing at least one non-zero entry.
/// Returns the total number of loaded entries across all catalog sections.
pub fn reload(dir: &Path) -> usize {
    #[cfg(test)]
    let _parallel_test_guard = acquire_names_lock_if_not_held();
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(24);
    if let Ok(env_p) = std::env::var("MENYOO_NAMES_PATH") {
        let trimmed = env_p.trim();
        if !trimmed.is_empty() {
            let pb = PathBuf::from(trimmed);
            if pb.is_dir() {
                push_unique_candidate(&mut candidates, pb.join("names.json"));
            } else {
                push_unique_candidate(&mut candidates, pb);
            }
        }
    }
    push_unique_candidate(&mut candidates, dir.join("names.json"));
    push_unique_candidate(&mut candidates, dir.join("menyooStuff").join("names.json"));
    push_unique_candidate(&mut candidates, dir.join("config").join("names.json"));
    if let Some(parent) = dir.parent() {
        push_unique_candidate(&mut candidates, parent.join("menyooStuff").join("names.json"));
        push_unique_candidate(&mut candidates, parent.join("names.json"));
        push_unique_candidate(&mut candidates, parent.join("config").join("names.json"));
        if let Some(grandparent) = parent.parent() {
            push_unique_candidate(&mut candidates, grandparent.join("menyooStuff").join("names.json"));
            push_unique_candidate(&mut candidates, grandparent.join("config").join("names.json"));
            push_unique_candidate(&mut candidates, grandparent.join("names.json"));
        }
    }
    if let Some(dll_dir) = current_module_dir() {
        push_unique_candidate(&mut candidates, dll_dir.join("menyooStuff").join("names.json"));
        push_unique_candidate(&mut candidates, dll_dir.join("config").join("names.json"));
        push_unique_candidate(&mut candidates, dll_dir.join("names.json"));
        if let Some(dll_parent) = dll_dir.parent() {
            push_unique_candidate(&mut candidates, dll_parent.join("menyooStuff").join("names.json"));
            push_unique_candidate(&mut candidates, dll_parent.join("config").join("names.json"));
            push_unique_candidate(&mut candidates, dll_parent.join("names.json"));
            if let Some(dll_gp) = dll_parent.parent() {
                push_unique_candidate(&mut candidates, dll_gp.join("menyooStuff").join("names.json"));
                push_unique_candidate(&mut candidates, dll_gp.join("config").join("names.json"));
            }
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        push_unique_candidate(&mut candidates, exe_dir.join("menyooStuff").join("names.json"));
        push_unique_candidate(&mut candidates, exe_dir.join("config").join("names.json"));
        push_unique_candidate(&mut candidates, exe_dir.join("names.json"));
        if let Some(exe_parent) = exe_dir.parent() {
            push_unique_candidate(&mut candidates, exe_parent.join("menyooStuff").join("names.json"));
            push_unique_candidate(&mut candidates, exe_parent.join("config").join("names.json"));
            if let Some(exe_gp) = exe_parent.parent() {
                push_unique_candidate(&mut candidates, exe_gp.join("menyooStuff").join("names.json"));
                push_unique_candidate(&mut candidates, exe_gp.join("config").join("names.json"));
            }
        }
    }
    #[cfg(not(test))]
    if let Ok(cwd) = std::env::current_dir() {
        push_unique_candidate(&mut candidates, cwd.join("menyooStuff").join("names.json"));
        push_unique_candidate(&mut candidates, cwd.join("config").join("names.json"));
        push_unique_candidate(&mut candidates, cwd.join("names.json"));
        if let Some(cwd_parent) = cwd.parent() {
            push_unique_candidate(&mut candidates, cwd_parent.join("menyooStuff").join("names.json"));
        }
    }

    const MAX_NAMES_JSON_BYTES: u64 = 32 * 1024 * 1024;
    let mut chosen = NameTable::default();
    for cand in candidates {
        if cand
            .metadata()
            .map(|m| m.len() > MAX_NAMES_JSON_BYTES)
            .unwrap_or(false)
        {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&cand) {
            let parsed = NameTable::parse_json(&text);
            if parsed.total() > 0 {
                chosen = parsed;
                break;
            }
        }
    }

    let total = chosen.total();
    let mut guard = global_table().write().unwrap_or_else(|e| e.into_inner());
    if total > 0 {
        *guard = chosen;
        LOADED_FROM_EMBEDDED.store(false, Ordering::Relaxed);
        return total;
    }
    // Never wipe an already-populated `NAME_TABLE` (e.g. prior disk load) if a later reload
    // scans an empty folder; only fall back to the embedded compact UTF-8 catalog when cold!
    let existing = guard.total();
    if existing > 0 {
        return existing;
    }
    if let Some(text) = embedded_names_str() {
        let parsed = NameTable::parse_json(text);
        let emb_total = parsed.total();
        if emb_total > 0 {
            *guard = parsed;
            LOADED_FROM_EMBEDDED.store(true, Ordering::Relaxed);
            return emb_total;
        }
    }
    0
}

/// Total entries currently loaded in the global `names.json` lookup table.
pub fn total_count() -> usize {
    global_table()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .total()
}

/// Looks up a ped model entry by its 64-bit model hash.
pub fn lookup_ped(hash64: u64) -> Option<PedNameEntry> {
    if hash64 == 0 {
        return None;
    }
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.peds.get(&hash64).cloned()
}

/// Exhaustively classifies any ped into a separated `PedSkinGroup` using clean generic
/// category/model/label heuristics. Never returns `None` so zero models are ever dropped.
pub fn classify_ped_skin_group(
    category: PedCatalogCategory,
    model: &str,
    display_name: &str,
    is_law: bool,
) -> PedSkinGroup {
    match category {
        PedCatalogCategory::Player => return PedSkinGroup::Player,
        PedCatalogCategory::Animal => return PedSkinGroup::Animal,
        PedCatalogCategory::Npc => {}
    }

    let m = model.trim().to_ascii_lowercase();
    let n = display_name.trim().to_ascii_lowercase();

    const LAW_PREFIXES: &[&str] = &[
        "s_m_y_cop",
        "s_f_y_cop",
        "s_m_y_sheriff",
        "s_f_y_sheriff",
        "s_m_y_swat",
        "s_m_y_hwaycop",
        "s_m_y_ranger",
        "s_m_y_fireman",
        "s_m_m_paramedic",
        "s_m_m_security",
        "s_m_m_marine",
        "s_m_y_marine",
        "s_m_m_armoured",
        "s_m_y_uscg",
        "s_m_m_fib",
        "s_m_m_cia",
    ];
    const LAW_PHRASES: &[&str] = &[
        "police",
        "sheriff",
        "swat",
        "officer",
        "deputy",
        "trooper",
        "firefighter",
        "paramedic",
        "security",
        "coast guard",
        "military",
        "marine",
        "ranger",
        "marshal",
        "detective",
        "guard",
    ];
    let has_law_tok = n
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| matches!(t, "cop" | "cops" | "emt" | "army" | "law"));
    if is_law
        || LAW_PREFIXES.iter().any(|p| m.starts_with(p))
        || LAW_PHRASES.iter().any(|p| n.contains(p))
        || has_law_tok
    {
        return PedSkinGroup::LawAndService;
    }

    const GANG_PHRASES: &[&str] = &[
        "gang",
        "cartel",
        "mafia",
        "thug",
        "enforcer",
        "smuggler",
        "bandit",
        "outlaw",
        "pirate",
        "robber",
        "heist",
    ];
    let has_hostile_biker = n.contains("biker") && !n.contains("mountain biker");
    let has_mob_tok = n
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| t == "mob");
    if m.starts_with("g_m_")
        || m.starts_with("g_f_")
        || GANG_PHRASES.iter().any(|p| n.contains(p))
        || has_hostile_biker
        || has_mob_tok
    {
        return PedSkinGroup::GangAndHostile;
    }

    const STORY_PREFIXES: &[&str] = &[
        "cs_", "csc_", "css_", "cti_", "ig_", "m_", "ie_", "cmp_", "com_", "act_", "ag_", "ex_",
    ];
    const STORY_LABEL_PREFIXES: &[&str] = &[
        "story:",
        "mission:",
        "cutscene:",
        "camp:",
        "contact:",
        "side chapter:",
        "side:",
        "ambient encounter:",
        "encounter:",
        "activity:",
        "script npc:",
        "pilot npc:",
        "discovery:",
        "extra:",
        "special:",
    ];
    if STORY_PREFIXES.iter().any(|p| m.starts_with(p))
        || STORY_LABEL_PREFIXES.iter().any(|p| n.starts_with(p))
    {
        return PedSkinGroup::StoryMission;
    }

    if m.starts_with("a_f_") || m.starts_with("s_f_") || m.starts_with("u_f_") || n.contains("(f)") || m.contains("_f_") {
        return PedSkinGroup::FemaleCivilian;
    }
    if m.starts_with("a_m_") || m.starts_with("s_m_") || m.starts_with("u_m_") || n.contains("(m)") || m.contains("_m_") {
        return PedSkinGroup::MaleCivilian;
    }

    PedSkinGroup::OtherNpc
}

/// Convenience wrapper classifying a loaded `PedNameEntry` into its `PedSkinGroup`.
pub fn classify_ped_entry(entry: &PedNameEntry, is_law: bool) -> PedSkinGroup {
    classify_ped_skin_group(entry.category, &entry.model, &entry.name, is_law)
}

/// Returns all loaded ped catalog entries `(hash64, PedNameEntry)` sorted deterministically
/// by `hash64`.
pub fn peds() -> Vec<(u64, PedNameEntry)> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<(u64, PedNameEntry)> = guard
        .peds
        .iter()
        .map(|(&h, e)| (h, e.clone()))
        .collect();
    out.sort_unstable_by_key(|(h, _)| *h);
    out
}

/// Looks up a vehicle display name by its 64-bit model hash.
pub fn lookup_vehicle(hash64: u64) -> Option<String> {
    if hash64 == 0 {
        return None;
    }
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.vehicles.get(&hash64).cloned()
}

/// Looks up a weapon display name by its 32-bit hash.
pub fn lookup_weapon(hash32: u32) -> Option<String> {
    if hash32 == 0 {
        return None;
    }
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.weapons.get(&hash32).cloned()
}

/// Returns loaded entry counts as `(peds, vehicles, weapons, outfits)`.
pub fn stats() -> (usize, usize, usize, usize) {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    (
        guard.peds.len(),
        guard.vehicles.len(),
        guard.weapons.len(),
        guard.outfits.len(),
    )
}

/// Returns all loaded animation clips from external `names.json` (`"animations"`).
pub fn animations() -> Vec<AnimCatalogEntry> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.animations.clone()
}

/// Returns all loaded individual wardrobe items from external `names.json` (`"wardrobe_items"`).
pub fn wardrobe_items() -> Vec<WardrobeItemEntry> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.wardrobe_items.clone()
}

/// Returns all loaded mission entries from external `names.json` (`"missions"`).
pub fn missions() -> Vec<MissionCatalogEntry> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.missions.clone()
}

/// Returns all loaded body morph expression entries from external `names.json` (`"body_morphs"`).
pub fn body_morphs() -> Vec<BodyMorphEntry> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.body_morphs.clone()
}

/// Returns all loaded tattoo catalog entries from external `names.json` (`"tattoos"`).
pub fn tattoos() -> Vec<TattooEntry> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.tattoos.clone()
}

/// Returns a deduplicated, sorted list of all non-zero tattoo category hashes (`cat_hash`)
/// loaded from external `names.json`, for one-click removal of all equipped tattoos.
pub fn tattoo_category_hashes() -> Vec<u32> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.tattoo_cat_hashes.clone()
}

/// Looks up a tattoo entry's metadata (zone, slot, display name, category hash, gender) by `item_hash`.
pub fn lookup_tattoo(item_hash: u32) -> Option<TattooEntry> {
    if item_hash == 0 {
        return None;
    }
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    let &idx = guard.tattoos_by_hash.get(&item_hash)?;
    guard.tattoos.get(idx).cloned()
}

/// Returns loaded Schema v4 catalog counts as `(body_morphs, tattoos)`.
pub fn wave6_stats() -> (usize, usize) {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    (guard.body_morphs.len(), guard.tattoos.len())
}

/// Normalizes any gender string (`"M"`, `"male"`, `"F"`, `"female"`, `"U"`, `"unisex"`, `"any"`)
/// into the canonical Schema v5 code (`"M"`, `"F"`, or `"U"`).
pub fn normalize_gender_code(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "m" | "male" => "M",
        "f" | "female" => "F",
        _ => "U",
    }
}

/// Returns `true` when `slot` is a hairstyle, hair color, or facial-hair grooming category.
pub fn is_grooming_slot(slot: &str) -> bool {
    matches!(
        slot.trim().to_ascii_lowercase().as_str(),
        "hair" | "haircolor" | "beard" | "mustache" | "stubble"
    )
}

/// Tests whether an item/outfit gender (`"M"`/`"F"`/`"U"` or legacy `"male"`/`"female"`/`"any"`)
/// matches a UI filter (`"all"`, `"M"`/`"male"`, `"F"`/`"female"`, `"U"`/`"unisex"`/`"any"`,
/// or ped-auto filters `"M+U"`/`"F+U"` which include unisex items for that ped).
pub fn gender_matches(entry_gender: &str, filter: &str) -> bool {
    let f = filter.trim().to_ascii_lowercase();
    if f.is_empty() || f == "all" {
        return true;
    }
    let g = normalize_gender_code(entry_gender);
    match f.as_str() {
        "m" | "male" => g == "M",
        "f" | "female" => g == "F",
        "u" | "unisex" | "any" | "shared" => g == "U",
        "m+u" | "auto_m" => g == "M" || g == "U",
        "f+u" | "auto_f" => g == "F" || g == "U",
        _ => true,
    }
}

/// Returns wardrobe items filtered by gender (`"all"`, `"M"`, `"F"`, `"U"`, `"M+U"`, `"F+U"`)
/// and optional `grooming_only` flag (`hair`/`beard`/`mustache`/`stubble`).
pub fn wardrobe_items_filtered(gender_filter: &str, grooming_only: bool) -> Vec<WardrobeItemEntry> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard
        .wardrobe_items
        .iter()
        .filter(|it| {
            (!grooming_only || it.grooming) && gender_matches(&it.gender, gender_filter)
        })
        .cloned()
        .collect()
}

/// Returns all loaded inventory consumable / buff / tool / valuable items from external `names.json` (`"items"`).
pub fn inventory_items() -> Vec<InventoryItemEntry> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.items.clone()
}

/// Returns all loaded world atlas / secret location entries from external `names.json` (`"locations"`).
pub fn locations() -> Vec<LocationEntry> {
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard.locations.clone()
}

/// Humanizes a raw vehicle mod slot/item identifier (e.g. `slotid_vmod_front_bumper`,
/// `vehiclemod_spoiler_gt_02`) into clean Title Case with automotive acronyms preserved.
/// Already-humanized labels (e.g. `"Widebody Street Kit"`) pass through verbatim.
pub fn humanize_mod_token(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let has_raw_prefix = lower.starts_with("slotid_vmod_")
        || lower.starts_with("slotid_")
        || lower.starts_with("vehiclemod_")
        || lower.starts_with("vehmod_")
        || lower.starts_with("vmod_")
        || lower.starts_with("cmn_");
    if !has_raw_prefix && (trimmed.contains(' ') || !trimmed.contains('_')) {
        return trimmed.to_owned();
    }
    let stripped = lower
        .strip_prefix("slotid_vmod_")
        .or_else(|| lower.strip_prefix("slotid_"))
        .or_else(|| lower.strip_prefix("vehiclemod_"))
        .or_else(|| lower.strip_prefix("vehmod_"))
        .or_else(|| lower.strip_prefix("vmod_"))
        .or_else(|| lower.strip_prefix("cmn_"))
        .unwrap_or(&lower);
    let mut parts: Vec<String> = Vec::new();
    for tok in stripped.split('_').filter(|s| !s.is_empty()) {
        let formatted = match tok {
            "gt" | "gtr" | "rs" | "ss" | "st" | "led" | "hid" | "uv" | "v6" | "v8" | "v10"
            | "v12" | "awd" | "rwd" | "fwd" | "4wd" | "abs" | "nos" | "rpm" | "gps" | "suv"
            | "atv" | "hud" | "lsc" | "oem" | "hd" | "xl" | "xxl" | "2d" | "3d" | "4x4"
            | "vfx" => tok.to_ascii_uppercase(),
            "bumf" => "Front Bumper".to_owned(),
            "bumr" | "bumr2" => "Rear Bumper".to_owned(),
            "stwheel" => "Steering Wheel".to_owned(),
            "lplate" => "License Plate".to_owned(),
            "pframe" => "Plate Frame".to_owned(),
            "brakedisc" => "Brake Disc".to_owned(),
            "histr" => "High-Street".to_owned(),
            "hrmu" => "Hot Rod Muscle".to_owned(),
            "offr" => "Off-Road".to_owned(),
            "allbk" => "Bike".to_owned(),
            "chopbk" => "Chopper".to_owned(),
            "scootbk" => "Scooter".to_owned(),
            "offrbk" => "Dirt Bike".to_owned(),
            "sprtbk" => "Sportbike".to_owned(),
            "wheeliebar" => "Wheelie Bar".to_owned(),
            "dmg" => "Damaged".to_owned(),
            _ if tok.bytes().all(|b| b.is_ascii_digit()) => {
                let no_zero = tok.trim_start_matches('0');
                if no_zero.is_empty() {
                    "0".to_owned()
                } else {
                    no_zero.to_owned()
                }
            }
            _ => {
                let mut chars = tok.chars();
                match chars.next() {
                    Some(first) => {
                        let mut w = String::with_capacity(tok.len());
                        w.extend(first.to_uppercase());
                        w.push_str(chars.as_str());
                        w
                    }
                    None => continue,
                }
            }
        };
        parts.push(formatted);
    }
    if parts.is_empty() {
        trimmed.to_owned()
    } else {
        parts.join(" ")
    }
}

/// Looks up a human-readable vehicle mod / composite preset item label by its 32-bit item hash
/// from external `names.json` (`"vehicle_mod_items"`), humanizing any raw token if needed.
pub fn lookup_mod_item(hash32: u32) -> Option<String> {
    if hash32 == 0 {
        return None;
    }
    let guard = global_table().read().unwrap_or_else(|e| e.into_inner());
    guard
        .vehicle_mod_items
        .get(&hash32)
        .map(|s| humanize_mod_token(s))
        .filter(|s| !s.is_empty())
}

/// Looks up a human-readable vehicle mod category / slot label by its 32-bit category hash
/// (`slotid_vmod_*`) from external `names.json` (`"vehicle_mod_items"`).
pub fn lookup_mod_slot(cat_hash32: u32) -> Option<String> {
    lookup_mod_item(cat_hash32)
}

/// Returns `true` for sports balls, minigame throwables, and novelty toys that belong in
/// `"Props & Toys"` rather than combat `"Heavy & Throwables"` folders (`GH #126`).
pub fn is_prop_or_toy_weapon_name(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    if n.is_empty()
        || n.contains("bat")
        || n.contains("club")
        || n.contains("racket")
        || n.contains("cue")
    {
        return false;
    }
    [
        "football",
        "basketball",
        "volleyball",
        "soccer",
        "rugby",
        "beach ball",
        "baseball",
        "softball",
        "tennis ball",
        "golf ball",
        "frisbee",
        "disc",
        "easter egg",
        "snowball",
        "water balloon",
        "toy",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// Infers a ped's catalog category from its model identifier or display name using
/// generic naming heuristics (`player_` -> `Player`, `a_c_` / animal terms -> `Animal`,
/// otherwise `Npc`).
pub fn infer_ped_category(model_or_name: &str) -> PedCatalogCategory {
    let lower = model_or_name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return PedCatalogCategory::Npc;
    }
    if lower.starts_with("player_")
        || lower == "player"
        || lower.contains("protagonist")
        || lower.starts_with("mp_m_freemode")
        || lower.starts_with("mp_f_freemode")
    {
        return PedCatalogCategory::Player;
    }
    if lower.starts_with("a_c_") {
        return PedCatalogCategory::Animal;
    }

    // Whole-token animal keyword check avoids false positives (e.g. "pirate" != "rat").
    for tok in lower.split(|c: char| !c.is_ascii_alphanumeric()) {
        if tok.is_empty() {
            continue;
        }
        if is_animal_token(tok) {
            return PedCatalogCategory::Animal;
        }
    }
    PedCatalogCategory::Npc
}

fn is_animal_token(tok: &str) -> bool {
    const EXACT_ANIMALS: &[&str] = &[
        "animal",
        "animals",
        "wildlife",
        "creature",
        "dog",
        "dogs",
        "puppy",
        "hound",
        "terrier",
        "shepherd",
        "retriever",
        "spaniel",
        "poodle",
        "pinscher",
        "doberman",
        "rottweiler",
        "husky",
        "chihuahua",
        "pug",
        "bulldog",
        "pitbull",
        "dachshund",
        "beagle",
        "boxer",
        "collie",
        "corgi",
        "maltese",
        "dalmatian",
        "cat",
        "cats",
        "kitten",
        "panther",
        "cougar",
        "puma",
        "bobcat",
        "lynx",
        "lion",
        "tiger",
        "jaguar",
        "leopard",
        "wolf",
        "coyote",
        "fox",
        "bear",
        "deer",
        "buck",
        "doe",
        "elk",
        "moose",
        "boar",
        "pig",
        "hog",
        "cow",
        "bull",
        "calf",
        "horse",
        "pony",
        "donkey",
        "mule",
        "goat",
        "sheep",
        "ram",
        "lamb",
        "rabbit",
        "hare",
        "squirrel",
        "raccoon",
        "opossum",
        "possum",
        "skunk",
        "otter",
        "beaver",
        "badger",
        "armadillo",
        "bat",
        "rat",
        "mouse",
        "monkey",
        "chimp",
        "gorilla",
        "ape",
        "bird",
        "birds",
        "eagle",
        "hawk",
        "falcon",
        "osprey",
        "owl",
        "vulture",
        "crow",
        "raven",
        "pigeon",
        "dove",
        "seagull",
        "gull",
        "pelican",
        "heron",
        "egret",
        "crane",
        "stork",
        "ibis",
        "flamingo",
        "duck",
        "goose",
        "swan",
        "chicken",
        "hen",
        "rooster",
        "turkey",
        "parrot",
        "macaw",
        "toucan",
        "woodpecker",
        "oriole",
        "cardinal",
        "sparrow",
        "robin",
        "jay",
        "finch",
        "swallow",
        "cormorant",
        "anhinga",
        "spoonbill",
        "sandpiper",
        "sanderling",
        "killdeer",
        "plover",
        "tern",
        "alligator",
        "gator",
        "crocodile",
        "croc",
        "caiman",
        "snake",
        "python",
        "boa",
        "viper",
        "cobra",
        "rattlesnake",
        "cottonmouth",
        "lizard",
        "iguana",
        "gecko",
        "monitor",
        "anole",
        "skink",
        "turtle",
        "tortoise",
        "terrapin",
        "frog",
        "toad",
        "salamander",
        "newt",
        "fish",
        "shark",
        "whale",
        "orca",
        "dolphin",
        "porpoise",
        "manatee",
        "seal",
        "walrus",
        "stingray",
        "manta",
        "ray",
        "barracuda",
        "tarpon",
        "marlin",
        "sailfish",
        "tuna",
        "snapper",
        "grouper",
        "bass",
        "trout",
        "salmon",
        "catfish",
        "gar",
        "snook",
        "cobia",
        "mackerel",
        "mullet",
        "perch",
        "pike",
        "pickerel",
        "pickeral",
        "eel",
        "crab",
        "lobster",
        "shrimp",
        "crawfish",
        "octopus",
        "squid",
        "jellyfish",
        "starfish",
        "clam",
        "oyster",
        "insect",
        "spider",
        "beetle",
        "butterfly",
        "moth",
        "dragonfly",
        "bee",
        "wasp",
    ];
    if EXACT_ANIMALS.contains(&tok) {
        return true;
    }
    const COMPOUND_SUFFIXES: &[&str] = &[
        "fish",
        "bird",
        "shark",
        "snake",
        "whale",
        "hound",
        "terrier",
        "shepherd",
        "retriever",
        "spaniel",
        "poodle",
        "pinscher",
        "gator",
        "alligator",
        "crocodile",
        "turtle",
        "lizard",
        "iguana",
        "frog",
        "toad",
        "crab",
        "duck",
        "goose",
        "gull",
        "hawk",
        "eagle",
        "owl",
        "heron",
        "egret",
        "crane",
        "deer",
        "rabbit",
        "squirrel",
        "panther",
        "dolphin",
        "stingray",
    ];
    tok.len() >= 6 && COMPOUND_SUFFIXES.iter().any(|suf| tok.ends_with(suf))
}

fn parse_hex_u64(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let hex = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u64::from_str_radix(hex, 16).ok().filter(|&v| v != 0)
}

fn parse_hex_u32(raw: &str) -> Option<u32> {
    let v = parse_hex_u64(raw)?;
    u32::try_from(v).ok().filter(|&x| x != 0)
}

fn parse_peds_section(val: JsonValue, out: &mut HashMap<u64, PedNameEntry>) {
    match val {
        JsonValue::Object(entries) => {
            for (key, entry_val) in entries {
                let Some(hash) = parse_hex_u64(&key) else {
                    continue;
                };
                if let Some(entry) = decode_ped_entry(entry_val) {
                    out.insert(hash, entry);
                }
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                let JsonValue::Object(fields) = item else {
                    continue;
                };
                let mut hash = None;
                let mut model = String::new();
                let mut name = String::new();
                let mut cat_str: Option<String> = None;
                for (k, v) in fields {
                    match k.as_str() {
                        "hash64" | "hash" => {
                            if let JsonValue::String(s) = v {
                                hash = parse_hex_u64(&s);
                            }
                        }
                        "model" => {
                            if let JsonValue::String(s) = v {
                                model = s;
                            }
                        }
                        "name" | "display_name" => {
                            if let JsonValue::String(s) = v {
                                name = s;
                            }
                        }
                        "category" => {
                            if let JsonValue::String(s) = v {
                                cat_str = Some(s);
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(h) = hash
                    && let Some(entry) = build_ped_entry(model, name, cat_str)
                {
                    out.insert(h, entry);
                }
            }
        }
        _ => {}
    }
}

fn decode_ped_entry(val: JsonValue) -> Option<PedNameEntry> {
    match val {
        JsonValue::String(s) => {
            let t = s.trim().to_owned();
            if t.is_empty() {
                return None;
            }
            let cat = infer_ped_category(&t);
            Some(PedNameEntry {
                model: String::new(),
                name: t,
                category: cat,
            })
        }
        JsonValue::Object(fields) => {
            let mut model = String::new();
            let mut name = String::new();
            let mut cat_str: Option<String> = None;
            for (k, v) in fields {
                match k.as_str() {
                    "model" => {
                        if let JsonValue::String(s) = v {
                            model = s;
                        }
                    }
                    "name" | "display_name" => {
                        if let JsonValue::String(s) = v {
                            name = s;
                        }
                    }
                    "category" => {
                        if let JsonValue::String(s) = v {
                            cat_str = Some(s);
                        }
                    }
                    _ => {}
                }
            }
            build_ped_entry(model, name, cat_str)
        }
        _ => None,
    }
}

fn build_ped_entry(
    model: String,
    name: String,
    cat_str: Option<String>,
) -> Option<PedNameEntry> {
    let model = model.trim().to_owned();
    let mut name = name.trim().to_owned();
    if name.is_empty() {
        if model.is_empty() {
            return None;
        }
        name = model.clone();
    }
    let category = match cat_str {
        Some(c) if !c.trim().is_empty() => PedCatalogCategory::parse(&c),
        _ => {
            let probe = if !model.is_empty() { &model } else { &name };
            let c = infer_ped_category(probe);
            if c == PedCatalogCategory::Npc && !model.is_empty() && name != model {
                infer_ped_category(&name)
            } else {
                c
            }
        }
    };
    Some(PedNameEntry {
        model,
        name,
        category,
    })
}

fn parse_u64_name_section(val: JsonValue, out: &mut HashMap<u64, String>) {
    match val {
        JsonValue::Object(entries) => {
            for (key, entry_val) in entries {
                let Some(hash) = parse_hex_u64(&key) else {
                    continue;
                };
                if let Some(name) = extract_display_string(entry_val) {
                    out.insert(hash, name);
                }
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                let JsonValue::Object(fields) = item else {
                    continue;
                };
                let mut hash = None;
                let mut name = None;
                for (k, v) in fields {
                    match k.as_str() {
                        "hash64" | "hash" => {
                            if let JsonValue::String(s) = v {
                                hash = parse_hex_u64(&s);
                            }
                        }
                        "name" | "display_name" => {
                            if let JsonValue::String(s) = v {
                                let t = s.trim().to_owned();
                                if !t.is_empty() {
                                    name = Some(t);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let (Some(h), Some(n)) = (hash, name) {
                    out.insert(h, n);
                }
            }
        }
        _ => {}
    }
}

fn parse_u32_name_section(val: JsonValue, out: &mut HashMap<u32, String>) {
    match val {
        JsonValue::Object(entries) => {
            for (key, entry_val) in entries {
                let Some(hash) = parse_hex_u32(&key) else {
                    continue;
                };
                if let Some(name) = extract_display_string(entry_val) {
                    out.insert(hash, name);
                }
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                let JsonValue::Object(fields) = item else {
                    continue;
                };
                let mut hash = None;
                let mut name = None;
                for (k, v) in fields {
                    match k.as_str() {
                        "hash32" | "handle" | "hash" => {
                            if let JsonValue::String(s) = v {
                                hash = parse_hex_u32(&s);
                            }
                        }
                        "name" | "display_name" => {
                            if let JsonValue::String(s) = v {
                                let t = s.trim().to_owned();
                                if !t.is_empty() {
                                    name = Some(t);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let (Some(h), Some(n)) = (hash, name) {
                    out.insert(h, n);
                }
            }
        }
        _ => {}
    }
}

fn extract_display_string(val: JsonValue) -> Option<String> {
    match val {
        JsonValue::String(s) => {
            let t = s.trim().to_owned();
            (!t.is_empty()).then_some(t)
        }
        JsonValue::Object(fields) => {
            let mut fallback = None;
            for (k, v) in fields {
                if let JsonValue::String(s) = v {
                    let t = s.trim().to_owned();
                    if t.is_empty() {
                        continue;
                    }
                    if k == "name" || k == "display_name" {
                        return Some(t);
                    }
                    if k == "model" && fallback.is_none() {
                        fallback = Some(t);
                    }
                }
            }
            fallback
        }
        _ => None,
    }
}

fn parse_animations_section(val: JsonValue, out: &mut Vec<AnimCatalogEntry>) {
    let JsonValue::Array(items) = val else {
        return;
    };
    out.reserve(items.len());
    for item in items {
        let JsonValue::Object(fields) = item else {
            continue;
        };
        let mut category = String::new();
        let mut name = String::new();
        let mut dict_hash = 0u32;
        let mut clip_hash = 0u32;
        let mut looped = false;
        let mut upper_body = false;

        for (k, v) in fields {
            match k.as_str() {
                "category" => {
                    if let JsonValue::String(s) = v {
                        category = s.trim().to_owned();
                    }
                }
                "name" | "display_name" => {
                    if let JsonValue::String(s) = v {
                        name = s.trim().to_owned();
                    }
                }
                "dict_hash" | "dict_hash32" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        dict_hash = h;
                    }
                }
                "clip_hash" | "clip_hash32" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        clip_hash = h;
                    }
                }
                "looped" | "loop" => {
                    if let JsonValue::Bool(b) = v {
                        looped = b;
                    }
                }
                "upper_body" => {
                    if let JsonValue::Bool(b) = v {
                        upper_body = b;
                    }
                }
                _ => {}
            }
        }
        if dict_hash == 0 || clip_hash == 0 || name.is_empty() {
            continue;
        }
        if category.is_empty() {
            category = "General".to_owned();
        }
        out.push(AnimCatalogEntry {
            category,
            name,
            dict_hash,
            clip_hash,
            looped,
            upper_body,
        });
    }
}

fn parse_outfits_section(val: JsonValue, out: &mut HashMap<u32, OutfitNameEntry>) {
    match val {
        JsonValue::Object(entries) => {
            for (key, entry_val) in entries {
                let Some(hash) = parse_hex_u32(&key) else {
                    continue;
                };
                match entry_val {
                    JsonValue::String(s) => {
                        let t = s.trim().to_owned();
                        if !t.is_empty() {
                            out.insert(
                                hash,
                                OutfitNameEntry {
                                    name: t,
                                    gender: "U".to_owned(),
                                },
                            );
                        }
                    }
                    JsonValue::Object(fields) => {
                        let mut name = String::new();
                        let mut gender = "U".to_owned();
                        for (k, v) in fields {
                            if let JsonValue::String(s) = v {
                                match k.as_str() {
                                    "name" | "display_name" => name = s.trim().to_owned(),
                                    "gender" => gender = normalize_gender_code(&s).to_owned(),
                                    _ => {}
                                }
                            }
                        }
                        if !name.is_empty() {
                            out.insert(hash, OutfitNameEntry { name, gender });
                        }
                    }
                    _ => {}
                }
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                let JsonValue::Object(fields) = item else {
                    continue;
                };
                let mut hash = None;
                let mut name = String::new();
                let mut gender = "U".to_owned();
                for (k, v) in fields {
                    if let JsonValue::String(s) = v {
                        match k.as_str() {
                            "hash32" | "handle" | "hash" => hash = parse_hex_u32(&s),
                            "name" | "display_name" => name = s.trim().to_owned(),
                            "gender" => gender = normalize_gender_code(&s).to_owned(),
                            _ => {}
                        }
                    }
                }
                if let Some(h) = hash
                    && !name.is_empty()
                {
                    out.insert(h, OutfitNameEntry { name, gender });
                }
            }
        }
        _ => {}
    }
}

fn parse_wardrobe_items_section(
    val: JsonValue,
    out: &mut Vec<WardrobeItemEntry>,
    by_hash: &mut HashMap<u32, usize>,
    var_overrides: &mut HashMap<u32, u32>,
) {
    let JsonValue::Array(items) = val else {
        return;
    };
    out.reserve(items.len());
    by_hash.reserve(items.len());
    for item in items {
        let JsonValue::Object(fields) = item else {
            continue;
        };
        let mut slot = String::new();
        let mut name = String::new();
        let mut item_hash = 0u32;
        let mut cat_hash = 0u32;
        let mut var_hash = 0u32;
        let mut gender = String::new();
        let mut grooming_explicit: Option<bool> = None;

        for (k, v) in fields {
            match k.as_str() {
                "slot" | "category" => {
                    if let JsonValue::String(s) = v {
                        slot = s.trim().to_owned();
                    }
                }
                "name" | "display_name" => {
                    if let JsonValue::String(s) = v {
                        name = s.trim().to_owned();
                    }
                }
                "item_hash" | "hash32" | "hash" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        item_hash = h;
                    }
                }
                "cat_hash" | "category_hash" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        cat_hash = h;
                    }
                }
                "var_hash" | "var" | "variation_hash" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        var_hash = h;
                    }
                }
                "gender" => {
                    if let JsonValue::String(s) = v {
                        gender = normalize_gender_code(&s).to_owned();
                    }
                }
                "grooming" => {
                    if let JsonValue::Bool(b) = v {
                        grooming_explicit = Some(b);
                    }
                }
                _ => {}
            }
        }
        if item_hash == 0 || name.is_empty() {
            continue;
        }
        if var_hash != 0 {
            var_overrides.entry(item_hash).or_insert(var_hash);
        }
        if slot.is_empty() {
            slot = "misc".to_owned();
        }
        if gender.is_empty() {
            gender = "U".to_owned();
        }
        let grooming = grooming_explicit.unwrap_or_else(|| is_grooming_slot(&slot));
        let idx = out.len();
        out.push(WardrobeItemEntry {
            slot,
            name,
            item_hash,
            cat_hash,
            gender,
            grooming,
        });
        by_hash.entry(item_hash).or_insert(idx);
    }
}

fn parse_u32_json(val: &JsonValue) -> Option<u32> {
    match val {
        JsonValue::Number(n) if n.is_finite() && *n >= 0.0 => Some(n.round() as u32),
        JsonValue::String(s) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

fn parse_inventory_items_section(
    val: JsonValue,
    out: &mut Vec<InventoryItemEntry>,
    by_hash: &mut HashMap<u32, usize>,
) {
    let JsonValue::Array(items) = val else {
        return;
    };
    out.reserve(items.len());
    by_hash.reserve(items.len());
    for item in items {
        let JsonValue::Object(fields) = item else {
            continue;
        };
        let mut category = String::new();
        let mut name = String::new();
        let mut desc = String::new();
        let mut item_hash = 0u32;
        let mut default_qty = 1u32;

        for (k, v) in fields {
            match k.as_str() {
                "category" | "group" => {
                    if let JsonValue::String(s) = v {
                        category = s.trim().to_owned();
                    }
                }
                "name" | "display_name" => {
                    if let JsonValue::String(s) = v {
                        name = s.trim().to_owned();
                    }
                }
                "desc" | "description" => {
                    if let JsonValue::String(s) = v {
                        desc = s.trim().to_owned();
                    }
                }
                "hash" | "item_hash" | "hash32" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        item_hash = h;
                    }
                }
                "default_qty" | "qty" | "quantity" => {
                    if let Some(q) = parse_u32_json(&v) {
                        default_qty = q.max(1);
                    }
                }
                _ => {}
            }
        }
        if item_hash == 0 || name.is_empty() {
            continue;
        }
        if category.is_empty() {
            category = "General".to_owned();
        }
        if by_hash.contains_key(&item_hash) {
            continue;
        }
        let idx = out.len();
        out.push(InventoryItemEntry {
            category,
            name,
            desc,
            item_hash,
            default_qty,
        });
        by_hash.insert(item_hash, idx);
    }
}

fn parse_locations_section(val: JsonValue, out: &mut Vec<LocationEntry>) {
    let JsonValue::Array(items) = val else {
        return;
    };
    out.reserve(items.len());
    for item in items {
        let JsonValue::Object(fields) = item else {
            continue;
        };
        let mut category = String::new();
        let mut name = String::new();
        let mut desc = String::new();
        let mut x: Option<f32> = None;
        let mut y: Option<f32> = None;
        let mut z: Option<f32> = None;

        for (k, v) in fields {
            match k.as_str() {
                "category" | "group" => {
                    if let JsonValue::String(s) = v {
                        category = s.trim().to_owned();
                    }
                }
                "name" | "display_name" | "title" => {
                    if let JsonValue::String(s) = v {
                        name = s.trim().to_owned();
                    }
                }
                "desc" | "description" => {
                    if let JsonValue::String(s) = v {
                        desc = s.trim().to_owned();
                    }
                }
                "x" => x = parse_f32_json(&v),
                "y" => y = parse_f32_json(&v),
                "z" => z = parse_f32_json(&v),
                _ => {}
            }
        }
        let (Some(x), Some(y), Some(z)) = (x, y, z) else {
            continue;
        };
        if name.is_empty() || (x == 0.0 && y == 0.0 && z == 0.0) {
            continue;
        }
        if category.is_empty() {
            category = "Landmarks".to_owned();
        }
        out.push(LocationEntry {
            category,
            name,
            x,
            y,
            z,
            desc,
        });
    }
}

fn parse_missions_section(val: JsonValue, out: &mut Vec<MissionCatalogEntry>) {
    let JsonValue::Array(items) = val else {
        return;
    };
    out.reserve(items.len());
    for item in items {
        let JsonValue::Object(fields) = item else {
            continue;
        };
        let mut chapter = String::new();
        let mut name = String::new();
        let mut description = String::new();
        let mut script_hash = 0u32;

        for (k, v) in fields {
            match k.as_str() {
                "chapter" | "category" => {
                    if let JsonValue::String(s) = v {
                        chapter = s.trim().to_owned();
                    }
                }
                "name" | "title" | "display_name" => {
                    if let JsonValue::String(s) = v {
                        name = s.trim().to_owned();
                    }
                }
                "description" | "desc" => {
                    if let JsonValue::String(s) = v {
                        description = s.trim().to_owned();
                    }
                }
                "script_hash" | "script_hash32" | "hash32" | "hash" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        script_hash = h;
                    }
                }
                _ => {}
            }
        }
        if script_hash == 0 || name.is_empty() {
            continue;
        }
        if chapter.is_empty() {
            chapter = "Story".to_owned();
        }
        out.push(MissionCatalogEntry {
            chapter,
            name,
            description,
            script_hash,
        });
    }
}

fn parse_stats_section(val: JsonValue, out: &mut HashMap<u32, (String, String)>) {
    let normalize_cat = |raw: &str| -> String {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fitness" | "body" | "nutrition" | "workout" => "fitness".to_owned(),
            "relationship" | "bond" | "trust" | "romance" => "relationship".to_owned(),
            "criminal" | "profile" | "reputation" | "crime" => "criminal".to_owned(),
            "combat" | "weapon" | "weapons" | "shooting" => "combat".to_owned(),
            "vehicle" | "vehicles" | "driving" | "racing" => "vehicle".to_owned(),
            "world" | "explore" | "exploration" | "activity" => "world".to_owned(),
            _ => "other".to_owned(),
        }
    };
    match val {
        JsonValue::Object(entries) => {
            for (key, entry_val) in entries {
                let Some(hash) = parse_hex_u32(&key) else {
                    continue;
                };
                match entry_val {
                    JsonValue::String(s) => {
                        let nm = s.trim().to_owned();
                        if !nm.is_empty() {
                            out.insert(hash, (nm, "other".to_owned()));
                        }
                    }
                    JsonValue::Object(fields) => {
                        let mut name = String::new();
                        let mut category = "other".to_owned();
                        for (k, v) in fields {
                            if let JsonValue::String(s) = v {
                                match k.as_str() {
                                    "name" | "display_name" => name = s.trim().to_owned(),
                                    "category" | "group" => category = normalize_cat(&s),
                                    _ => {}
                                }
                            }
                        }
                        if !name.is_empty() {
                            out.insert(hash, (name, category));
                        }
                    }
                    _ => {}
                }
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                let JsonValue::Object(fields) = item else {
                    continue;
                };
                let mut hash = None;
                let mut name = String::new();
                let mut category = "other".to_owned();
                for (k, v) in fields {
                    if let JsonValue::String(s) = v {
                        match k.as_str() {
                            "hash32" | "hash" | "stat_hash" => hash = parse_hex_u32(&s),
                            "name" | "display_name" => name = s.trim().to_owned(),
                            "category" | "group" => category = normalize_cat(&s),
                            _ => {}
                        }
                    }
                }
                if let Some(h) = hash
                    && !name.is_empty()
                {
                    out.insert(h, (name, category));
                }
            }
        }
        _ => {}
    }
}

fn parse_f32_json(val: &JsonValue) -> Option<f32> {
    match val {
        JsonValue::Number(n) if n.is_finite() => {
            let f = *n as f32;
            f.is_finite().then_some(f)
        }
        JsonValue::String(s) => {
            let f = s.trim().parse::<f32>().ok()?;
            f.is_finite().then_some(f)
        }
        _ => None,
    }
}

fn parse_body_morphs_section(val: JsonValue, out: &mut Vec<BodyMorphEntry>) {
    let JsonValue::Array(items) = val else {
        return;
    };
    out.reserve(items.len());
    for item in items {
        let JsonValue::Object(fields) = item else {
            continue;
        };
        let mut region = String::new();
        let mut name = String::new();
        let mut expr_hash = 0u32;
        let mut min = -1.0f32;
        let mut max = 1.5f32;

        for (k, v) in fields {
            match k.as_str() {
                "region" | "group" | "category" => {
                    if let JsonValue::String(s) = v {
                        region = s.trim().to_owned();
                    }
                }
                "name" | "display_name" => {
                    if let JsonValue::String(s) = v {
                        name = s.trim().to_owned();
                    }
                }
                "expr_hash" | "hash32" | "hash" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        expr_hash = h;
                    }
                }
                "min" | "min_val" | "recommended_slider_min" => {
                    if let Some(f) = parse_f32_json(&v) {
                        min = f;
                    }
                }
                "max" | "max_val" | "recommended_slider_max" => {
                    if let Some(f) = parse_f32_json(&v) {
                        max = f;
                    }
                }
                _ => {}
            }
        }
        if expr_hash == 0 || name.is_empty() {
            continue;
        }
        if region.is_empty() {
            region = "Body".to_owned();
        }
        if min > max {
            std::mem::swap(&mut min, &mut max);
        } else if (max - min).abs() < f32::EPSILON {
            min = -1.0;
            max = 1.5;
        }
        out.push(BodyMorphEntry {
            region,
            name,
            expr_hash,
            min,
            max,
        });
    }
}

fn parse_tattoos_section(
    val: JsonValue,
    out: &mut Vec<TattooEntry>,
    by_hash: &mut HashMap<u32, usize>,
    cat_hashes: &mut Vec<u32>,
) {
    let JsonValue::Array(items) = val else {
        return;
    };
    out.reserve(items.len());
    by_hash.reserve(items.len());
    for item in items {
        let JsonValue::Object(fields) = item else {
            continue;
        };
        let mut zone = String::new();
        let mut slot = String::new();
        let mut name = String::new();
        let mut item_hash = 0u32;
        let mut cat_hash = 0u32;
        let mut gender = String::new();

        for (k, v) in fields {
            match k.as_str() {
                "zone" | "region" | "body_zone" => {
                    if let JsonValue::String(s) = v {
                        zone = s.trim().to_owned();
                    }
                }
                "slot" | "slot_raw" | "category" => {
                    if let JsonValue::String(s) = v {
                        slot = s.trim().to_owned();
                    }
                }
                "name" | "display_name" => {
                    if let JsonValue::String(s) = v {
                        name = s.trim().to_owned();
                    }
                }
                "item_hash" | "hash32" | "hash" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        item_hash = h;
                    }
                }
                "cat_hash" | "category_hash" | "slot_hash" => {
                    if let JsonValue::String(s) = v
                        && let Some(h) = parse_hex_u32(&s)
                    {
                        cat_hash = h;
                    }
                }
                "gender" => {
                    if let JsonValue::String(s) = v {
                        gender = match s.trim().to_ascii_lowercase().as_str() {
                            "male" | "m" => "male".to_owned(),
                            "female" | "f" => "female".to_owned(),
                            _ => "any".to_owned(),
                        };
                    }
                }
                _ => {}
            }
        }
        if item_hash == 0 || name.is_empty() {
            continue;
        }
        if zone.is_empty() {
            zone = "Other".to_owned();
        }
        if slot.is_empty() {
            slot = zone.to_ascii_lowercase();
        }
        if gender.is_empty() {
            gender = "any".to_owned();
        }
        if cat_hash != 0 {
            cat_hashes.push(cat_hash);
        }
        let idx = out.len();
        out.push(TattooEntry {
            zone,
            slot,
            name,
            item_hash,
            cat_hash,
            gender,
        });
        by_hash.entry(item_hash).or_insert(idx);
    }
    cat_hashes.sort_unstable();
    cat_hashes.dedup();
}

// ---------------------------------------------------------------------------
// Minimal std-only recursive-descent JSON parser (UTF-8 + \uXXXX safe)
// ---------------------------------------------------------------------------

#[derive(Debug)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(Vec<(String, JsonValue)>),
}

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    const MAX_DEPTH: usize = 32;

    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            depth: 0,
        }
    }

    fn parse(&mut self) -> Option<JsonValue> {
        self.skip_ws();
        let val = self.parse_value()?;
        self.skip_ws();
        (self.pos == self.bytes.len()).then_some(val)
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Option<JsonValue> {
        self.skip_ws();
        match self.peek()? {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => self.consume_lit(b"true").then_some(JsonValue::Bool(true)),
            b'f' => self.consume_lit(b"false").then_some(JsonValue::Bool(false)),
            b'n' => self.consume_lit(b"null").then_some(JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number().map(JsonValue::Number),
            _ => None,
        }
    }

    fn consume_lit(&mut self, lit: &[u8]) -> bool {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
    }

    fn parse_number(&mut self) -> Option<f64> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == digits_start {
            self.pos = start;
            return None;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return None;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return None;
            }
        }
        self.src[start..self.pos].parse::<f64>().ok()
    }

    fn parse_object(&mut self) -> Option<JsonValue> {
        if self.depth >= Self::MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Some(JsonValue::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return None;
            }
            self.pos += 1;
            let val = self.parse_value()?;
            entries.push((key, val));
            self.skip_ws();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                }
                b'}' => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Some(JsonValue::Object(entries));
                }
                _ => return None,
            }
        }
    }

    fn parse_array(&mut self) -> Option<JsonValue> {
        if self.depth >= Self::MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Some(JsonValue::Array(items));
        }
        loop {
            let val = self.parse_value()?;
            items.push(val);
            self.skip_ws();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                }
                b']' => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Some(JsonValue::Array(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.peek() != Some(b'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        let mut seg_start = self.pos;
        while let Some(&b) = self.bytes.get(self.pos) {
            match b {
                b'"' => {
                    out.push_str(&self.src[seg_start..self.pos]);
                    self.pos += 1;
                    return Some(out);
                }
                b'\\' => {
                    out.push_str(&self.src[seg_start..self.pos]);
                    self.pos += 1;
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // High surrogate: require matching \uXXXX low surrogate.
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return None;
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return None;
                                }
                                let cp = 0x10000
                                    + (((u32::from(code) - 0xD800) << 10)
                                        | (u32::from(low) - 0xDC00));
                                out.push(char::from_u32(cp)?);
                            } else {
                                out.push(char::from_u32(u32::from(code))?);
                            }
                        }
                        _ => return None,
                    }
                    seg_start = self.pos;
                }
                0x00..=0x1F => return None,
                _ => {
                    self.pos += 1;
                }
            }
        }
        None
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let slice = self.src.get(self.pos..self.pos + 4)?;
        if !slice.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        self.pos += 4;
        u16::from_str_radix(slice, 16).ok()
    }
}

#[cfg(test)]
static NAMES_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
thread_local! {
    static HOLDS_NAMES_TEST_LOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) struct NamesTestGuard(Option<std::sync::MutexGuard<'static, ()>>);

#[cfg(test)]
impl Drop for NamesTestGuard {
    fn drop(&mut self) {
        if self.0.is_some() {
            HOLDS_NAMES_TEST_LOCK.with(|c| c.set(false));
        }
    }
}

#[cfg(test)]
fn acquire_names_lock_if_not_held() -> NamesTestGuard {
    if HOLDS_NAMES_TEST_LOCK.with(|c| c.get()) {
        NamesTestGuard(None)
    } else {
        let g = NAMES_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        HOLDS_NAMES_TEST_LOCK.with(|c| c.set(true));
        NamesTestGuard(Some(g))
    }
}
