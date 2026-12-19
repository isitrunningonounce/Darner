//! Extracted from Menyoo DX12 v4.3.2 `src/trainer.rs` by joeplenty (MIT): the items its
//! multiplayer reaches, unchanged. See NOTICE.md and LICENSE-MIT.
#![allow(dead_code, unused_imports, unused_variables, unused_mut, clippy::all)]

//! Cleanroom hot-reloadable RVA trainer engine, `Favourites.ini` persistence,
//! and bounded Live Memory Scanner for Menyoo DX12.
//!
//! Zero game-specific RVAs or hashes are hardcoded in source: all addresses are
//! dynamically loaded (and hot-reloaded on `Ctrl+F7`) from `<menyooStuff>/rvas.json`.
//! Every guest memory access is guarded by Win32 `VirtualQuery` protection checks.
use std::path::Path;
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_IMAGE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE,
    PAGE_WRITECOPY, VirtualQuery,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use super::config::MenyooConfig;
use super::menu::SavedCoord;

/// Named vehicle entry loaded dynamically from `rvas.json` or live RAM (kept strictly outside git).
#[derive(Clone, Debug)]
pub struct CheatVehicleEntry {
    pub name: String,
    pub model_name: String,
    pub category: String,
    pub has_display_name: bool,
    pub hash64: u64,
}

/// Live weather type discovered from `g_Weather` (`CWeatherTypeFromXmlFile` array).
#[derive(Clone, Debug)]
pub struct WeatherCatalogEntry {
    pub id: i32,
    pub name: String,
    pub short_name: String,
}

/// Persistent custom vehicle preset saved to `menyooStuff/Vehicles/<name>.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedCustomVehicle {
    pub name: String,
    pub hash64: u64,
    pub model_name: String,
    pub primary_rgb: [u8; 3],
    pub secondary_rgb: [u8; 3],
    pub paint_preset_idx: u16,
    /// Full 4-slot classic paint preset IDs `[Primary, Secondary, Pearlescent, Accent]` (v3.1.3+).
    pub paint_ids: [u8; 4],
    pub mod_kit: u32,
    pub mod_items: Vec<(u32, u32)>,
    /// Bitmask of enabled toggle mods (Turbo, Nitrous, Hydraulics, Subwoofer, Xenon, etc., v3.1.3+).
    pub mod_bits_mask: u64,
    pub dirt_level: f32,
    pub invincible: bool,
    pub bulletproof_tires: bool,
    pub drift_mode: bool,
    pub power_mult: f32,
    pub plate_text: String,
    pub window_tint: u8,
    pub neon_enabled: bool,
    pub neon_rgb: [u8; 3],
    pub neon_channels: u8,
    pub extras_mask: u32,
    pub gloss: f32,
    pub livery: u8,
    pub fuel_rate: f32,
    pub driving_style: u8,
    pub grip_mult: f32,
    pub disable_clone_key: bool,
    pub disable_tracker: bool,
    /// `CVehicleModComp` active preset hash (`[mc + 0x2E4]`, e.g. multi-variant motorcycle/car presets).
    pub preset_hash: u32,
    /// `CVehicleModComp` extra trim/accent material color byte (`[mc + 0x60]`).
    pub extra_trim_byte: Option<u8>,
    /// `CVehicleModComp` base color-combo index (`[mc + 0x61]`).
    pub color_combo_idx: Option<u8>,
    /// `CVehicleModComp` extra wheel/material color byte (`[mc + 0x62]`).
    pub extra_wheel_byte: Option<u8>,
    /// `CVehicleAudioSettingsComp` engine audio name hash (e.g. 2-stroke vs 4-stroke engine audio).
    pub saved_audio_hash: u32,
    /// `v4.3.2` (`GH #51`): Explicit presence flags so actual captured Black `[0, 0, 0]` RGB is
    /// NEVER conflated with an unset/cleared placeholder sentinel!
    pub has_custom_primary_rgb: bool,
    pub has_custom_secondary_rgb: bool,
    /// `v4.3.2` (`GH #51`): `true` when `extras_mask` (`1..=13`) was captured live from the vehicle
    /// so respawn explicitly applies BOTH ON and OFF states for extras `1..=13`!
    pub extras_captured: bool,
}

/// Persistent Wardrobe outfit saved to `menyooStuff/Outfits/<name>.json`.
/// Captures base outfit handle, active MetaPed type, stacked clothing/accessory `(item_hash, var_hash)` pairs,
/// body physique parameters, granular body morphs, and optional saved ped model / hair color presets
/// with full backward compatibility for existing outfit JSONs.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedOutfit {
    pub name: String,
    pub seed: u32,
    pub outfit_handle: u32,
    pub metaped_type: u8,
    pub items: Vec<(u32, u32)>,
    pub body_fat: f32,
    pub body_muscle: f32,
    pub body_height_cm: u16,
    pub player_scale: f32,
    pub granular_morphs: Vec<(u32, f32)>,
    /// Optional 64-bit ped model hash when saved on a non-default / NPC ped (`0` = keep current ped).
    pub model_hash64: u64,
    /// Optional Wear Appearance Mode donor 64-bit model hash (`0` = not wearing donor appearance).
    pub appearance_donor_hash64: u64,
    /// Optional saved primary hair color preset hash (`0` = unchanged).
    pub hair_color_primary: u32,
    /// Optional saved secondary hair color preset hash (`0` = unchanged).
    pub hair_color_secondary: u32,
}

/// Live weapon entry discovered from `g_ItemInfoTable` / `g_WeaponInfoTable`
/// cross-checked against `CInventoryAwardDatabase` (`inv_item_db`) + `CInventoryItemCatalog` (`inv_catalog_db`).
#[derive(Clone, Debug)]
pub struct WeaponCatalogEntry {
    pub name: String,
    pub model_name: String,
    pub category: String,
    pub has_display_name: bool,
    pub hash32: u32,
    pub award_hash32: u32,
    pub ammo_hash32: u32,
    pub ammo_award_hash32: u32,
    pub ammo_types: u16,
    pub is_firearm: bool,
    pub in_inv_db: bool,
    pub free_award: bool,
    pub cat_direct_ok: bool,
    pub has_degradation: bool,
}

/// Classifies any discovered weapon cleanly into a Menyoo arsenal category using verified
/// `CWeaponInfoData` engine metadata (`Group` hash -> `CWeaponInfoFlags` bitset -> `WeaponType`)
/// with display-name fallback so zero firearms or melee weapons get misbucketed.
pub fn classify_weapon_from_engine(
    rvas: &RvaTable,
    group_hash: u32,
    wep_type: u32,
    flags: Option<&[u32; 9]>,
    name: &str,
    is_firearm: bool,
) -> &'static str {
    // 0. Sports balls, minigame throwables & novelty toys stay strictly in `"Props & Toys"` (`GH #126`).
    if crate::names::is_prop_or_toy_weapon_name(name) {
        return "Props & Toys";
    }
    // 1. Primary: verified `CWeaponInfoData::Group` JOAAT hash (`data_ptr + wep_data_group_off`).
    if group_hash != 0 {
        if (rvas.wep_group_pistol != 0 && group_hash == rvas.wep_group_pistol)
            || (rvas.wep_group_revolver != 0 && group_hash == rvas.wep_group_revolver)
            || (rvas.wep_group_stungun != 0 && group_hash == rvas.wep_group_stungun)
        {
            return "Pistols & Sidearms";
        }
        if rvas.wep_group_smg != 0 && group_hash == rvas.wep_group_smg {
            return "SMGs";
        }
        if (rvas.wep_group_rifle != 0 && group_hash == rvas.wep_group_rifle)
            || (rvas.wep_group_sniper != 0 && group_hash == rvas.wep_group_sniper)
            || (rvas.wep_group_mg != 0 && group_hash == rvas.wep_group_mg)
            || (rvas.wep_group_repeater != 0 && group_hash == rvas.wep_group_repeater)
        {
            return "Rifles & Snipers";
        }
        if rvas.wep_group_shotgun != 0 && group_hash == rvas.wep_group_shotgun {
            return "Shotguns";
        }
        if (rvas.wep_group_heavy != 0 && group_hash == rvas.wep_group_heavy)
            || (rvas.wep_group_launcher != 0 && group_hash == rvas.wep_group_launcher)
            || (rvas.wep_group_thrown != 0 && group_hash == rvas.wep_group_thrown)
            || (rvas.wep_group_bow != 0 && group_hash == rvas.wep_group_bow)
        {
            return "Heavy & Throwables";
        }
        if (rvas.wep_group_melee != 0 && group_hash == rvas.wep_group_melee)
            || (rvas.wep_group_unarmed != 0 && group_hash == rvas.wep_group_unarmed)
        {
            return "Melee";
        }
    }
    // 2. Secondary: verified 274-bit `CWeaponInfoFlags` bitset (`data_ptr + wep_data_flags_off`).
    if let Some(f) = flags {
        let bit = |n: usize| -> bool { (f[n >> 5] >> (n & 31)) & 1 != 0 };
        if bit(184) {
            return "Shotguns";
        }
        if bit(72) || bit(9) || bit(23) || bit(211) || bit(212) || bit(85) {
            return "Heavy & Throwables";
        }
        if bit(220)
            || bit(16)
            || bit(17)
            || bit(18)
            || bit(19)
            || bit(112)
            || bit(79)
            || bit(191)
        {
            return "Melee";
        }
        if bit(4) {
            // Gun: 1-handed vs 2-handed
            return if bit(10) {
                // Keep SMG name match when two-handed flag is set on compact SMGs
                let by_name = classify_weapon_category(name, true);
                if by_name == "SMGs" || by_name == "Shotguns" || by_name == "Heavy & Throwables" {
                    by_name
                } else {
                    "Rifles & Snipers"
                }
            } else {
                let by_name = classify_weapon_category(name, true);
                if by_name == "SMGs" {
                    "SMGs"
                } else {
                    "Pistols & Sidearms"
                }
            };
        }
    }
    // 3. Tertiary: `CWeaponInfoData::WeaponType` enum (`0=Unarmed, 1=Melee, 2=Shortarm, 3=Longarm, 4=Thrown`).
    match wep_type {
        0 | 1 if !is_firearm => return "Melee",
        2 if is_firearm => {
            let by_name = classify_weapon_category(name, true);
            return if by_name == "SMGs" {
                "SMGs"
            } else {
                "Pistols & Sidearms"
            };
        }
        3 if is_firearm => {
            let by_name = classify_weapon_category(name, true);
            return if matches!(by_name, "Shotguns" | "SMGs" | "Heavy & Throwables") {
                by_name
            } else {
                "Rifles & Snipers"
            };
        }
        4 => return "Heavy & Throwables",
        _ => {}
    }
    // 4. Name heuristic fallback
    classify_weapon_category(name, is_firearm)
}

/// Classifies any discovered weapon cleanly into a Menyoo arsenal category.
pub fn classify_weapon_category(name: &str, is_firearm: bool) -> &'static str {
    if crate::names::is_prop_or_toy_weapon_name(name) {
        return "Props & Toys";
    }
    let lo = name.to_ascii_lowercase();
    if !is_firearm {
        if lo.contains("grenade")
            || lo.contains("molotov")
            || lo.contains("bomb")
            || lo.contains("mine")
            || lo.contains("flare")
            || lo.contains("smoke")
            || lo.contains("gas")
            || lo.contains("c4")
            || lo.contains("brick")
            || lo.contains("bottle")
        {
            return "Heavy & Throwables";
        }
        return "Melee";
    }
    if lo.contains("shotgun") || lo.contains("sawed") || lo.contains("musket") || lo.contains("sweeper") {
        "Shotguns"
    } else if lo.contains("rpg")
        || lo.contains("launcher")
        || lo.contains("minigun")
        || lo.contains("railgun")
        || lo.contains("cannon")
        || lo.contains("homing")
        || lo.contains("flamethrower")
        || lo.contains("grenade")
        || lo.contains("firework")
    {
        "Heavy & Throwables"
    } else if lo.contains("smg")
        || lo.contains("submachine")
        || lo.contains("uzi")
        || lo.contains("micro")
        || lo.contains("mp5")
        || lo.contains("pdw")
        || lo.contains("machine pistol")
        || lo.contains("tec")
        || lo.contains("skorpion")
    {
        "SMGs"
    } else if lo.contains("rifle")
        || lo.contains("carbine")
        || lo.contains("sniper")
        || lo.contains("marksman")
        || lo.contains("ak")
        || lo.contains("m4")
        || lo.contains("m16")
        || lo.contains("bullpup")
        || lo.contains("mg")
        || lo.contains("lmg")
        || lo.contains("combat mg")
        || lo.contains("gusenberg")
        || lo.contains("ar ")
        || lo.ends_with(" ar")
    {
        "Rifles & Snipers"
    } else if lo.contains("pistol")
        || lo.contains("revolver")
        || lo.contains("deagle")
        || lo.contains("desert")
        || lo.contains("9mm")
        || lo.contains(".45")
        || lo.contains(".50")
        || lo.contains("glock")
        || lo.contains("beretta")
        || lo.contains("stun")
        || lo.contains("taser")
        || lo.contains("flare gun")
        || lo.contains("derringer")
    {
        "Pistols & Sidearms"
    } else {
        // Default remaining firearms cleanly into Rifles & Snipers so nothing is ever lost.
        "Rifles & Snipers"
    }
}

/// 48-byte `CLoadOutWeapon` descriptor passed directly to `CLoadOutWeapon::AddToTx`
/// (bypasses `CInventoryAwardDatabase` shop gating and grants weapon + max ammo into `CPedInventory`).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug, Default)]
pub struct LoadOutWeapon {
    pub vtable: u64,
    pub pad08: u64,
    pub condition: u64,
    pub pad18: u32,
    pub weapon_hash32: u32,
    pub alt_hash32: u32,
    pub ammo: u32,
    pub flags: u32,
    pub pad2c: u32,
}

/// 16-byte-aligned 4-float vector required by SSE/AVX `vmovaps` engine entrypoints.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Vec4A(pub [f32; 4]);

/// 16-byte-aligned entity script handle (`[u64; 2]`) required by `vmovdqa` task/relationship natives.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct ScriptHandle(pub [u64; 2]);

impl ScriptHandle {
    #[inline]
    pub fn is_valid(self) -> bool {
        self.0[0] != 0 || self.0[1] != 0
    }
}

/// 12-byte engine stat identifier (`(base_hash, perm_hash, prefix_hash)`) passed to `STAT_ID_*`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CStatId {
    pub base_hash: u32,
    pub perm_hash: u32,
    pub prefix_hash: u32,
}

/// 24-byte (`0x18`) SwissTable slot layout inside live `CStatMap` groups.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct CStatMapSlot {
    pub id: CStatId,
    pub _pad: u32,
    pub stat_ptr: u64,
}

const _: () = assert!(std::mem::size_of::<CStatId>() == 12);

const _: () = assert!(std::mem::size_of::<CStatMapSlot>() == 0x18);

const _: () = assert!(std::mem::align_of::<ScriptHandle>() == 16);

/// 12-byte chained hash-table node inside `g_ScriptStore` (`fwAssetStore`).
#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct ScriptStoreEntry {
    pub hash: u32,
    pub raw_slot: u32,
    pub next: i32,
}

const _: () = assert!(std::mem::size_of::<ScriptStoreEntry>() == 12);

/// 24-byte payload dispatched to `dispatch_ui_script_event` for official Pause Menu mission replay.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct UiScriptEventPayload {
    pub event_type_hash: u32,
    pub int_param: u32,
    pub hash_param: u32,
    pub pad_0c: u32,
    pub data_hash: u32,
    pub pad_14: u32,
}

const _: () = assert!(std::mem::size_of::<UiScriptEventPayload>() == 24);

/// 12-byte entrypoint descriptor inside a loaded script program's entrypoint table.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default)]
pub struct ScriptProgramEntrypoint {
    pub hash: u32,
    pub pc: u32,
    pub expected_arg_qwords: u32,
}

const _: () = assert!(std::mem::size_of::<ScriptProgramEntrypoint>() == 12);

/// 32-byte launch parameter struct passed to `start_script_by_hash`.
/// On successful launch, the engine takes ownership of `arg_buf_ptr` and zeroes it.
#[repr(C)]
#[derive(Copy, Clone, Debug)]
pub struct ScriptThreadStartParams {
    pub mode: u32,
    pub pad_04: u32,
    pub entrypoint_hash: u32,
    pub pad_0c: u32,
    pub arg_buf_ptr: *mut u8,
    pub arg_qwords: u64,
}

const _: () = assert!(std::mem::size_of::<ScriptThreadStartParams>() == 32);

/// 16-byte category hash slice passed to `metaped_remove_categories` (atomic 1-call tattoo/slot removal).
#[repr(C)]
#[derive(Copy, Clone, Debug)]
pub struct MetaPedCatSlice {
    pub ptr: *const u32,
    pub count: u32,
    pub _pad: u32,
}

const _: () = assert!(std::mem::size_of::<MetaPedCatSlice>() == 16);

/// 16-byte-aligned 64-byte `Mat34V` `[right, forward, up, sector_packed_pos]` for `CEntity::SetMatrix`.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default)]
pub struct Mat34V {
    pub right: [f32; 4],
    pub forward: [f32; 4],
    pub up: [f32; 4],
    pub pos_packed: [u32; 4],
}

/// 16-byte-aligned 64-byte inventory add-item request passed to `inv_add_item_by_hash`.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct InvAddItemRequest {
    pub raw: [u8; 0x40],
}

impl Default for InvAddItemRequest {
    fn default() -> Self {
        Self { raw: [0u8; 0x40] }
    }
}

/// 16-byte-aligned `0x90`-byte weapon-add descriptor passed to `inv_add_weapon`
/// (`CWeaponInventory::AddWeapon`), matching the title's own direct weapon grant path.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct WeaponAddDesc {
    pub raw: [u8; 0x90],
}

impl Default for WeaponAddDesc {
    fn default() -> Self {
        Self { raw: [0u8; 0x90] }
    }
}

/// 16-byte-aligned `0x110`-byte zeroed callback slot for inventory transactions.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct InvZeroCallback {
    pub raw: [u8; 0x110],
}

impl Default for InvZeroCallback {
    fn default() -> Self {
        Self { raw: [0u8; 0x110] }
    }
}

/// 16-byte-aligned `0x100`-byte `CObjectCreationParams` buffer for scrThread-free object spawning.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct ObjectCreationParams {
    pub raw: [u8; 0x100],
}

impl Default for ObjectCreationParams {
    fn default() -> Self {
        Self { raw: [0u8; 0x100] }
    }
}

/// 16-byte-aligned `0x180`-byte `CPedCreationParams` buffer for scrThread-free ped spawning.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct PedCreationParams {
    pub raw: [u8; 0x180],
}

impl Default for PedCreationParams {
    fn default() -> Self {
        Self { raw: [0u8; 0x180] }
    }
}

/// 16-byte-aligned `0x160`-byte `CExplosionArgs` layout verified for `AddExplosion`.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct ExplosionArgs {
    pub raw: [u8; 0x160],
}

impl Default for ExplosionArgs {
    fn default() -> Self {
        Self { raw: [0u8; 0x160] }
    }
}

impl ExplosionArgs {
    #[inline]
    fn put_u8(&mut self, off: usize, v: u8) {
        self.raw[off] = v;
    }
    #[inline]
    fn put_u32(&mut self, off: usize, v: u32) {
        self.raw[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    #[inline]
    fn put_i32(&mut self, off: usize, v: i32) {
        self.raw[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    #[inline]
    fn put_u64(&mut self, off: usize, v: u64) {
        self.raw[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    #[inline]
    fn put_f32(&mut self, off: usize, v: f32) {
        self.raw[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// Builds a verified 16-byte-aligned `CExplosionArgs` payload for `AddExplosion`.
/// When `base != 0` and `rvas.fn_expl_substruct_ctor != 0`, initializes the sub-struct at `+0x90`.
pub fn build_explosion_args(tag: i32, pos: [f32; 3], base: u64, rvas: &RvaTable) -> ExplosionArgs {
    let mut a = ExplosionArgs::default();
    a.put_i32(0x00, tag);
    a.put_f32(0x10, pos[0]);
    a.put_f32(0x14, pos[1]);
    a.put_f32(0x18, pos[2]);
    a.put_f32(0x1c, 0.0);
    // Damage scale & camera shake
    a.put_f32(0x3c, 1.0);
    a.put_f32(0x40, 0.75);
    a.put_f32(0x48, -1.0);
    a.put_f32(0x4c, -1.0);
    // isAudible = 1, isInvisible = 0
    a.put_u64(0x50, 0x0000_0001_0000_0000);
    // Upward normal vector at +0x60
    a.put_f32(0x60, 0.0);
    a.put_f32(0x64, 0.0);
    a.put_f32(0x68, 1.0);
    a.put_f32(0x6c, 0.0);
    a.put_u64(0x84, 0x0000_0000_FFFF_FFFF);

    if base != 0 && rvas.fn_expl_substruct_ctor != 0 {
        // SAFETY: verified 1-arg initializer for `CExplosionArgs + 0x90` on main simulation thread.
        let ctor: extern "system" fn(*mut u8) =
            unsafe { std::mem::transmute((base + rvas.fn_expl_substruct_ctor) as usize) };
        unsafe { ctor(a.raw.as_mut_ptr().add(0x90)) };
    }

    a.put_u32(0xa8, 0xFFFC_FFFF);
    a.put_u32(0xb0, 0);
    a.put_u32(0xb4, 0xFFFF_FFFF);
    a.put_u32(0xb8, 0xFFFF_FFFF);
    a.put_u32(0xbc, 0xFFFF_FFFF);
    a.put_u32(0xc0, 0xFFFF_FFFF);
    a.put_u32(0xc4, 8);
    a.put_f32(0x10c, 1.0);
    a.put_f32(0x110, 1.0);
    a.put_f32(0x114, 1.0);
    a.put_u64(0x120, 0);
    a.put_u8(0x128, 0xFF);
    a.put_u32(0x13c, 0xFFFF_FFFF);
    a
}

/// Runtime RVA table dynamically loaded from `<menyooStuff>/rvas.json`.
#[derive(Clone, Debug, Default)]
pub struct RvaTable {
    pub loaded: bool,
    pub source_label: String,
    // Global pointers / singletons (relative to `title_image_base`)
    pub local_player_ped: u64,
    pub current_vehicle: u64,
    pub cam_mat_base: u64,
    pub ped_pool: u64,
    pub vehicle_pool: u64,
    pub object_pool: u64,
    pub net_player_pool: u64,
    pub weather_struct: u64,
    pub world_gravity_scale: u64,
    pub clock_datetime: u64,
    pub clock_pause_flag: u64,
    pub clock_ms_per_minute: u64,
    pub cheat_table: u64,
    pub cheat_vehicle_handle: u64,
    pub cheat_flags_base: u64,
    pub par_player_tunables_desc: u64,
    pub par_cam_debug_director_desc: u64,
    // Dynamic ModelInfo hash table & population density globals (Schema v4)
    pub model_info_bitset: u64,
    pub model_info_array: u64,
    pub model_info_stride: u64,
    pub model_info_buckets: u64,
    pub model_info_bucket_count: u64,
    pub ped_density_mult_1: u64,
    pub ped_density_mult_2: u64,
    pub ped_density_mult_3: u64,
    pub ped_density_mult_4: u64,
    pub ped_density_mult_5: u64,
    pub ped_density_mult_6: u64,
    pub veh_density_mult_1: u64,
    pub veh_density_mult_2: u64,
    pub body_morph_table: u64,
    pub body_morph_count: u64,
    pub body_morph_axis_ids: u64,
    pub expr_slot_idx_global: u64,
    // Schema v5 globals: Waypoint, GPS, Item/Weapon catalogs
    pub waypoint_active: u64,
    pub waypoint_pos: u64,
    pub gps_waypoint_active: u64,
    pub gps_waypoint_pos: u64,
    pub item_info_table: u64,
    pub weapon_info_table: u64,
    pub item_info_base: u64,
    pub inv_item_db: u64,
    pub inv_catalog_db: u64,
    pub inv_catalog_price_db: u64,
    pub loadout_table_ptr: u64,
    pub loadout_table_count: u64,
    pub inv_add_item_req_vtable: u64,
    pub add_item_reason: u32,
    pub give_loadout_reason: u32,
    pub weapon_add_reason: u32,
    pub default_slot_hash: u32,
    pub weapon_category_hash: u32,
    pub weapon_category_hash2: u32,
    pub currency_cash_hash: u32,
    pub cash_wallet_slot: u32,
    pub cash_bank_slot: u32,
    pub cash_pocket_slot: u32,
    pub inv_system_mgr: u64,
    pub remove_weapon_reason: u32,
    pub wep_degradation_comp_hash: u32,
    pub wep_flashlight_comp_hash: u32,
    pub wep_comp_pool: u64,
    pub wep_deg_vtable: u64,
    // Schema v9 relationship group hashes (loaded from rvas.json)
    pub rel_group_player: u32,
    pub rel_group_companion: u32,
    pub rel_group_hates_player: u32,
    pub rel_group_cop: u32,
    // Schema v11 globals (6-star wanted uncap + live camera vertical FOV & FX/weather readbacks)
    pub max_wanted_level: u64,
    pub cam_fov_deg: u64,
    pub cam_director_ptr: u64,
    pub cam_manager_ptr: u64,
    pub cam_render_frames: u64,
    pub weather_intensity_global: u64,
    pub wind_scale_global: u64,
    pub thermal_fx_flag: u64,
    pub nightvision_fx_flag: u64,
    // Schema v12 globals (Physical 3D weapon component info table + MetaPed outfit store)
    pub weapon_comp_info_table: u64,
    pub meta_ped_outfit_store: u64,
    // Struct field offsets (`Mat34V`: +0x40 right, +0x50 forward, +0x60 up, +0x70 32m sector XYZ)
    pub entity_draw_handler: u64,
    pub entity_type: u64,
    pub entity_ph_inst: u64,
    pub ped_right_vec: u64,
    pub ped_forward_vec: u64,
    pub ped_up_vec: u64,
    pub ped_pos_packed: u64,
    pub ped_entity_id: u64,
    pub entity_flags: u64,
    pub pool_storage: u64,
    pub pool_elem_size: u64,
    pub pool_max_count: u64,
    pub pool_active_count: u64,
    pub pool_flags: u64,
    pub clock_hour: u64,
    pub clock_minute: u64,
    pub clock_second: u64,
    pub weather_prev_type: u64,
    pub weather_next_type: u64,
    pub weather_interp: u64,
    pub weather_force_lock: u64,
    pub weather_cycle_idx: u64,
    pub weather_types_ptr_off: u64,
    pub wanted_level_off: u64,
    pub wanted_recog_level_off: u64,
    pub wanted_recognized_flag_off: u64,
    pub wanted_witness_count_off: u64,
    pub wanted_incident_recog_off: u64,
    pub veh_shader_rgb: u64,
    pub veh_shader_rgb2: u64,
    pub veh_shader_neon_rgb: u64,
    pub veh_mod_comp_off: u64,
    pub player_info_flags: u64,
    pub player_info_reset_flags: u64,
    pub model_info_type_byte: u64,
    pub model_info_veh_type: u64,
    // Schema v5 struct offsets
    pub ped_config_flags_base: u64,
    pub ped_config_flags_override: u64,
    pub ped_damage_mult_off: u64,
    pub ped_veh_damage_mult_off: u64,
    pub wep_mgr_active_slot: u64,
    pub wep_mgr_array: u64,
    pub wep_mgr_count: u64,
    pub wep_clip_ammo: u64,
    pub wep_max_clip: u64,
    pub wep_inf_ammo_byte: u64,
    pub item_info_hash: u64,
    pub item_info_wep_ptr: u64,
    // Self-validating 5-byte `CALL rel32` main-thread tick, camera-FOV & skinning-matrix hook RVAs
    pub main_tick_callsite: u64,
    pub main_tick_orig_target: u64,
    pub cam_update_callsite: u64,
    pub cam_update_orig_target: u64,
    pub skin_mtx_callsite: u64,
    pub skin_mtx_orig_target: u64,
    pub skin_mtx_lod_callsite_1: u64,
    pub skin_mtx_lod_callsite_2: u64,
    pub skin_mtx_lod_orig_target: u64,
    pub skin_mtx_mp_callsite_1: u64,
    pub skin_mtx_mp_callsite_2: u64,
    pub skin_mtx_mp_callsite_3: u64,
    pub skin_mtx_mp_callsite_4: u64,
    pub skin_mtx_mp_callsite_5: u64,
    pub skin_mtx_mp_orig_target: u64,
    pub skin_mtx_ped_callsite: u64,
    pub skin_mtx_ped_orig_target: u64,
    // Function RVAs executed safely on the main simulation thread
    pub fn_get_model_id_from_hash64: u64,
    pub fn_spawn_cheat_vehicle: u64,
    pub fn_replenish_and_repair: u64,
    pub fn_ped_replenish_silent: u64,
    pub fn_ped_replenish_armor: u64,
    pub fn_vehicle_repair_silent: u64,
    pub fn_set_entity_damage_proof: u64,
    pub fn_get_damage_proof_comp: u64,
    pub fn_get_or_create_damage_proof_comp: u64,
    pub fn_set_damage_proof_comp_flag: u64,
    pub fn_get_player_info: u64,
    pub fn_phys_freeze: u64,
    pub fn_phys_unfreeze: u64,
    pub fn_update_entity_world: u64,
    pub fn_get_phys_sync_comp: u64,
    pub fn_commit_phys_sync: u64,
    pub fn_ped_teleport: u64,
    pub fn_set_entity_velocity: u64,
    pub fn_get_ped_ragdoll_comp: u64,
    pub fn_get_veh_shader_effect: u64,
    pub fn_get_wanted_comp_ex: u64,
    pub fn_wanted_clear_recognition: u64,
    pub fn_get_active_wanted_incident: u64,
    pub fn_get_ped_net_player: u64,
    pub fn_get_entity_from_handle: u64,
    pub fn_commit_veh_color: u64,
    pub fn_cheat_wanted_up: u64,
    pub fn_cheat_wanted_down: u64,
    pub fn_cheat_cycle_weather: u64,
    pub fn_force_weather: u64,
    pub fn_cycle_weather: u64,
    pub fn_set_wanted_level: u64,
    pub fn_clock_set_time: u64,
    pub fn_clock_set_ms_per_minute: u64,
    pub fn_show_cheat_feed: u64,
    pub fn_par_register_structure: u64,
    // Schema v5 functions
    pub fn_set_entity_alpha: u64,
    pub fn_reset_entity_alpha: u64,
    pub fn_get_ped_config_flags_comp: u64,
    pub fn_get_ped_damage_comp: u64,
    pub fn_get_net_player: u64,
    pub fn_set_police_ignore_player: u64,
    pub fn_set_everyone_ignore_player: u64,
    pub fn_set_everyone_ignore_ped: u64,
    pub fn_set_everyone_ignore_wanted: u64,
    pub fn_set_police_ignore_ped: u64,
    pub fn_set_police_ignore_wanted: u64,
    pub fn_create_object: u64,
    pub fn_create_object_no_offset: u64,
    pub fn_object_params_init: u64,
    pub fn_create_object_direct: u64,
    pub fn_get_object_from_handle: u64,
    pub fn_destroy_entity: u64,
    pub fn_request_model_by_id: u64,
    pub fn_has_model_loaded: u64,
    pub fn_release_model_request: u64,
    pub fn_add_explosion: u64,
    pub fn_expl_substruct_ctor: u64,
    pub fn_get_item_info: u64,
    pub fn_get_weapon_info: u64,
    pub fn_get_ped_inventory: u64,
    pub fn_get_ped_inv_alt: u64,
    pub fn_get_ped_ammo_comp: u64,
    pub fn_get_ped_weapon_mgr: u64,
    pub fn_get_current_weapon: u64,
    pub fn_resolve_wep_from_slot: u64,
    pub fn_resolve_slot_weapon_obj: u64,
    pub fn_get_weapon_ammo_info: u64,
    pub fn_get_weapon_obj_comp: u64,
    pub fn_get_ped_held_weapon_obj: u64,
    pub fn_give_weapon_to_ped: u64,
    pub fn_give_weapon_inner: u64,
    pub fn_inv_create_batch_tx: u64,
    pub fn_loadout_weapon_add_to_tx: u64,
    pub fn_inv_submit_batch_tx: u64,
    pub fn_inv_add_weapon: u64,
    pub fn_inv_add_weapon_ammo: u64,
    pub fn_inv_add_item_direct_slot: u64,
    pub fn_get_text_by_hash: u64,
    pub fn_inv_add_item_by_hash: u64,
    pub fn_inv_add_item_direct: u64,
    pub fn_has_ped_got_weapon: u64,
    pub fn_equip_ped_weapon: u64,
    pub fn_set_weapon_infinite_ammo: u64,
    pub fn_set_ped_inf_ammo: u64,
    pub fn_set_ped_inf_clip: u64,
    pub fn_set_ammo_in_clip: u64,
    pub fn_refill_weapon_clip: u64,
    // Schema v6 functions (World Gravity, Weapons Remove, Direct Seat Warp, Doors, Dirt, Mods, Engine, Ped Spawner)
    pub fn_set_world_gravity: u64,
    pub fn_remove_all_ped_weapons: u64,
    pub fn_inv_remove_category: u64,
    pub fn_get_ped_seat_warp_comp: u64,
    pub fn_warp_ped_into_vehicle: u64,
    pub fn_veh_door_open: u64,
    pub fn_veh_door_shut: u64,
    pub fn_veh_door_break: u64,
    pub fn_get_veh_dirt_comp: u64,
    pub fn_set_veh_dirt_level: u64,
    pub fn_get_veh_variation_comp: u64,
    pub fn_veh_set_mod_kit: u64,
    pub fn_veh_apply_variation: u64,
    pub fn_veh_set_neon_flags: u64,
    pub fn_get_veh_engine_comp: u64,
    pub fn_set_veh_engine_flag: u64,
    pub fn_inv_get_currency_balance: u64,
    pub fn_get_weapon_component: u64,
    pub fn_set_weapon_comp_flag: u64,
    pub fn_wep_get_owner_ped: u64,
    pub fn_get_ped_variation_comp: u64,
    pub fn_ped_params_ctor: u64,
    pub fn_create_ped_direct: u64,
    pub fn_set_ped_random_variation: u64,
    pub fn_add_ped_to_world: u64,
    // Schema v8 functions (GTA Survival Cores/Stamina/Special/Clean/Bounty, Vehicle Fuel/Lights/Siren/Mods, Weapon Clean/Strip/AmmoType)
    pub fn_get_ped_metabolism_comp: u64,
    pub fn_get_ped_stamina_comp: u64,
    pub fn_ped_replenish_stamina: u64,
    /// Schema v60: `CPedStaminaComp` stamina delta setter (`fn(comp, amount: f32, flags)`).
    /// Used only for the active-only Infinite Stamina depletion guard; 0 = unavailable.
    pub fn_ped_stamina_set: u64,
    pub fn_get_ped_cores_comp: u64,
    pub fn_replenish_core_full: u64,
    pub fn_ped_replenish_special_cores: u64,
    pub fn_get_ped_special_comp: u64,
    pub fn_ped_refill_special_bar: u64,
    pub fn_ped_clean_damage: u64,
    pub fn_clear_bounty_global: u64,
    pub fn_get_veh_fuel_comp: u64,
    pub fn_veh_refill_fuel_tank: u64,
    pub fn_veh_set_all_fuel_tanks: u64,
    pub fn_veh_set_lights_ex: u64,
    pub fn_veh_set_siren: u64,
    pub fn_veh_set_light_mult: u64,
    pub fn_veh_clear_override_max_speed: u64,
    pub fn_veh_light_build: u64,
    pub fn_veh_set_light_mode: u64,
    pub fn_get_veh_extra_comp: u64,
    pub fn_inv_remove_weapon_item: u64,
    pub fn_inv_remove_item_by_guid: u64,
    pub fn_set_weapon_ammo_type_idx: u64,
    // Schema v9 functions (Ped Combat/Follow/Guard/HandsUp AI Tasks, Relationship & Group, Vehicle Wheel/Tire/Drift/Grip)
    pub fn_get_script_handle_for_entity: u64,
    pub fn_get_ped_task_comp: u64,
    pub fn_clear_ped_tasks: u64,
    pub fn_task_combat_ped: u64,
    pub fn_task_follow_to_offset: u64,
    pub fn_task_hands_up: u64,
    pub fn_task_guard_pos: u64,
    pub fn_set_ped_rel_group_hash: u64,
    pub fn_set_ped_rel_group_default: u64,
    pub fn_add_ped_to_player_group: u64,
    pub fn_get_veh_wheel_comp: u64,
    pub fn_veh_set_tyres_can_burst: u64,
    pub fn_veh_set_reduce_grip: u64,
    pub fn_veh_set_grip_mult: u64,
    // Schema v10 functions (Auto-Pilot Driving, Vehicle Chase, World Scenarios, Deep Customs Gloss/Livery/Mods/FuelRate)
    pub fn_task_vehicle_chase: u64,
    pub fn_task_vehicle_drive_wander: u64,
    pub fn_task_vehicle_drive_to_coord: u64,
    pub fn_task_use_nearest_scenario_to_pos: u64,
    pub fn_veh_set_shader_wetness: u64,
    pub fn_veh_set_livery_byte: u64,
    pub fn_veh_get_livery_byte: u64,
    pub fn_veh_set_toggle_mod_bit: u64,
    pub fn_veh_set_fuel_rate: u64,
    // Schema v11 functions (Per-channel Neon, Native Primary RGB, Clear Mod/Extra Bits, Vehicle Gravity Float,
    // Engine/Lock/Door/Tint/Smoke, 3-Channel Weapon Wear + Lock, Native Weather Intensity & FX)
    pub fn_veh_set_neon_channels: u64,
    pub fn_veh_set_primary_rgb_native: u64,
    pub fn_veh_clear_toggle_mod_bit: u64,
    pub fn_veh_clear_extra_bit2: u64,
    pub fn_veh_set_mod_kit_handle: u64,
    pub fn_veh_set_gravity_enabled: u64,
    pub fn_veh_set_gravity_float: u64,
    pub fn_veh_set_engine_flag_handle: u64,
    pub fn_veh_set_engine_bit_224: u64,
    pub fn_veh_set_engine_bit_228: u64,
    pub fn_veh_set_engine_bit_220: u64,
    pub fn_veh_set_lock_flag: u64,
    pub fn_veh_lock_comp: u64,
    pub fn_veh_set_door_control: u64,
    pub fn_veh_set_shader_tint_param: u64,
    pub fn_veh_set_smoke_floats: u64,
    pub fn_wep_set_soot: u64,
    pub fn_wep_set_dirt: u64,
    pub fn_wep_set_rust: u64,
    pub fn_wep_set_never_degrade_native: u64,
    pub fn_weather_set_intensity: u64,
    pub fn_weather_set_override_u32: u64,
    pub fn_world_set_wind_or_scale: u64,
    pub fn_gfx_set_nightvision_fx: u64,
    pub fn_gfx_set_thermal_fx: u64,
    // Schema v12 functions (Live Waypoint Set/Clear, Physical 3D Weapon Attach/Detach,
    // Real MetaPed Outfits & Variation Commit, Vehicle Audio Radio Mute)
    pub fn_set_new_waypoint: u64,
    pub fn_set_waypoint_off: u64,
    pub fn_wep_get_attach_comp: u64,
    pub fn_wep_comp_list_add: u64,
    pub fn_wep_comp_list_remove: u64,
    pub fn_wep_comp_apply: u64,
    pub fn_get_ped_metaped_comp: u64,
    pub fn_lookup_metaped_outfit: u64,
    pub fn_pick_random_metaped_outfit: u64,
    pub fn_stream_and_apply_metaped_outfit: u64,
    pub fn_apply_metaped_outfit_direct: u64,
    pub fn_veh_get_audio_comp: u64,
    pub fn_veh_get_audio_comp_alt: u64,
    pub fn_veh_set_audio_flag_669: u64,
    pub fn_veh_set_audio_mode_630: u64,
    pub fn_veh_set_audio_flags_118: u64,
    // Schema v13 functions (Player Skin/Model Changer, Live LOD Scale, Body Fat/Muscle Morphs)
    pub fn_change_player_ped: u64,
    pub fn_ped_set_mission_owner: u64,
    pub fn_ped_refresh_post_swap: u64,
    pub fn_post_swap_flag: u64,
    pub fn_get_post_swap_mgr: u64,
    pub fn_post_swap_mgr_commit: u64,
    pub fn_override_lodscale_this_frame: u64,
    pub fn_set_ped_metaped_expr: u64,
    pub fn_apply_ped_metaped_exprs: u64,
    pub fn_ped_set_scale_metab: u64,
    pub fn_get_ped_expr_slot: u64,
    pub fn_get_ped_anim_owner: u64,
    pub fn_skel_bone_id_to_idx: u64,
    pub fn_get_world_height_at_xy: u64,
    // Schema v14 globals & functions (Pause Map Pins, Blip Pool, Dynamic MetaPed Strip,
    // Native Stances/NM Ragdoll/Restrain, Post-Swap Interaction Restore)
    pub waypoint_pin_active: u64,
    pub waypoint_pin_pos: u64,
    pub waypoint_blip_ptr: u64,
    pub gps_route_slot0: u64,
    pub gps_route_slot1: u64,
    pub blip_pool: u64,
    pub player_interaction_mgr: u64,
    pub nm_relax_task_hash: u32,
    pub strip_base_outfit_hash: u32,
    pub strip_underwear_outfit_hash: u32,
    pub default_outfit_hash: u32,
    pub hands_up_clip_dict_hash: u32,
    pub fn_get_ped_metaped_data: u64,
    pub fn_is_base_body_cat: u64,
    pub fn_metaped_remove_categories: u64,
    pub fn_set_ped_stance: u64,
    pub fn_give_ped_nm_message: u64,
    pub fn_set_ped_can_ragdoll: u64,
    pub fn_set_enable_handcuffs: u64,
    pub fn_set_enable_bound_ankles: u64,
    pub fn_task_duck: u64,
    pub fn_task_cower: u64,
    pub fn_get_protag_mgr: u64,
    pub fn_activate_protag_interactions: u64,
    pub fn_refresh_protag_interactions: u64,
    pub fn_set_ped_into_vehicle_direct: u64,
    pub fn_ped_detach_from_vehicle: u64,
    pub fn_get_veh_seat_mgr: u64,
    pub fn_request_clip_dict_by_hash: u64,
    pub fn_is_clip_dict_loaded: u64,
    pub fn_release_clip_dict_by_hash: u64,
    // Schema v15 (Wave 2: Water/Sea Level, Gravity Gun & Car Launch, Zombie Apocalypse)
    pub water_manager: u64,
    pub water_height_offset: u64,
    pub rel_group_zombie: u32,
    pub zombie_ped_hash_1: u64,
    pub zombie_ped_hash_2: u64,
    pub zombie_ped_hash_3: u64,
    pub fn_set_water_sea_state: u64,
    pub fn_set_water_height_offset: u64,
    pub fn_is_player_free_aiming: u64,
    pub fn_get_entity_player_is_free_aiming_at: u64,
    pub fn_get_player_target_entity: u64,
    pub fn_get_player_comp: u64,
    pub fn_get_ped_weapons: u64,
    pub fn_activate_physics: u64,
    pub fn_set_ped_combat_attributes: u64,
    pub fn_set_ped_combat_movement: u64,
    pub fn_apply_ped_damage_pack: u64,
    pub fn_vfx_ped_lookup_1: u64,
    pub fn_vfx_ped_lookup_2: u64,
    pub fn_vfx_ped_damage_events: u64,
    pub fn_set_ped_ai_flee_flags: u64,
    // Schema v16 (Wave 3: Play As Animals, Permanent Skin Override, Cross-Ped Wardrobe Parts, Animation Player)
    pub protag_model_hash_0: u64,
    pub protag_model_hash_1: u64,
    pub metaped_default_var_hash: u32,
    pub hands_up_anim_dict_male: u32,
    pub hands_up_anim_dict_female: u32,
    pub hands_up_anim_clip: u32,
    pub fn_get_player_swap_mgr: u64,
    pub fn_change_player_ped_mgr: u64,
    pub fn_ped_factory_create_ped: u64,
    pub fn_get_model_info_by_id: u64,
    pub fn_is_model_loaded_by_id: u64,
    pub fn_get_metaped_type: u64,
    pub fn_check_ped_has_metaped: u64,
    pub fn_metaped_lookup_item: u64,
    pub fn_metaped_validate_item_var: u64,
    pub fn_build_metaped_item_handle_12b: u64,
    pub fn_metaped_set_handle_lod_mask: u64,
    pub fn_request_metaped_handle_stream: u64,
    pub fn_is_metaped_handle_loaded: u64,
    pub fn_apply_metaped_item_direct: u64,
    pub fn_remove_shop_item_by_cat: u64,
    pub fn_task_play_anim: u64,
    pub fn_clear_ped_secondary_task: u64,
    pub fn_clear_ped_tasks_immediately: u64,
    pub fn_clear_ped_tasks_both: u64,
    pub fn_replenish_ped_health: u64,
    pub fn_wake_physics: u64,
    // Schema v17 (Wave 4: Live Engine Stats / Body & Nutrition / Profiles / Vehicle Tuning IDs / NPC Weapons)
    pub g_stats_interface: u64,
    pub stat_write_guard_flag: u64,
    pub veh_class_byte: u64,
    pub fn_stat_id_is_valid: u64,
    pub fn_stat_id_is_set: u64,
    pub fn_stat_id_get_int: u64,
    pub fn_stat_id_get_float: u64,
    pub fn_stat_id_get_bool: u64,
    pub fn_stat_id_get_u64: u64,
    pub fn_stat_id_set_int: u64,
    pub fn_stat_id_set_float: u64,
    pub fn_stat_id_set_bool: u64,
    pub fn_stat_id_inc_int: u64,
    pub fn_stat_id_inc_float: u64,
    pub fn_stat_id_set_u32_ext: u64,
    pub fn_stat_map_lookup: u64,
    pub fn_set_ped_height_cm: u64,
    pub fn_set_ped_height_ft_in: u64,
    pub fn_ped_set_metab_3a4: u64,
    pub fn_ped_get_metab_3a4: u64,
    pub fn_ped_reset_metab_374: u64,
    pub fn_get_ped_attribute_comp: u64,
    pub fn_get_veh_variation_comp_fast: u64,
    pub fn_veh_apply_variation_handle: u64,
    pub fn_veh_set_extra_bit1: u64,
    pub fn_is_ped_dead: u64,
    // MetaVehicle real body paint shop pipeline (Schema v17)
    pub g_veh_shop_item_store: u64,
    pub veh_paint_cat_primary: u32,
    pub veh_paint_cat_secondary: u32,
    pub veh_paint_cat_tertiary: u32,
    pub veh_paint_cat_trim: u32,
    pub fn_veh_add_mod_item_native: u64,
    pub fn_veh_remove_mod_item_native: u64,
    pub fn_veh_get_paint_item_rgb_native: u64,
    pub fn_veh_get_items_for_category: u64,
    pub fn_veh_get_available_categories: u64,
    pub fn_game_heap_free: u64,
    pub fn_veh_set_color_combo: u64,
    pub fn_veh_get_color_combo_count: u64,
    // Schema v18 (Wave 5: Async Mission Launcher & RAM-Safe Chaos Randomizer)
    pub g_script_store: u64,
    pub g_script_store_mod_id: u64,
    pub g_script_store_gen: u64,
    pub g_script_store_slots: u64,
    pub g_script_store_slot_stride: u64,
    pub g_script_store_alloc_bitset: u64,
    pub g_script_store_entries: u64,
    pub g_script_store_entry_count: u64,
    pub g_script_store_buckets: u64,
    pub g_script_store_bucket_count: u64,
    pub g_scr_threads: u64,
    pub g_mission_mgr: u64,
    pub g_ui_script_event_mgr: u64,
    pub ui_event_channel_progress: u32,
    pub ui_event_type_item_select: u32,
    pub script_hash_main: u32,
    pub veh_model_info_flags0: u64,
    pub veh_model_info_flags3: u64,
    pub veh_model_info_flags4: u64,
    pub veh_siren_flags: u64,
    pub scr_thread_program_ptr: u64,
    pub scr_thread_script_hash: u64,
    pub scr_thread_state: u64,
    pub scr_thread_id: u64,
    pub scr_prog_ep_count: u64,
    pub scr_prog_ep_array: u64,
    pub fn_str_request_set: u64,
    pub fn_str_request_release: u64,
    pub fn_stream_has_object_loaded: u64,
    pub fn_start_script_by_hash: u64,
    pub fn_game_heap_alloc_16: u64,
    pub fn_scr_gc_register_buf: u64,
    pub fn_scr_gc_unregister_buf: u64,
    pub fn_scr_gc_scope_enter: u64,
    pub fn_scr_gc_scope_exit: u64,
    pub fn_release_script_by_hash: u64,
    pub fn_terminate_script_thread: u64,
    pub fn_get_active_mission_hash: u64,
    pub fn_dispatch_ui_script_event: u64,
    // Reconciled auxiliary schema fields (counted in `populated_count`)
    pub weather_cycle_len: u64,
    pub weather_cycle_table: u64,
    pub fn_clock_add_time: u64,
    pub fn_clock_advance_to: u64,
    pub fn_get_wanted_component: u64,
    pub fn_par_build_structure: u64,
    pub fn_ui_game_feed_post: u64,
    // Schema v19 (Wave 6: Clone Key / Immobilizer Bypass, Granular Body Morphs, Tattoos, Pause-Menu Mission Controls, Exact RelTempMgr)
    pub g_disable_veh_keyless: u64,
    pub g_rel_temp_mgr: u64,
    pub metaped_expr_ns_prefix: u32,
    pub ui_event_channel_pause: u32,
    pub ui_event_item_selected: u32,
    pub ui_event_skip_stage: u32,
    pub ui_event_restart_stage: u32,
    pub ui_event_restart_mission: u32,
    pub ui_event_quit_mission: u32,
    pub rel_temp_char_key_p0: u32,
    pub rel_temp_char_key_p1: u32,
    pub rel_thresh_t1: u32,
    pub rel_thresh_t2: u32,
    pub rel_thresh_t3: u32,
    pub veh_ign_flags_off: u64,
    pub veh_ign_cb_a_off: u64,
    pub veh_ign_cb_b_off: u64,
    pub veh_ign_cb_fn_off: u64,
    pub veh_seat_mgr_lock_off: u64,
    pub veh_door_lock_flags_off: u64,
    pub ped_cap_flags_off: u64,
    pub rel_score_off: u64,
    pub rel_max_cap_off: u64,
    pub rel_min_floor_off: u64,
    pub rel_frosty_off: u64,
    pub rel_frozen_off: u64,
    pub rel_tier_off: u64,
    pub temp_entry_char_key_off: u64,
    pub temp_entry_score_off: u64,
    pub temp_entry_lock_off: u64,
    pub fn_set_disable_veh_keyless_global: u64,
    pub fn_get_veh_door_lock_comp: u64,
    pub fn_get_ped_cap_comp: u64,
    pub fn_set_relationship_score: u64,
    pub fn_set_relationship_tier: u64,
    pub fn_set_relationship_frosty: u64,
    pub fn_set_relationship_frozen: u64,
    pub fn_get_relationship_tier: u64,
    pub fn_get_relationship_score: u64,
    pub fn_set_relationship_max_cap: u64,
    pub fn_set_relationship_min_floor: u64,
    pub fn_get_rel_threshold: u64,
    pub fn_get_local_temp_entry: u64,
    pub fn_find_temp_entry_by_key: u64,
    pub fn_set_temperament_score: u64,
    pub fn_set_temperament_lock: u64,
    pub fn_get_temperament_score: u64,
    pub fn_get_temperament_tier: u64,
    pub fn_get_temperament_lock: u64,
    pub fn_get_temp_tier_from_score: u64,
    pub fn_temp_tier_to_hud: u64,
    // Schema v20 (Wave 8: Vehicle Tracker Removal, Live 3D Ghost Vehicle Preview)
    pub veh_tracker_cat_hash: u32,
    pub veh_tracker_flags_off: u64,
    pub veh_tracker_timer_off: u64,
    pub fn_get_veh_mod_by_cat: u64,
    pub fn_get_veh_tracker_comp: u64,
    pub fn_set_entity_collision: u64,
    // Schema v21 (Wave 9 Phase 2: TimeScale MaxMode, LSC Wash/Lights, WorldProbe Raycast,
    // Script Fire/Explosion, Weapon Rapid-Fire Offsets, MetaPed Variations/HairColor, Entity Attach)
    pub time_scale_max_mode: u64,
    pub fw_timer_time_scale: u64,
    pub metaped_cat_haircolor: u32,
    pub wep_item_info_off: u64,
    pub wep_holder_info_off: u64,
    pub wep_info_tbs_min_off: u64,
    pub wep_info_tbs_max_off: u64,
    pub wep_info_tbs_cache_off: u64,
    pub wep_info_spinup_off: u64,
    pub mp_item_parent_hash_off: u64,
    pub mp_item_var_count_off: u64,
    pub mp_item_var_ptr_off: u64,
    pub mp_item_var_stride: u64,
    pub fn_veh_wash_native: u64,
    pub fn_veh_set_headlights_native: u64,
    pub fn_veh_set_highbeams_native: u64,
    pub fn_add_explosion_native: u64,
    pub fn_start_script_fire_handle: u64,
    pub fn_start_script_fire_timed: u64,
    pub fn_stop_entity_fire: u64,
    pub fn_is_entity_on_fire: u64,
    pub fn_start_entity_fire: u64,
    pub fn_stop_entity_fire_handle: u64,
    pub fn_get_veh_light_list: u64,
    pub fn_veh_light_is_working: u64,
    pub fn_worldprobe_raycast_sync: u64,
    pub fn_wep_refill_instant_native: u64,
    pub fn_metaped_lookup_variation: u64,
    pub fn_attach_entity_to_entity: u64,
    pub fn_attach_to_physical_direct: u64,
    pub fn_detach_entity: u64,
    // Schema v22 (Wave 10D: TRUE Rainbomizer ambient-only callsite hooks & params offsets)
    pub rainbo_veh_callsite_1: u64,
    pub rainbo_veh_callsite_2: u64,
    pub rainbo_veh_callsite_3: u64,
    pub rainbo_veh_callsite_4: u64,
    pub rainbo_veh_orig_target: u64,
    pub rainbo_ped_street_callsite: u64,
    pub rainbo_ped_driver_callsite: u64,
    pub rainbo_ped_pass_callsite: u64,
    pub rainbo_ped_scen_callsite: u64,
    pub rainbo_ped_orig_target: u64,
    pub veh_create_model_id_off: u64,
    pub veh_create_pop_type_off: u64,
    pub veh_create_reason_off: u64,
    pub ped_create_model_id_off: u64,
    // Schema v23 (Wave 10 Community: Waypoint/Pin, UIApps Mission Launcher, Melee/Voice, Gym 1-5, Bags, FOW, ClipSets, HD Outfit LOD)
    pub map_target_mode: u64,
    pub map_target_pos: u64,
    pub map_focus_pos: u64,
    pub map_focus_priority: u64,
    pub gps_route_slots_base: u64,
    pub primary_map_blip_ptr: u64,
    pub stat_prefix_protag_a: u32,
    pub stat_prefix_protag_b: u32,
    pub stat_prefix_sp_global: u32,
    pub stat_base_current_level: u32,
    pub stat_base_level_ups: u32,
    pub stat_base_level_downs: u32,
    pub stat_base_attr_points: u32,
    pub stat_base_attr_rank: u32,
    pub stat_perm_muscle: u32,
    pub stat_perm_body_weight: u32,
    pub stat_perm_cardio: u32,
    pub stat_perm_focus: u32,
    pub stat_perm_health_max: u32,
    pub stat_perm_stamina_max: u32,
    pub stat_perm_focus_max: u32,
    pub stat_perm_special_max: u32,
    pub inv_slot_duffel_bag: u32,
    pub inv_slot_none_sentinel: u32,
    pub inv_tag_duffel_bag: u32,
    pub metaped_cat_duffel_bag: u32,
    pub item_hash_backpack: u32,
    pub item_hash_duffel_bag: u32,
    pub item_hash_stash_bag: u32,
    pub item_hash_explosives_bag: u32,
    pub item_hash_tote_bag: u32,
    pub item_hash_briefcase: u32,
    pub item_hash_cooler: u32,
    pub item_hash_crate: u32,
    pub item_hash_wallet: u32,
    pub fow_map_primary: u32,
    pub clipset_protag_a_move: u32,
    pub clipset_protag_b_move: u32,
    pub clipset_npc_male_move: u32,
    pub clipset_npc_female_move: u32,
    pub brawling_style_protag_a: u32,
    pub brawling_style_protag_b: u32,
    pub brawling_style_ai: u32,
    pub weapon_unarmed_human: u32,
    pub metaped_var_blacklist: u32,
    pub speech_params_force: u32,
    pub speech_params_standard: u32,
    pub speech_hash_greet: u32,
    pub speech_hash_greet_friendly: u32,
    pub speech_hash_taunt: u32,
    pub speech_hash_curse: u32,
    pub speech_hash_cheer: u32,
    pub speech_hash_thanks: u32,
    pub speech_hash_shocked: u32,
    pub speech_hash_insult: u32,
    pub speech_hash_bye: u32,
    pub speech_hash_animal: u32,
    pub animal_speech_comp_hash: u32,
    pub animal_vocal_bark: u32,
    pub animal_vocal_growl: u32,
    pub animal_vocal_roar: u32,
    pub animal_vocal_hiss: u32,
    pub animal_vocal_attack: u32,
    pub animal_vocal_call: u32,
    pub animal_vocal_warning: u32,
    pub animal_vocal_squawk: u32,
    pub animal_vocal_purr: u32,
    pub animal_vocal_scream: u32,
    pub animal_vocal_snort: u32,
    pub animal_vocal_idle: u32,
    pub animal_vocal_pain: u32,
    pub fn_get_blip_coords: u64,
    pub fn_does_blip_exist: u64,
    pub fn_get_primary_blip_handle: u64,
    pub fn_get_blip_from_entity: u64,
    pub fn_get_uiapp_mgr: u64,
    pub fn_is_uiapp_running_by_hash: u64,
    pub fn_is_uiapp_active_core: u64,
    pub fn_close_uiapp_by_hash: u64,
    pub fn_close_uiapp_direct: u64,
    pub fn_launch_uiapp_with_entry: u64,
    pub fn_launch_uiapp_direct: u64,
    pub fn_mission_mgr_clear: u64,
    pub fn_get_ped_default_unarmed_weapon: u64,
    pub fn_set_ped_brawling_style: u64,
    pub fn_get_ped_effective_voice_hash: u64,
    pub fn_audio_refresh_ped_voice: u64,
    pub fn_audio_refresh_ped_voice_ctx: u64,
    pub fn_get_ped_speech_comp_slot0f: u64,
    pub fn_audio_set_speech_voice_hash: u64,
    pub fn_audio_voice_is_valid: u64,
    pub fn_audio_get_voice_holder_group: u64,
    pub fn_audio_get_protag_voice_by_slot: u64,
    pub fn_get_ped_audio_entity: u64,
    pub fn_get_ped_speech_audio_entity: u64,
    pub fn_audio_play_pain: u64,
    pub fn_audio_play_ped_speech_hash: u64,
    pub fn_audio_stop_ped_speech_hash: u64,
    pub fn_audio_play_pain_id: u64,
    pub fn_audio_is_ambient_speech_playing: u64,
    pub fn_audio_set_ped_flag: u64,
    pub fn_audio_set_ambient_voice_hash: u64,
    pub fn_audio_set_mood_or_animal_hash: u64,
    pub fn_audio_play_sound_hash_on_ped: u64,
    pub fn_audio_play_speech_at_pos: u64,
    pub fn_get_fitness_current_level: u64,
    pub fn_ped_set_metabolism_full: u64,
    pub fn_ped_set_metabolism_94: u64,
    pub fn_ped_set_metabolism_3a8: u64,
    pub fn_ped_set_metabolism_388_38c: u64,
    pub fn_inv_add_equip_item: u64,
    pub fn_inv_can_carry_item: u64,
    pub fn_inv_resolve_duffel_slot: u64,
    pub fn_inv_equip_slot_direct: u64,
    pub fn_inv_get_item_equip_slot: u64,
    pub fn_inv_lookup_catalog_item: u64,
    pub fn_set_minimap_fow_enabled: u64,
    pub fn_fow_set_layer_enabled: u64,
    pub fn_fow_get_layer_enabled: u64,
    pub fn_reset_minimap_fow: u64,
    pub fn_get_fow_mgr: u64,
    pub fn_request_clip_set_by_hash: u64,
    pub fn_rerequest_clip_set_by_hash: u64,
    pub fn_has_clip_set_loaded_by_hash: u64,
    pub fn_get_ped_motion_comp: u64,
    pub fn_set_ped_movement_clipset_direct: u64,
    pub fn_reset_ped_movement_clipset_owner: u64,
    pub fn_reset_ped_movement_clipset_full: u64,
    pub fn_clear_ped_motion_clipset_slot: u64,
    pub fn_set_ped_clipset_blend: u64,
    pub fn_is_clipset_valid_for_ped: u64,
    pub fn_is_ped_protag_male: u64,
    pub fn_is_ped_protag_female: u64,
    pub fn_metaped_get_variations: u64,
    pub fn_speech_req_init: u64,
    pub fn_speech_req_set_params: u64,
    pub fn_speech_play_ped_direct: u64,
    pub fn_speech_req_dtor_inner: u64,
    pub fn_speech_req_heap_free: u64,
    pub fn_get_component_by_hash: u64,
    pub fn_play_animal_vocalization: u64,
    pub fn_play_pain_native: u64,
    pub fn_get_ped_pain_comp: u64,
    pub fn_pain_params_init: u64,
    pub fn_play_pain_direct: u64,
    pub fn_pain_params_free: u64,
    // Schema v24 (v3.0.1 Gap-Closure: Progress UIApp, Visible 3D Bags, Pause Map FOW Gate, Map Pin Markers, Motion/Speech Telemetry)
    pub uiapp_hash_progress: u32,
    pub uiapp_entry_progress_main: u32,
    pub uiapp_entry_from_pause: u32,
    pub metaped_cat_backpack: u32,
    pub metaped_bag_backpack_m: u32,
    pub metaped_bag_backpack_f: u32,
    pub metaped_bag_duffels: [u32; 8],
    pub map_marker_active_id: u64,
    pub map_marker_pos: u64,
    pub map_pin_alt_active: u64,
    pub map_pin_alt_pos: u64,
    pub g_speech_queue_count: u64,
    pub fow_mgr_hide_flag_off: u64,
    pub fow_mgr_hide_render_off: u64,
    pub fow_layer_enabled_off: u64,
    pub fow_layer_revealed_all_off: u64,
    pub motion_clipset_owner_off: u64,
    pub motion_active_clipset_off: u64,
    pub motion_blend_clipset_off: u64,
    pub fn_launch_uiapp_by_hash_ret: u64,
    pub fn_fow_is_layer_revealed_all: u64,
    // Schema v25 (v3.0.1 Rev 2: Real 3D Bags CAT, Female Duffels/Totes, Inv GUID Offsets, Real LocoController API)
    pub metaped_cat_bags_3d: u32,
    pub metaped_cat_fannypack: u32,
    pub metaped_bag_duffels_f: [u32; 8],
    pub g_loco_manager: u64,
    pub loco_motion_type_table_groups: u64,
    pub loco_motion_type_table_ptr: u64,
    pub loco_mt_stairs: u32,
    pub loco_mt_style_a: u32,
    pub loco_mt_style_b: u32,
    pub loco_mt_style_c: u32,
    pub loco_mt_style_d: u32,
    pub inv_item_def_off: u64,
    pub inv_def_hash_off: u64,
    pub loco_ctrl_off: u64,
    pub loco_arch_hash_off: u64,
    pub loco_arch_ptr_off: u64,
    pub fn_get_ped_loco_comp: u64,
    pub fn_set_ped_movement_style: u64,
    pub fn_reset_ped_movement_style: u64,
    pub fn_get_ped_movement_style: u64,
    pub fn_loco_set_motion_style: u64,
    pub fn_loco_reset_motion_style: u64,
    pub fn_loco_has_motion_type: u64,
    pub fn_loco_find_motion_type: u64,
    pub fn_loco_get_active_archetype: u64,
    pub fn_loco_refresh_archetype: u64,
    pub fn_loco_invalidate: u64,
    // Schema v26 (v3.0.1 Run 2 Final Fixes: Direct Player Melee, Animal Vocal Chain, Pause-Safe Tick + Mission DeepLink, Async Bag GUID)
    pub g_is_game_paused: u64,
    pub inv_invalid_tx_id: u64,
    pub uiapp_cat_missions_ch1: u32,
    pub uiapp_cat_missions_card: u32,
    pub uiapp_deeplink_flags: u32,
    pub ped_vtable_get_speech_off: u64,
    pub audio_ent_vtable_get_comp_mgr_off: u64,
    pub model_info_animal_audio_hash_off: u64,
    pub pause_safe_tick_callsite: u64,
    pub pause_safe_tick_orig_target: u64,
    pub fn_task_put_ped_into_melee: u64,
    pub fn_get_ped_speech_entity_direct: u64,
    pub fn_get_component_by_hash_alt: u64,
    pub fn_get_game_dat_mgr: u64,
    pub fn_game_dat_lookup_class: u64,
    pub fn_inv_lookup_item_db: u64,
    pub fn_is_game_paused: u64,
    // Schema v27 (v3.0.1 Run 3 Closure: Dual-Layer 3D Bag Bodies, Real CHealthComponent, 3-Tier Animal Vocal, 0-Arg Scripts)
    pub metaped_cat_back_gear: u32,
    pub metaped_bag_body_backpack_f: u32,
    pub metaped_bag_body_backpack_f_tank: u32,
    pub metaped_bag_body_backpack_m: u32,
    pub metaped_bag_body_loot: [u32; 5],
    pub animal_vocal_ctx_default: u32,
    pub animal_vocal_engine_call: u32,
    pub script_hash_standalone_0arg: u32,
    pub script_hash_photomode: u32,
    pub script_hash_gym: u32,
    pub script_hash_arcade: u32,
    pub health_comp_cur_off: u64,
    pub health_comp_max_off: u64,
    pub fn_get_ped_health_comp: u64,
    pub fn_health_comp_set_health: u64,
    pub fn_health_comp_is_dead: u64,
    pub fn_get_ped_speech_ent_direct: u64,
    pub fn_speech_play_sound_hash: u64,
    // Schema v28 (v3.1.0: Character Appearance Swap, Full Base-Body Strip, 5-Layer Owned-Car Unlock,
    // Pause-Map POI Star Marker Swiss-Table, and True 6-Star Max Wanted API)
    pub metaped_cat_bodyuppers: u32,
    pub metaped_cat_bodylowers: u32,
    pub metaped_cat_bodynipples: u32,
    pub metaped_cat_bodygenitals: u32,
    pub metaped_cat_body_lower_f_detail: u32,
    pub metaped_body_upper_root_m: u32,
    pub metaped_body_upper_root_f: u32,
    pub metaped_body_upper_protag_m: u32,
    pub metaped_body_upper_protag_f: u32,
    pub metaped_body_lower_root_m: u32,
    pub metaped_body_lower_root_f: u32,
    pub metaped_body_lower_bare_m: u32,
    pub metaped_body_lower_bare_f: u32,
    pub metaped_body_lower_protag_m: u32,
    pub metaped_body_lower_protag_f: u32,
    pub metaped_body_nipples_f: u32,
    pub metaped_body_nipples_f_base: u32,
    pub g_map_marker_mgr: u64,
    pub max_wanted_points: u64,
    pub wanted_max_points_cap: u64,
    pub entity_model_info_off: u64,
    pub model_info_hash64_off: u64,
    pub model_info_filed_hash_off: u64,
    pub outfit_record_lod_off: u64,
    pub outfit_record_token_off: u64,
    pub veh_entry_state_off: u64,
    pub veh_door_lock_bitset_off: u64,
    pub veh_door_lock_override_off: u64,
    pub veh_door_lock_flags61_off: u64,
    pub veh_door_lock_flags62_off: u64,
    pub veh_door_lock_flags63_off: u64,
    pub veh_seat_mgr_flags10_off: u64,
    pub veh_seat_mgr_flags14_off: u64,
    pub veh_seat_mgr_block_entry_off: u64,
    pub veh_seat_mgr_excl_driver_off: u64,
    pub veh_var_comp_flags_off: u64,
    pub veh_tracker_arr_count_off: u64,
    pub veh_tracker_arr_ptr_off: u64,
    pub veh_tracker_entry_stride: u64,
    pub veh_tracker_entry_flags_off: u64,
    pub map_marker_groups_count_off: u64,
    pub map_marker_groups_ptr_off: u64,
    pub map_marker_group_stride: u64,
    pub map_marker_bucket_stride: u64,
    pub map_marker_entries_off: u64,
    pub map_marker_entry_stride: u64,
    pub map_marker_count_off: u64,
    pub map_marker_max_entries: u64,
    pub ped_factory_callsite_1: u64,
    pub ped_factory_callsite_2: u64,
    pub ped_factory_orig_target: u64,
    pub dress_ped_callsite_1: u64,
    pub dress_ped_callsite_2: u64,
    pub dress_ped_callsite_3: u64,
    pub dress_ped_callsite_4: u64,
    pub dress_ped_callsite_5: u64,
    pub dress_ped_callsite_6: u64,
    pub dress_ped_orig_target: u64,
    pub session_reset_callsite_1: u64,
    pub session_reset_callsite_2: u64,
    pub session_reset_orig_target: u64,
    pub fn_get_model_look_appearance: u64,
    pub fn_is_model_and_look_loaded: u64,
    pub fn_request_model_and_look_async: u64,
    pub fn_is_stream_req_loaded: u64,
    pub fn_resolve_stream_req_look: u64,
    pub fn_pin_outfit_record: u64,
    pub fn_stream_req_dtor: u64,
    pub fn_stream_look_for_model: u64,
    pub fn_lookup_outfit_record: u64,
    pub fn_dress_existing_ped: u64,
    pub fn_session_reset: u64,
    pub fn_composer_alloc: u64,
    pub fn_composer_clear: u64,
    pub fn_composer_add_look: u64,
    pub fn_composer_read_entry: u64,
    pub fn_composer_release: u64,
    pub fn_veh_set_doors_locked_direct: u64,
    pub fn_veh_door_lock_set_state: u64,
    pub fn_veh_clear_exclusive_drivers: u64,
    pub fn_set_max_wanted_level: u64,
    pub fn_wanted_points_for_level: u64,
    pub fn_wanted_level_for_points: u64,
    // Schema v29 (v3.1.1: Real Story Mission Replay Launcher — thread-safe 24B DeepLink,
    // Feed Confirm-YES delivery, in-memory STAT_HIGHEST_MEDAL unlock gates & live replay flags)
    pub ui_event_channel_feed: u32,
    pub ui_event_confirm_yes: u32,
    pub stat_base_highest_medal: u32,
    pub uiapp_cat_missions_ch2: u32,
    pub uiapp_cat_missions_ch3: u32,
    pub uiapp_cat_missions_ch4: u32,
    pub uiapp_cat_missions_ch5: u32,
    pub mission_gate_prolo: u32,
    pub mission_gate_chase: u32,
    pub mission_gate_ch2: u32,
    pub mission_gate_ch3: u32,
    pub mission_gate_ch4: u32,
    pub mission_gate_ch5: u32,
    pub fn_launch_uiapp_queued: u64,
    pub fn_launch_uiapp_with_deeplink_ret: u64,
    pub fn_launch_uiapp_with_deeplink_bool: u64,
    pub fn_close_pause_menu: u64,
    pub fn_stat_id_is_unlocked_mission: u64,
    pub fn_get_mission_replay_flags: u64,
    pub fn_ui_events_is_pending: u64,
    pub fn_mission_is_flag_set: u64,
    // Schema v30: Direct In-VM Story Mission Replay Invocation (zero UIApp / zero fake GC objects)
    pub g_scr_type_map_cap: u64,
    pub g_scr_type_map_ptr: u64,
    pub scr_prog_hash_imp01: u32,
    pub scr_prog_hash_imp03: u32,
    pub scr_type_id_mission_replay: u32,
    pub scr_pc_story_tick_steady: u32,
    pub scr_pc_resolve_mission_guid: u32,
    pub scr_pc_start_replay_movenext: u32,
    pub scr_thread_tick_cb_handle: u64,
    pub scr_prog_types_ptr: u64,
    pub scr_prog_imports_cnt: u64,
    pub scr_prog_imports_ptr: u64,
    pub fn_scr_vm_switch_thread: u64,
    pub fn_scr_vm_restore_thread: u64,
    pub fn_scr_gc_handle_resolve: u64,
    pub fn_scr_vm_invoke_method: u64,
    pub fn_scr_thread_find_by_id: u64,
    // Schema v30: Live Vehicle License Plate Editor (`CVehicleModComp` + `CVehicleLicensePlateData`)
    pub veh_mod_comp_plate_text_off: u64,
    pub veh_mod_comp_plate_dirty_off: u64,
    pub veh_vis_comp_owner_off: u64,
    pub fn_get_veh_visual_comp: u64,
    pub fn_get_veh_mod_comp: u64,
    pub fn_get_veh_plate_data: u64,
    pub fn_veh_plate_set_string: u64,
    pub fn_veh_plate_rebuild: u64,
    pub fn_veh_plate_sync_all_cse: u64,
    pub fn_veh_plate_get_text: u64,
    pub fn_veh_plate_attr_query_init: u64,
    pub fn_veh_mod_comp_find_attr: u64,
    pub fn_veh_mod_comp_remove_item: u64,
    pub fn_veh_randomize_plate_direct: u64,
    // Schema v30: True-Flood-World Sea Level globals (`g_WaterManager*` + outer ocean horizon height)
    pub water_manager_ptr: u64,
    pub water_level_vfx: u64,
    // Schema v31 (v3.1.2): Exact `CVehicleModelInfo::m_vehicleClass` + `CWeaponInfoData` Categories
    pub model_info_veh_class: u64,
    pub wep_data_group_off: u64,
    pub wep_data_type_off: u64,
    pub wep_data_flags_off: u64,
    pub wep_group_pistol: u32,
    pub wep_group_revolver: u32,
    pub wep_group_stungun: u32,
    pub wep_group_smg: u32,
    pub wep_group_rifle: u32,
    pub wep_group_sniper: u32,
    pub wep_group_mg: u32,
    pub wep_group_repeater: u32,
    pub wep_group_shotgun: u32,
    pub wep_group_heavy: u32,
    pub wep_group_launcher: u32,
    pub wep_group_thrown: u32,
    pub wep_group_bow: u32,
    pub wep_group_melee: u32,
    pub wep_group_unarmed: u32,
    // Schema v32 (v3.1.3): Motorbike Seatbelt (`SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE` core)
    pub fn_set_ped_can_be_knocked_off_vehicle: u64,
    // Schema v33 (v3.1.4): Native Vehicle Camera Auto-Center & Standalone Co-Op Vehicle Creation
    pub veh_cam_autocenter_base: u64,
    pub veh_cam_autocenter_air: u64,
    pub fn_veh_params_ctor: u64,
    pub fn_veh_params_dtor: u64,
    // Schema v34 (v3.1.4): Explicit-Slot Cash (Wallet/ATM/Safe/Holding) & Zero-Leak Co-Op Entity Teardown
    pub cash_safe_slot: u32,
    pub cash_holding_slot: u32,
    pub cash_atm_alt_slot: u32,
    pub inv_empty_guid: u64,
    pub fn_inv_lookup_slot_def: u64,
    pub fn_inv_find_slots_for_item: u64,
    pub fn_inv_get_root_guid: u64,
    pub fn_inv_add_req_ctor: u64,
    pub fn_inv_submit_single_req: u64,
    pub fn_inv_add_req_dtor: u64,
    pub fn_destroy_vehicle_now: u64,
    pub fn_destroy_ped_deferred: u64,
    pub fn_delete_vehicle_helper: u64,
    // Schema v36 (v3.1.6): Reversible Sky Color (`CTimeCycle`), Wind Speed/Dir (`CWind`),
    // and 3 additional spawn-time ambient ped randomization callsites
    pub wind_base_speed: u64,
    pub wind_base_dir_deg: u64,
    pub wind_gust_force: u64,
    pub wind_speed_override: u64,
    pub wind_speed_override_active: u64,
    pub wind_dir_override_vec4: u64,
    pub wind_dir_override_active: u64,
    pub tc_keyframe_buf_a: u64,
    pub tc_keyframe_buf_b: u64,
    pub sky_rayleigh_rgb_off: u64,
    pub sky_mie_scat_rgb_off: u64,
    pub sky_tint1_rgb_off: u64,
    pub sky_tint2_rgb_off: u64,
    pub sky_tint3_rgb_off: u64,
    pub sky_night1_rgb_off: u64,
    pub sky_night2_rgb_off: u64,
    pub sky_moon_rgb_off: u64,
    pub sky_tc_apply_callsite: u64,
    pub sky_tc_apply_orig_target: u64,
    pub rainbo_ped_ambient_callsite_5: u64,
    pub rainbo_ped_ambient_callsite_6: u64,
    pub rainbo_ped_inline_callsite: u64,
    pub rainbo_ped_inline_orig_target: u64,
    pub fn_set_wind_speed: u64,
    // Schema v37 functions (Native Mat34V / Metabolism Ped Height Scale Readback & Override)
    pub fn_ped_get_scale_metab: u64,
    pub fn_ped_set_scale_override: u64,
    pub fn_ped_clear_scale_override: u64,
    // Schema v38 functions (True Crosshair-Lock Aimbot, Orbit Controller, SKEL_Head Bone World Pos, Persistent RPG Attribute Ranks)
    pub fn_cam_set_world_heading_and_pitch: u64,
    pub fn_cam_has_orbit: u64,
    pub fn_cam_get_orbit: u64,
    pub fn_cam_orbit_set_angles: u64,
    pub fn_ped_get_skeleton: u64,
    pub fn_skel_get_bone_obj_mtx: u64,
    pub fn_protag_set_attr_rank: u64,
    pub fn_ped_set_attr_rank: u64,
    pub fn_ped_get_attr_obj: u64,
    // Schema v39 functions & offsets (`#578`: Combat Unlock, Protected NPCs, Native First-Person Camera)
    pub fn_get_player_info_comp: u64,
    pub fn_set_damage_proof_reset_flag: u64,
    pub fn_set_entity_invincible_reset: u64,
    pub fn_get_ped_slot25_comp: u64,
    pub fn_get_cam_view_mode_safe: u64,
    pub fn_set_cam_view_mode: u64,
    pub fn_get_first_person_cam: u64,
    pub fn_get_cam_fp_settings: u64,
    pub fn_is_fp_view_mode: u64,
    pub dp_comp_reset_flags_off: u64,
    pub cam_dir_fp_allowed_off: u64,
    pub cam_dir_fp_avail_off: u64,
    pub cam_dir_fp_active_off: u64,
    pub cam_vm_cur_off: u64,
    pub cam_vm_prev_off: u64,
    pub cam_vm_tp_dist_off: u64,
    pub cam_fp_settings_block_off: u64,
    // Schema v40 functions & offsets (`#601`: Co-Op v3 ped locomotion, bullet tracers & seat readback)
    pub fn_task_go_straight_to_coord: u64,
    pub fn_task_go_straight_to_coord_real: u64,
    pub fn_task_go_to_coord_while_aiming_at_coord: u64,
    pub fn_task_go_to_coord_simple: u64,
    pub fn_task_jump: u64,
    pub fn_task_vehicle_aim_at_coord: u64,
    pub fn_task_vehicle_shoot_at_coord: u64,
    pub fn_set_ped_desired_move_blend: u64,
    pub fn_shoot_bullet_between_coords: u64,
    pub fn_veh_get_ped_seat_idx: u64,
    pub fn_veh_get_max_seats: u64,
    pub fn_veh_get_ped_in_seat: u64,
    pub veh_seat_mgr_driver_seat_off: u64,
    pub veh_seat_mgr_max_seat_off: u64,
    // Schema v41 (v3.2.2: Hold Crouch -> Prone, Door/Vault System, Hidden Vehicle Mods / 4th Kit,
    // Unlimited Multi-Part Dismemberment, and MetaPed Pure-Detail Slot Guard)
    pub g_player_info_tunables: u64,
    pub fn_set_ped_stance_012: u64,
    pub fn_loco_set_stand: u64,
    pub fn_loco_set_crouch: u64,
    pub fn_loco_set_prone: u64,
    pub fn_can_ped_go_prone: u64,
    pub fn_loco_set_stance_all: u64,
    pub fn_can_ped_enter_stance: u64,
    pub fn_get_door_comp: u64,
    pub fn_door_set_flag_layer: u64,
    pub fn_door_set_open_ratio: u64,
    pub fn_door_comp_set_open_ratio: u64,
    pub fn_door_comp_swing_away: u64,
    pub fn_door_comp_get_open_ratio: u64,
    pub fn_get_closest_door_entity: u64,
    pub g_door_reg_cap: u64,
    pub g_door_reg_count: u64,
    pub g_door_reg_ptr: u64,
    pub fn_door_reg_set_locked: u64,
    pub fn_get_veh_mod_kit_hash: u64,
    pub fn_apply_veh_mod_item_by_hash: u64,
    pub fn_veh_mod_comp_apply_item: u64,
    pub fn_remove_veh_mod_item_by_hash: u64,
    pub fn_get_veh_kit_preset_items: u64,
    pub fn_get_veh_kit_preset_items_inner: u64,
    pub fn_has_veh_mod_tag: u64,
    pub fn_get_veh_installed_mods: u64,
    pub fn_get_veh_installed_mod_cats: u64,
    pub fn_get_veh_extra_comp_inline: u64,
    pub g_dismember_mgr: u64,
    pub fn_apply_ped_dismemberment: u64,
    pub fn_dismember_req_init: u64,
    pub fn_dismember_req_add_limb: u64,
    pub fn_get_ped_dismember_mask: u64,
    pub fn_set_ped_dismember_mask: u64,
    pub fn_can_ped_be_dismembered: u64,
    pub fn_get_ped_damage_comp_by_id: u64,
    pub fn_get_ped_weapon_comp: u64,
    pub fn_get_game_time_ms: u64,
    pub g_game_time_ms: u64,
    pub fn_get_ms_since_death: u64,
    pub g_dismember_thresh_limb: u64,
    pub g_dismember_thresh_limb_init: u64,
    pub g_dismember_thresh_head: u64,
    pub g_dismember_thresh_head_init: u64,
    pub g_dismember_disabled: u64,
    pub metaped_cat_body_detail_extra: u32,
    pub g_metaped_item_catalog_count: u64,
    pub g_metaped_item_catalogs: u64,
    pub metaped_body_detail_m_0: u32,
    pub metaped_body_detail_m_1: u32,
    pub metaped_body_detail_f_0: u32,
    pub metaped_body_detail_f_1: u32,
    pub metaped_body_lower_f_detail_base: u32,
    pub metaped_body_genitals_m_base: u32,
    pub fn_metaped_lookup_item_inner: u64,
    pub fn_metaped_is_protected_cat: u64,
    pub fn_metaped_get_anatomy_cats: u64,
    // Schema v41 Bonus Target #6: Combat Walk/Jog/Sprint (Action Mode) & Full Named NPC Walk Styles
    pub fn_set_ped_using_action_mode_comp: u64,
    pub fn_is_ped_using_action_mode: u64,
    pub fn_clear_player_action_mode_timers: u64,
    pub fn_loco_inc_world_situation: u64,
    pub fn_loco_dec_world_situation: u64,
    pub fn_loco_refresh_archetype_full: u64,
    pub fn_loco_lookup_archetype: u64,
    pub fn_loco_lookup_arch_group: u64,
    pub fn_ped_get_loco_archetype: u64,
    pub wep_comp_action_flags_off: u64,
    pub wep_comp_action_end_time_off: u64,
    pub loco_ctrl_upper_arch_off: u64,
    pub loco_ctrl_world_sit_ref_off: u64,
    pub loco_ctrl_dirty_default_off: u64,
    pub loco_mgr_arch_tbl_off: u64,
    pub loco_mgr_arch_group_tbl_off: u64,
    pub model_info_loco_group_off: u64,
    pub loco_arch_name_off: u64,
    pub loco_arch_fallback_name_off: u64,
    pub loco_arch_default_mt_off: u64,
    pub loco_arch_fallback_ptr_off: u64,
    pub loco_arch_gamemode_off: u64,
    pub loco_arch_upper_ptr_off: u64,
    // Schema v42 (`v3.2.3`): Combat Walk player charge/timers, Walk Styles eval-ctx hook & gait diff,
    // lock-free KBM+Controller aiming, and direct vehicle linear velocity
    pub g_loco_motion_type_ptrs: u64,
    pub g_loco_motion_array: u64,
    pub fn_get_player_info_ecs: u64,
    pub fn_set_player_action_mode_timer: u64,
    pub fn_add_player_action_mode_charge: u64,
    pub fn_get_ped_timer_comp: u64,
    pub fn_set_ped_timer: u64,
    pub fn_is_using_action_mode_condition: u64,
    pub fn_get_phys_vel_comp: u64,
    pub fn_get_phys_velocity_inner: u64,
    pub loco_eval_ctx_callsite: u64,
    pub loco_eval_ctx_orig_target: u64,
    pub pi_action_ctrl_off: u64,
    pub action_ctrl_charge_off: u64,
    pub pi_targeting_off: u64,
    pub targeting_aim_input_off: u64,
    pub targeting_lockon_ent_off: u64,
    pub targeting_free_aim_off: u64,
    pub phys_vel_vec_off: u64,
    pub loco_arch_lut_off: u64,
    pub loco_arch_default_mt_ptr_off: u64,
    pub loco_mt_motion_start_off: u64,
    pub loco_mt_motion_count_off: u64,
    pub loco_mt_motion_idx_off: u64,
    pub loco_motion_clipset_off: u64,
    pub loco_motion_min_gait_off: u64,
    pub loco_motion_max_gait_off: u64,
    // Schema v43 (Wave A v3.2.4 bug fixes: #33 Pacejka tire grip, #34 head scale resync,
    // #32 club weapon locks, #20 Karma/Temperament HUD refresh)
    pub fn_get_veh_perf_mod_comp: u64,
    pub fn_ped_apply_scale_metab_inner: u64,
    pub fn_get_entity_render_comp: u64,
    pub fn_get_ped_combat_slot2a: u64,
    pub fn_temp_apply_delta_with_hud: u64,
    // Schema v44 (Wave B v3.3.0: Multiplayer v4, Story Mode Co-Op, Vehicle/Ped high-fidelity sync,
    // aiming IK, clean ragdoll, multi-seat, and real PvP / mission-enemy health damage)
    pub g_scr_threads_count: u64,
    pub g_mission_replay_mgr: u64,
    pub g_cutscene_mgr_handle: u64,
    pub g_primary_blip_route_slot: u64,
    pub entity_pop_type_flags_off: u64,
    pub blip_world_pos_off: u64,
    pub blip_display_state_off: u64,
    pub blip_style_ptr_off: u64,
    pub blip_style_gps_flags_off: u64,
    pub blip_attached_ent_handle_off: u64,
    pub veh_lights_headlights_off: u64,
    pub veh_lights_highbeams_off: u64,
    pub veh_lights_forced_off: u64,
    pub veh_lights_brake_flags_off: u64,
    pub veh_audio_horn_float_off: u64,
    pub veh_audio_siren_mode_off: u64,
    pub veh_door_count_off: u64,
    pub veh_door_array_ptr_off: u64,
    pub veh_door_entry_stride: u64,
    pub veh_door_entry_sub_ptr_off: u64,
    pub veh_door_sub_open_ratio_off: u64,
    pub veh_door_sub_flags_off: u64,
    pub veh_door_entry_flags_off: u64,
    pub veh_door_entry_id_off: u64,
    pub veh_mod_comp_kit_hash_off: u64,
    pub veh_mod_comp_installed_count_off: u64,
    pub veh_mod_comp_installed_arr_off: u64,
    pub veh_mod_item_hash_off: u64,
    pub ped_wardrobe_container_off: u64,
    pub ped_wardrobe_item_count_off: u64,
    pub ped_wardrobe_chunk_ptrs_off: u64,
    pub ped_wardrobe_slot_stride: u64,
    pub ped_wardrobe_item_hash_off: u64,
    pub ped_wardrobe_cat_hash_off: u64,
    pub ped_loco_cur_stance_off: u64,
    pub ped_ragdoll_state_flags_off: u64,
    pub ped_status_flags_off: u64,
    pub health_comp_dead_flag_off: u64,
    pub targeting_comp_ptr_off: u64,
    pub targeting_aimed_entity_off: u64,
    pub fn_is_any_cutscene_active: u64,
    pub fn_is_cutscene_active: u64,
    pub fn_veh_ctrl_get_steering: u64,
    pub fn_veh_ctrl_get_throttle: u64,
    pub fn_veh_ctrl_get_brake: u64,
    pub fn_veh_ctrl_get_handbrake: u64,
    pub fn_veh_ctrl_set_channel: u64,
    pub fn_veh_ctrl_set_handbrake: u64,
    pub fn_veh_ctrl_set_brake: u64,
    pub fn_get_veh_lights_comp: u64,
    pub fn_veh_lights_apply_state: u64,
    pub fn_veh_set_brake_lights: u64,
    pub fn_get_veh_audio_comp: u64,
    pub fn_veh_is_horn_active: u64,
    pub fn_get_veh_door_comp: u64,
    pub fn_veh_door_find: u64,
    pub fn_get_ped_loco_state: u64,
    pub fn_task_aim_gun_at_coord: u64,
    pub fn_task_shoot_at_coord: u64,
    pub fn_get_ped_ragdoll_state: u64,
    pub fn_set_ped_can_ragdoll_direct: u64,
    pub fn_set_ped_ragdoll_direct: u64,
    pub fn_ragdoll_ctrl_clear: u64,
    pub fn_get_ped_flags_comp: u64,
    // Schema v45 (`v3.3.4`): Phone Savings (`0x54A4FBDB`), live per-account `GetMaxCapacity`,
    // `CInventoryManager` (all protagonist inventories), and Phone Banking UI balance sync
    pub inv_manager: u64,
    pub fn_inv_get_max_capacity: u64,
    pub fn_publish_phone_bank_balances: u64,
    // Schema v46 (`v3.3.6`): Real `g_waypointMgr` + `g_blipPool`, native persistent cheats,
    // no-recoil/perfect accuracy, native ped gender (`IsPedMale`), infinite fuel min-petrol fraction,
    // corpse carrying flags, RV interior pinning/retention, and direct script hash launcher
    pub g_waypoint_mgr: u64,
    pub g_interior_proxy_pool: u64,
    pub fn_is_waypoint_active: u64,
    pub fn_get_waypoint_coords: u64,
    pub fn_set_explosive_ammo_cheat_inner: u64,
    pub fn_set_fire_ammo_cheat_inner: u64,
    pub fn_set_player_shot_inacc_inner: u64,
    pub fn_set_ped_accuracy_direct: u64,
    pub fn_is_ped_male_direct: u64,
    pub fn_veh_set_min_petrol_level_frac: u64,
    pub fn_set_portable_carry_enabled_inner: u64,
    pub fn_set_all_carrying_flags_inner: u64,
    pub fn_get_entity_carry_comp: u64,
    pub fn_get_interior_from_entity_inner: u64,
    pub fn_pin_interior_in_memory_inner: u64,
    pub fn_retain_entity_in_interior_inner: u64,
    pub fn_req_script_hash_async_inner: u64,
    pub fn_has_script_hash_loaded_inner: u64,
    pub fn_start_new_script_hash_inner: u64,
    // Schema v47 (`v3.3.7`): Savegame inventory PostLoad hooks to preserve custom/over-cap cash across restarts
    pub fn_savegame_inv_v2_post_load: u64,
    pub fn_savegame_inv_v1_post_load: u64,
    // Schema v48 (`v3.3.8`): Native MetaPed OutfitComposer & anatomy tag whitelist (#38), plus
    // entity damage container for multi-channel vehicle Auto-Repair (#798)
    pub g_metaped_composer_lock: u64,
    pub metaped_body_nipples_npc_root: u32,
    pub metaped_body_genitals_npc_m: u32,
    pub fn_metaped_lock_acquire: u64,
    pub fn_metaped_lock_release: u64,
    pub fn_metaped_composer_alloc: u64,
    pub fn_metaped_composer_release: u64,
    pub fn_metaped_composer_clear: u64,
    pub fn_metaped_composer_lookup: u64,
    pub fn_metaped_composer_add_item: u64,
    pub fn_metaped_composer_finalize: u64,
    pub fn_metaped_lookup_item_tag_92f4: u64,
    pub fn_metaped_whitelist_add: u64,
    pub fn_metaped_whitelist_remove: u64,
    pub fn_get_entity_damage_comp: u64,
    // Schema v49 (`v3.3.9`): Native per-species animal combat tasks, CAnimalTuning, & active-only CTaskMelee hooks
    pub fn_get_animal_tuning_comp: u64,
    pub fn_get_animal_tuning: u64,
    pub fn_task_combat_animal: u64,
    pub fn_task_combat_animal_charge: u64,
    pub fn_task_combat_animal_warn: u64,
    pub fn_get_ped_player_comp: u64,
    pub fn_task_melee_state6_decide: u64,
    pub fn_task_melee_pre_fsm: u64,
    pub fn_task_melee_state0: u64,
    // Schema v50 (`v3.3.9` Batch 2): PostFX Vignette/DoF (#49), Ground Snow Mgr, Minimap/Radar Zoom,
    // Infinite Nitro VFX, & True Persistent Ped/Vehicle Population Density + Caps
    pub g_fallen_snow_mgr: u64,
    pub g_fallen_snow_level: u64,
    pub g_minimap: u64,
    pub g_radar_zoom_scale: u64,
    pub g_radar_zoom_mult_flag: u64,
    pub ped_density_persist_1: u64,
    pub ped_density_persist_2: u64,
    pub ped_density_persist_3: u64,
    pub veh_traffic_density_frame: u64,
    pub veh_traffic_density_persist: u64,
    pub veh_traffic_density_cap: u64,
    pub veh_random_density: u64,
    pub veh_parked_density_frame: u64,
    pub veh_parked_density_persist: u64,
    pub veh_parked_density_cap: u64,
    pub fn_postfx_frame_finalize: u64,
    pub fn_postfx_dof_reset: u64,
    pub fn_set_bigmap_mode: u64,
    pub fn_set_radar_zoom_range: u64,
    pub fn_veh_toggle_nitrous: u64,
    // Schema v51 (`v3.3.9` #38 Polish & Spawned Vehicle Persistence): Live MetaPed baseSkinTone
    // query, OutfitComposer tag-map preservation, and `CVehicle::SetPopType` (`0x00cb6f80`)
    pub fn_metaped_get_base_skin_tone: u64,
    pub fn_metaped_lookup_outfit_meta: u64,
    pub fn_metaped_composer_add_hash_tag: u64,
    pub fn_metaped_composer_add_int_tag: u64,
    pub fn_veh_set_pop_type: u64,
    // Schema v52 (`v3.3.9` Final Polish): True Expanded Big Minimap (`Push/PopEnhanceRadar`),
    // Visible White Ground Snow (`g_snow_mask_tex`/`NoneWhite`/`SetMode`), & Composer pool cap
    pub g_snow_mask_tex: u64,
    pub g_snow_coverage_cb: u64,
    pub g_fallen_snow_season0: u64,
    pub g_fallen_snow_season2: u64,
    pub g_weather_snow_override: u64,
    pub g_tex_none_white: u64,
    pub g_metaped_composer_pool_cap: u64,
    pub fn_minimap_push_enhance_radar: u64,
    pub fn_minimap_pop_enhance_radar: u64,
    pub fn_fallen_snow_set_mode: u64,
    pub fn_fallen_snow_create_buf: u64,
    // Schema v53 (`v3.4.2` #53 Phone Swap Stability): Optional 5-byte `scrThread::Run`
    // `IOFFSET_LOAD` null-dereference guard callsite (`[48 8b 4c 11 08 e9]`).
    pub scr_vm_ioffset_load_site: u64,
    // Schema v54 (`v3.4.3` #53 Phone/Script Swap Stability): Optional 6-byte `scrThread::Run`
    // virtual method-call null-object guard callsite (`[49 8b 3f 48 89 f9 c5 f8 77]`).
    pub scr_vm_method_call_site: u64,
    // Schema v55 (`v3.4.4` Heavy Rain Visible Raindrops): Native `CWeather::SetWeatherNow(id, flags)`
    // that immediately refreshes precipitation/raindrop emitters, clouds, wind & wetness.
    pub fn_weather_set_now: u64,
    // Schema v56 (`v3.4.5` Manual Transmission): `get_veh_transmission_comp(ent_id)` & native
    // `veh_set_max_min_gear(&veh_h, max_gear, min_gear)` (`CTransmission::SetMaxAndMinGear`).
    pub fn_get_veh_transmission_comp: u64,
    pub fn_veh_set_max_min_gear: u64,
    // Schema v56 (`v3.4.5` #65 Auto-Repair cosmetic damage): broken fragment bits (mirrors/windows/bumpers/skirts),
    // detached part count (`GET_VEHICLE_NUM_OF_BROKEN_OFF_PARTS`), and permanent body deformation (`_GET_VEHICLE_PERMANENT_DEFORMATION`).
    pub fn_veh_has_broken_frag_bits: u64,
    pub fn_veh_num_broken_off_parts: u64,
    pub fn_veh_perm_deformation: u64,
    // Schema v56 Wave 3.5 (`v3.4.5` Deep Fix Blitz):
    // - Rain cloud override `[f32; 4]` (`g_rain_override_vec`) + native `set_rain(f32)` for visible raindrops
    // - Vignette shader uploader (`postfx_vignette_upload`, 19-byte prologue) for complete `#49` zeroing
    // - Player `CControl` combat action unblock/guard (`get_player_control`, `ccontrol_enable_action`, `ccontrol_disable_action`) for `#32`
    // - Native ground placement (`place_entity_on_ground`, `set_vehicle_on_ground`) for `#66`
    // - Vehicle ownership (`set_veh_owned_by_player`) for `#63`
    // - Direct `CStatsMgr` fitness/attribute writers (`stat_write_fitness_lvl`, `stat_write_attr_int`) for Phone Fitness App sync
    pub g_rain_override_vec: u64,
    pub fn_set_rain: u64,
    pub fn_postfx_vignette_upload: u64,
    pub fn_get_player_control: u64,
    pub fn_ccontrol_enable_action: u64,
    pub fn_ccontrol_disable_action: u64,
    pub fn_place_entity_on_ground: u64,
    pub fn_set_vehicle_on_ground: u64,
    pub fn_set_veh_owned_by_player: u64,
    pub fn_stat_write_fitness_lvl: u64,
    pub fn_stat_write_attr_int: u64,
    // Schema v56 Wave 3.5 (`#1022` Co-Op LOD0 + vehicle visibility):
    pub fn_veh_set_lod_multiplier: u64,
    pub fn_veh_request_high_detail_model: u64,
    pub fn_entity_set_visible: u64,
    // Schema v56 Wave 3.6 (Surgical Live-Verify Fixes):
    // - Secondary stat write guard flag (`stat_write_guard_flag2`, checked when `(flags & 6) == 0`)
    // - Native `ENTITY::GET_ENTITY_VELOCITY` inner (`get_entity_velocity_inner(&mut Vec4A, &ScriptHandle, -1)`)
    // - Native `WEAPON::_DISABLE_WEAPON_SELECTION_FOR_PED` inner (`set_ped_weapon_selection_enabled`, 17-byte prologue)
    pub stat_write_guard_flag2: u64,
    pub fn_get_entity_velocity_inner: u64,
    pub fn_set_ped_weapon_selection_enabled: u64,
    // Schema v56 Wave 3.6 (`#1031` Co-Op real CVehicleCompositeComp HD LOD0 forcing):
    pub fn_veh_comp_set_forced_lod: u64,
    pub fn_get_veh_composite_holder: u64,
    // Schema v56 Wave 3.7 (`#32` safehouse/neighborhood `WEAPON::HIDE_PED_EQUIPPED_WEAPONS` guard):
    pub fn_hide_ped_equipped_weapons: u64,
    // Schema v57 Wave 4 (`v3.5.0` core engine fixes: persistent inventory rebind, weapon wheel sync,
    // early bank & workshops unlock, live fitness comp & protag handle sync, safehouse weapon strip
    // guards, per-wheel suspension stance, and window tint flush):
    pub g_unlock_mgr: u64,
    pub g_data_binding_mgr: u64,
    pub g_veh_physics_wake_tag: u64,
    pub slotid_banks: u32,
    pub item_bank_frozen: u32,
    pub item_bank_checking: u32,
    pub item_bank_savings: u32,
    pub inv_char_root_slot_idx: u64,
    pub protag_stats_key_p0: u32,
    pub protag_stats_key_p1: u32,
    pub stat_base_workout_lvl: u32,
    pub fn_get_ped_inv_comp: u64,
    pub fn_rebind_ped_inv_comp: u64,
    pub fn_inv_get_char_inv_id: u64,
    pub fn_inv_lookup_by_id: u64,
    pub fn_inv_equip_item_with_guid: u64,
    pub fn_get_ped_wep_guid_at_attach: u64,
    pub fn_get_wep_guid_equipped_in_inv: u64,
    pub fn_wep_inv_sync_wheel_cache: u64,
    pub fn_unlock_mgr_lookup_ptr: u64,
    pub fn_unlock_mgr_ensure_entry: u64,
    pub fn_unlock_mgr_write_flags_byte: u64,
    pub fn_unlock_mgr_set_flags: u64,
    pub fn_unlock_mgr_mark_persist: u64,
    pub fn_get_or_create_ped_fitness_comp: u64,
    pub fn_get_ped_fitness_comp: u64,
    pub fn_build_ped_fitness_data: u64,
    pub fn_find_protag_handle_entry: u64,
    pub fn_remove_ped_weapons_of_type: u64,
    pub fn_remove_all_ped_weapons_of_category: u64,
    pub fn_hide_ped_weapon_for_cutscene: u64,
    pub fn_set_allow_weapon_for_ped: u64,
    pub fn_veh_wheel_set_suspension_raise: u64,
    pub fn_veh_wheel_comp_reset: u64,
    pub fn_get_veh_physics_comp: u64,
    pub fn_veh_physics_wake: u64,
    pub fn_veh_mod_comp_set_window_tint_byte: u64,
    pub fn_veh_flush_visual_colors: u64,
    pub fn_veh_rebuild_color_state: u64,
    pub fn_veh_apply_color_state_to_shader: u64,
    pub fn_player_spatial_worker_inner: u64,
    pub fn_ped_zone_restriction_check: u64,
    pub fn_proj_can_detonate: u64,
    pub fn_proj_owner_check: u64,
    pub fn_proj_detonate_blocked: u64,
    pub fn_proj_weapon_is_detonable: u64,
    pub fn_back_wep_strap_equip: u64,
    pub fn_back_wep_strap_update: u64,
    pub fn_back_wep_strap_apply: u64,
    pub fn_metaped_remove_item_by_hash: u64,
    pub fn_veh_dirt_rebuild_wear_from_mods: u64,
    pub fn_get_veh_damage_comp: u64,
    // Schema v58 Wave 5 (`v3.6.0` core engine fixes: native siren/lightbar control, protected-NPC
    // targeting/safehouse weapon gate component, wheel raycast rebuild, window tint shade index,
    // and global workout-level stat prefix):
    pub stat_prefix_workout: u32,
    pub fn_veh_set_siren_native: u64,
    pub fn_veh_set_muted_sirens: u64,
    pub fn_veh_set_siren_no_driver: u64,
    pub fn_get_ped_targeting_comp: u64,
    pub fn_veh_wheel_rebuild_raycast: u64,
    pub fn_veh_mod_comp_set_window_tint_shade: u64,
    // Schema v58 Wave 5 Run 2 (`v3.6.0` follow-ups: vehicle palette tint writer, interior
    // direct-draw gate 0 bypass, and universal vignette draw-params builder):
    pub fn_veh_populate_color_state: u64,
    pub fn_can_ped_equip_in_interior: u64,
    pub fn_postfx_vignette_build: u64,
    pub g_window_tint_table: u64,
    pub g_meta_pool_base: u64,
    // Schema v59 Wave 6 (`v3.6.1` core engine fixes: player weapon-wheel handler init, bidirectional
    // native `COwnershipComponent` registration, deferred targeting null guards, and per-frame
    // zone-restriction updater/accumulator hooks):
    pub fn_inv_init_player_handler: u64,
    pub fn_set_entity_ownership: u64,
    pub fn_player_targeting_clear_functor: u64,
    pub fn_player_targeting_set_functor: u64,
    pub fn_player_zone_restrict_update: u64,
    pub fn_player_zone_restrict_accum: u64,
    pub fn_player_targeting_nofire_zone_update: u64,
    // Schema v60 Wave 7 (`v3.6.2` core engine fixes: native lens flare suppression globals
    // and live smartphone active query for 3rd-person camera/FOV auto-suspend):
    pub g_lens_flare_en_a: u64,
    pub g_lens_flare_en_b: u64,
    pub g_lens_flare_intensity: u64,
    pub fn_is_ped_using_phone: u64,
    // Schema v60 Wave 7.5 (`v3.6.2` deep-fix pass: heightmap minZ under buildings,
    // CControl hard-disable + firing/detonate gates + protected NPC cannot-die/min-HP floor):
    pub fn_get_world_min_height_at_xy: u64,
    pub fn_ccontrol_disable_action_hard: u64,
    pub fn_is_ped_firing_blocked: u64,
    pub fn_can_ped_fire_weapon: u64,
    pub fn_set_ped_health_cannot_die: u64,
    pub fn_set_ped_health_threshold: u64,
    pub fn_get_entity_protected_comp: u64,
    // Schema v62 Wave 8 (`v3.7.1` core engine fixes: club bullet safe-zone & non-lethal floor bypass,
    // model-owned multi-kit vehicle preset resolution, and Ignored-by-Everyone pool entry access):
    pub veh_mod_preset_store: u64,
    pub veh_mod_kit_store: u64,
    pub fn_is_pos_in_damage_restrict_zone: u64,
    pub fn_spatial_vol_test_bit: u64,
    pub fn_get_player_radio_station_hash: u64,
    pub fn_set_player_radio_station_spec: u64,
    pub fn_get_ped_min_health_floor: u64,
    pub fn_has_ped_injured_health_threshold: u64,
    pub fn_clamp_ped_new_health: u64,
    pub fn_can_ped_be_incapacitated: u64,
    pub fn_ped_zone_player_dmg_block: u64,
    pub fn_can_attacker_damage_victim: u64,
    pub fn_veh_mod_comp_set_kit_hash: u64,
    pub fn_veh_mod_comp_set_preset_hash: u64,
    pub fn_veh_mod_kit_collect_items: u64,
    pub fn_get_player_ignore_pool_entry: u64,
    // Stage 2 (`v4.0.0` `#1294`): 1:1 Story Co-Op (`CGameScriptHandler` / `partner_ped` / `fwAnimScene`),
    // atomic `CPhysicsComp::SetVelocityAndAngularVelocity`, and `GH #32` Nine1Nine non-temp event unblock!
    pub g_script_handler_mgr: u64,
    pub g_script_entity_ext_id: u64,
    pub g_script_entity_ext_pool: u64,
    pub g_secondary_cutscene_handle: u64,
    pub g_block_non_temp_global_flag: u64,
    pub fn_entity_get_script_handler: u64,
    pub fn_get_protagonist_ped_by_stats_key: u64,
    pub fn_get_protag_entry_for_ped: u64,
    pub fn_get_active_cutscene_anim_scene: u64,
    pub fn_resolve_anim_scene_by_id: u64,
    pub fn_anim_scene_get_playback_list_hash: u64,
    pub fn_init_anim_scene_handle: u64,
    pub fn_create_anim_scene_raw: u64,
    pub fn_load_anim_scene: u64,
    pub fn_is_anim_scene_loaded: u64,
    pub fn_start_anim_scene: u64,
    pub fn_stop_anim_scene: u64,
    pub fn_delete_anim_scene: u64,
    pub fn_is_anim_scene_running: u64,
    pub fn_is_anim_scene_finished: u64,
    pub fn_set_anim_scene_rate: u64,
    pub fn_set_anim_scene_origin_mat: u64,
    pub fn_phys_comp_set_ang_vel: u64,
    pub fn_phys_comp_set_vel_and_ang_vel: u64,
    pub fn_phys_comp_get_ang_vel: u64,
    pub fn_get_ped_event_comp: u64,
    pub fn_ped_event_comp_set_block_non_temp: u64,
    pub fn_ped_event_comp_set_block_override: u64,
    pub fn_ped_is_blocking_non_temp_events: u64,
    pub fn_ped_set_blocking_non_temp_full: u64,
    // Stage 2 `#1310` (`GH #86` Custom 3P Camera director/scope/ATM + pre-collision orbit VT hook &
    // `GH #83` Gym/Workout Phone App synchronous CStatsMgr writers + Event 0x94/0x95 + drain)
    pub cam_dominant_director_ptr: u64,
    pub cam_active_director_count: u64,
    pub cam_dominant_camera_ptr: u64,
    pub cam_flag_cutscene_or_cin: u64,
    pub cam_flag_script_dir_rendering: u64,
    pub cam_flag_native_or_script_fp: u64,
    pub cam_flag_fp_shooter_aim_scope: u64,
    pub cam_flag_tp_follow_dominant: u64,
    pub cam_flag_view_mode_fp: u64,
    pub cam_anim_scene_dir: u64,
    pub g_protag_mgr: u64,
    pub cam_orbit_pos_vt: u64,
    pub cam_dir_fp_scope_off: u64,
    pub pi_lockon_targeting_off: u64,
    pub fn_cam_orbit_pos_update: u64,
    pub fn_stat_sync_set_int: u64,
    pub fn_stat_sync_set_float: u64,
    pub fn_stat_sync_set_u32: u64,
    pub fn_stat_sync_write_raw: u64,
    pub fn_stats_mgr_drain: u64,
    pub fn_stats_fire_fitness_event94: u64,
    pub fn_stats_fire_workout_event95: u64,
    // Schema v64 (`v4.1.0` `#1351`): 1:1 Co-Op combat/vehicle/mission/blip sync + live Hair Color,
    // Gym Cooldown bypass, Saved Vehicle trim/audio, Full Weapon Wipe & Shop Lockdown suppression!
    pub g_active_explosions_lock: u64,
    pub g_active_explosions: u64,
    pub g_mission_flag: u64,
    pub g_scripted_interaction_cooldowns: u64,
    pub g_scripted_interaction_cooldowns_count: u64,
    pub g_interaction_cooldown_clock: u64,
    pub g_script_char_physique: u64,
    pub g_script_domain_mgr_array: u64,
    pub g_disable_shocking_events: u64,
    pub g_suppress_shocking_events_next_frame: u64,
    pub g_suppress_agitation_events_next_frame: u64,
    pub g_shocking_event_range_mult: u64,
    pub fn_is_ped_shooting: u64,
    pub fn_is_ped_aiming: u64,
    pub fn_is_ped_reloading: u64,
    pub fn_is_ped_in_melee_combat: u64,
    pub fn_get_selected_ped_weapon: u64,
    pub fn_get_current_ped_weapon_entity: u64,
    pub fn_task_force_shoot_at_coord_while_aiming: u64,
    pub fn_add_explosion_basic: u64,
    pub fn_add_owned_explosion: u64,
    pub fn_veh_is_siren_on: u64,
    pub fn_veh_set_emergency_siren_state: u64,
    pub fn_veh_start_horn_direct: u64,
    pub fn_veh_stop_horn_direct: u64,
    pub fn_veh_set_lights_direct: u64,
    pub fn_veh_set_fullbeam_direct: u64,
    pub fn_veh_get_roof_state_by_id: u64,
    pub fn_veh_lower_roof_by_id: u64,
    pub fn_veh_raise_roof_by_id: u64,
    pub fn_veh_is_tyre_burst: u64,
    pub fn_veh_set_tyre_burst: u64,
    pub fn_veh_set_tyre_fixed: u64,
    pub fn_veh_get_radio_emitter: u64,
    pub fn_radio_build_tune_request: u64,
    pub fn_veh_radio_emitter_tune: u64,
    pub fn_task_enter_vehicle: u64,
    pub fn_task_leave_vehicle: u64,
    pub fn_task_leave_any_vehicle: u64,
    pub fn_blip_add_for_coords: u64,
    pub fn_blip_create_resource_direct: u64,
    pub fn_blip_destroy_resource_direct: u64,
    pub fn_blip_resolve_ptr: u64,
    pub fn_blip_set_objective_direct: u64,
    pub fn_set_blip_coords: u64,
    pub fn_set_blip_sprite: u64,
    pub fn_blip_add_modifier: u64,
    pub fn_remove_blip: u64,
    pub fn_set_objective_blip_active: u64,
    pub fn_hair_color_presets_lookup: u64,
    pub fn_metaped_item_query_hash_array_tag: u64,
    pub fn_metaped_item_query_single_hash_tag: u64,
    pub fn_resolve_metaped_draw_comp: u64,
    pub fn_hair_color_preset_stream_req: u64,
    pub fn_apply_hair_color_to_draw_comp: u64,
    pub fn_cooldown_mgr_clear_all: u64,
    pub fn_veh_color_comp_set_combo_idx: u64,
    pub fn_veh_audio_get_engine_name_hash: u64,
    pub fn_inv_get_id_from_vehicle: u64,
    /// Resolves linked trunk/overflow inventory ID (`u32`) for a protagonist inventory ID (`0xFFFFFFFF` if none).
    pub fn_inv_get_linked_inv: u64,
    pub fn_inv_item_meta_is_protected_tool: u64,
    pub fn_remove_all_shocking_events: u64,
    pub fn_absolve_ped_from_witnesses: u64,
    /// Dedicated MetaVehicle primary wheel/rim paint swatch category hash (`respray_wheel_rim1_colour`).
    pub veh_paint_cat_wheel: u32,
    /// MetaVehicle secondary/accent wheel/rim paint category hash (`respray_wheel_rim2_colour`).
    pub veh_paint_cat_wheel_rim2: u32,
    /// MetaVehicle tertiary wheel/rim paint category hash (`respray_wheel_rim3_colour`).
    pub veh_paint_cat_wheel_rim3: u32,
    /// Vehicle base material palette store pointer (`bit0` paint/material resolver).
    pub veh_base_palette_store_ptr: u64,
    /// Vehicle diffuse/paint color palette store pointer (`bit0`/`bit3` RGB resolver).
    pub veh_spec_palette_store_ptr: u64,
    /// Vehicle metallic specular/pearlescent color palette store pointer (`bit4` RGB resolver).
    pub veh_metallic_spec_palette_store_ptr: u64,
    /// `CVehicleModComp` direct GPU palette rebake & shader commit (`fn(mc) -> u8`, clears `[mc+0x4e9] & 0x60`).
    pub fn_veh_mod_comp_flush_color_state: u64,
    /// `CInventorySlotDef` chain resolver (enumerates all cash leaf hashes per SlotDef).
    pub fn_inv_lookup_slot_chain: u64,
    /// Initializes a `bit0` (`0x5fb63802`) MetaVehicle mod-item color/material attribute query.
    pub fn_veh_mod_item_init_bit0_query: u64,
    /// Resolves a MetaVehicle mod-item attribute (`bit0`/`bit3`) from a `CShopVehicleModItem*`.
    pub fn_veh_mod_item_resolve_attr: u64,
    /// Global count of active detonable player projectiles (read by `CPlayerPromptDetonate`).
    pub g_proj_detonable_count: u64,
    /// `CProjectile::UpdateSafeZoneDetonateState(CProjectile*, u32) -> u8` (disables/auto-deletes C4 in safe zones).
    pub fn_proj_safezone_update: u64,
    /// `HasDetonableProjectile(CPed*) -> u8` (checks whether ped has an active detonable projectile).
    pub fn_proj_has_detonable: u64,
    /// Global input-hash-to-`CControl` ActionId table (`0x0ab77b90`).
    pub g_input_action_map: u64,
    /// Resolves an input hash (e.g. `0xf2b5002a` `INPUT_DETONATE`) to its 3-byte `CControl` ActionId.
    pub fn_lookup_input_action_id: u64,
    /// Render-thread 2D UI draw-list executor (`void(const UiDrawFilter*)`).
    pub fn_ui_exec_draw_list: u64,
    /// Topmost system/loading/warning dialog filter predicate passed to `fn_ui_exec_draw_list`.
    pub fn_ui_filter_system: u64,
    /// Additional SwissTable cooldown clear helpers (`0x02b2a620`, `0x02b2a970`, `0x02b2aa80`, `0x02b2ab90`).
    pub fn_cooldown_mgr_clear_1: u64,
    pub fn_cooldown_mgr_clear_2: u64,
    pub fn_cooldown_mgr_clear_3: u64,
    pub fn_cooldown_mgr_clear_4: u64,
    /// Global cooldown manager active counter (`0x0a922ebc`).
    pub g_cooldown_mgr_counter: u64,
    /// Vehicle homing lock-on / targeting component ECS getter (`u64(u32 ent_id)`).
    pub fn_get_veh_lockon_comp: u64,
    /// Inline crime report tunables struct (`+0x10 DropOldCrimesDelay`, `+0x1C MinReportDelay`, `+0x20 MaxReportDelay`).
    pub g_crime_report_tunables: u64,
    /// Zero-TLS physics handle -> `CEntity*` resolver (`u64(u32 ph_handle)`).
    pub fn_get_entity_from_ph_handle: u64,
    // --- Story Mode Co-Op (`v4.3.0`) verified engine RVAs ---
    /// Primary UI feed manager global pointer slot (`CUIFeedManager*`).
    pub g_ui_feed_mgr: u64,
    /// Secondary UI feed manager alias pointer slot.
    pub g_ui_feed_mgr_alias: u64,
    /// UI feed manager getter (`u64()`).
    pub fn_get_uifeed_mgr: u64,
    /// UI feed message base header initializer (`void(void* buf, u32 channel)`).
    pub fn_uifeed_msg_base_init: u64,
    /// UI feed subtitle message constructor (`void(void* buf)`).
    pub fn_uifeed_subtitle_ctor: u64,
    /// Script-thread-free Channel-4 objective text poster (`u32(u64 mgr, const void* msg)`).
    pub fn_uifeed_post_objective: u64,
    /// Script-thread-free Channel-12 subtitle text poster (`u32(u64 mgr, const void* msg)`).
    pub fn_uifeed_post_subtitle: u64,
    /// Clears active messages on a UI feed channel (`void(u64 mgr, u32 channel)`).
    pub fn_uifeed_clear_channel: u64,
    /// Objective message primary vtable RVA.
    pub vtbl_uifeed_obj_a: u64,
    /// Objective message secondary vtable RVA.
    pub vtbl_uifeed_obj_b: u64,
    /// Subtitle message vtable RVA.
    pub vtbl_uifeed_sub: u64,
    /// Global blip manager pointer slot (`fwuiBlipManager*`).
    pub g_blip_mgr: u64,
    /// Global blip manager getter (`u64()`).
    pub fn_get_blip_mgr: u64,
    /// Script-thread-free blip creator (`u64(u64 mgr, u32 style_hash, u64* loc_ptr_io)`).
    pub fn_blip_create_inner: u64,
    /// Script-thread-free blip destructor by handle (`u8(u64 mgr, i32 handle)`).
    pub fn_blip_destroy_by_handle: u64,
    /// Sets custom UTF-8 name label on a blip handle (`void(i32 handle, const char* name)`).
    pub fn_blip_set_name: u64,
    /// Constructs a 16-byte native blip-name holder from a UTF-8 C-string (`*mut u8(*mut u8, *const u8, u8)`).
    pub fn_blip_name_holder_ctor: u64,
    /// Applies a constructed blip-name holder directly onto `fwuiBlip*` (`void(u64 blip, *const u8 holder)`).
    pub fn_blip_set_name_inner: u64,
    /// Destroys a 16-byte native blip-name holder (`void(*mut u8 holder)`).
    pub fn_blip_name_holder_dtor: u64,
    /// Sets area-radius extent on a radius blip location object (`void(u64 loc, f32 radius)`).
    pub fn_blip_set_radius: u64,
    /// Point blip location vtable RVA (`0x20` bytes).
    pub vtbl_blip_loc_point: u64,
    /// Area/radius blip location vtable RVA (`0x50` bytes).
    pub vtbl_blip_loc_radius: u64,
    /// Sorted `BlipStyleStore` array data pointer slot (`*const u8`, stride `0x28`, `[+0x00] = u32 hash`).
    pub g_blip_style_store_data: u64,
    /// Sorted `BlipStyleStore` entry count slot (`u16`).
    pub g_blip_style_store_count: u64,
    /// Global default entity blip style hash slot (`u32`).
    pub g_blip_default_entity_style: u64,
    /// Binary search over `BlipStyleStore` (`u64(u64 store_ptr, u16 count, u32 style_hash)`).
    pub fn_blip_style_bsearch: u64,
    /// Dedicated bottom-center mission objective UI manager pointer slot.
    pub g_mission_objective_mgr: u64,
    /// Copies primary UTF-8 mission objective string into bottom-center objective manager (`void(u64 mgr, *const u8)`).
    pub fn_objective_set_text: u64,
    /// Activates bottom-center mission objective visibility (`void(u64 mgr, i32 duration_ms)`, `-1` = permanent).
    pub fn_objective_show: u64,
    /// Clears bottom-center mission objective text & visibility (`void(u64 mgr)`).
    pub fn_objective_clear: u64,
    /// Dedicated bottom-center spoken dialogue subtitle UI manager pointer slot (3 slots at `+0x30 + i*0x18`).
    pub g_subtitle_ui_mgr: u64,
    /// Lock-free MPMC spoken subtitle poster (`u32(u64 mgr, u32 duration_ms, *const u8 text)` -> handle).
    pub fn_subtitle_post_plain: u64,
    /// Lock-free MPMC spoken subtitle remover (`void(u64 mgr, *mut u32 handle_inout)`).
    pub fn_subtitle_remove_handle: u64,
    /// Script-thread-free interior proxy pin/unpin (`void(u64 proxy, u32 state, u32 reason, u8 flag)`).
    pub fn_interior_proxy_set_required_state: u64,
    /// Resolves a door/object handle to its `CObject*` entity pointer (`u64(u32 handle)`).
    pub fn_resolve_object_handle: u64,
    /// Initializes `CEntityDamageInfo` with attacker, timestamp, and weapon descriptor.
    pub fn_entity_dmg_info_init: u64,
    /// Applies attributed entity damage (`void(u64 victim, u32 flags, void* dmg_info)`).
    pub fn_entity_apply_damage: u64,
    /// Destroys a stack-allocated `CEntityDamageInfo` (`void(void* dmg_info)`).
    pub fn_entity_dmg_info_dtor: u64,
    /// Default timestamp/parameter global passed to `CEntityDamageInfo::Init`.
    pub g_dmg_default_param: u64,
    /// Camera screen fade alpha (`f32`, `0.0` clear .. `1.0` black).
    pub g_cam_fade_alpha: u64,
    /// Camera screen fade flags (`u8`: bit0=IsFading, bit1=IsFadedOut, bit2=FadeInDir).
    pub g_cam_fade_flags: u64,
    /// Active camera fade priority (`i32`).
    pub g_cam_fade_priority: u64,
    /// Thread-safe, script-thread-free screen fade requester.
    pub fn_cam_request_fade: u64,
    /// Returns non-zero when screen is fully faded out.
    pub fn_is_screen_faded_out: u64,
    /// Returns non-zero when screen is actively fading.
    pub fn_is_screen_fading: u64,
    /// Returns non-zero when screen is fading IN (bit 2 = FadeInDir).
    pub fn_is_screen_fading_in: u64,
    /// Returns non-zero when screen is fading OUT (bit 2 ^ 1).
    pub fn_is_screen_fading_out: u64,
    /// Global random-event active flag (`u8`).
    pub g_random_event_flag: u64,
    /// Clean 5-byte `CALL rel32` callsite inside the mission-flag native wrapper.
    pub rva_set_mission_flag_call_site: u64,
    /// Inner `SET_MISSION_FLAG(u8 active)` target called from `rva_set_mission_flag_call_site`.
    pub fn_set_mission_flag_inner: u64,
    /// `CPedTaskSummaryComp` ECS component getter (`u64(u32 ent_id)`).
    pub fn_get_ped_task_summary_comp: u64,
    /// O(1) active-task lookup (`i32(u64 active_task_table, u32 task_type_id) != -1`).
    pub fn_task_summary_find_task: u64,
    /// Global byte non-zero while a scripted protagonist swap is in flight.
    pub g_is_changing_player_ped: u64,
    /// `fwAnimScene` spinlock bucket array (stride `40`, indexed by `[scene+0xe24]`).
    pub g_anim_scene_spinlock_arr: u64,
    /// Acquires an engine spinlock (`void(u64 lock_ptr)`).
    pub fn_spinlock_acquire: u64,
    /// Releases an engine spinlock (`void(u64 lock_ptr)`).
    pub fn_spinlock_release: u64,
    /// Active 2D loading-screen context counter (`u32`, non-zero while loading screens active).
    pub g_loading_screen_ctx: u64,
    /// Active 2D loading-screen render flag (`u8`, bit 0 set while loading artwork renders).
    pub g_loading_screen_active: u64,
    /// Camera letterbox active request counter (`u16`).
    pub g_cam_letterbox_req_count: u64,
    /// Camera letterbox visual blend factor (`f32`, `0.0` normal .. `1.0` full black bars).
    pub g_cam_letterbox_blend: u64,
    /// Camera letterbox HUD occlusion blend factor (`f32`).
    pub g_cam_letterbox_hud_blend: u64,
    /// UI HUD letterbox occlusion manager pointer slot (`*(ptr) + 0x29` bit 0).
    pub g_ui_hud_letterbox_mgr: u64,
    /// Script camera director singleton pointer slot (`camScriptDirector*`).
    pub g_cam_script_director: u64,
    /// Immediately stops script camera director rendering (`void(u64 script_dir, u32 a2, u32 a3)`).
    pub fn_cam_script_dir_stop_now: u64,
    /// Destroys all active script cameras on `camScriptDirector` (`void(u64 script_dir, u8 a2)`).
    pub fn_cam_script_dir_destroy_all: u64,
    /// `CGameModeMgr*` singleton pointer slot (`+0x50` return URL `atString`, `+0x74` `m_state` where `3` = exiting).
    pub g_game_mode_mgr: u64,
    /// Engine-native `CGameModeMgr::MarkGameModeForExit` (`void()`, transitions cleanly via `m_returnUrl`).
    pub fn_mark_game_mode_for_exit: u64,
    /// Engine-native `CGameModeMgr::LaunchGameMode` (`u8(u32 mode_key)`, `0x1de05eb0` = Free Roam session without NEWGAME).
    pub fn_launch_game_mode: u64,
    /// Dynamic MetaVehicle mod category label -> hash pairs loaded from `veh_mod_categories`.
    pub veh_mod_categories: Vec<(String, u32)>,
    // Optional built-in cheat vehicle hashes loaded from `rvas.json`
    pub builtin_vehicles: Vec<CheatVehicleEntry>,
    /// Generic `fnv1a_64(key) -> u64` RVA map (zero key strings in runtime heap RAM!).
    pub raw_rvas: std::collections::HashMap<u64, u64>,
}

/// Compile-time zero-string packed & SplitMix64-masked RVA table generated by `build.rs`.
#[allow(dead_code)]
mod embedded_rvas_gen {
    include!(concat!(env!("OUT_DIR"), "/embedded_rvas_gen.rs"));
}

/// 64-bit FNV-1a key hash (mirrors `build.rs::fnv1a_64`, folded strictly at compile time!).
pub const fn fnv1a_64(s: &str) -> u64 {
    let bytes = s.as_bytes();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    while i < bytes.len() {
        h ^= bytes[i] as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    h
}

/// Per-entry SplitMix64 rolling mixer (mirrors `build.rs::rva_mix64`).
pub const fn rva_mix64(idx: u64, key_hash: u64) -> u64 {
    let mut z = key_hash
        .wrapping_add(idx.wrapping_mul(0x9E37_79B9_7F4A_7C15))
        .wrapping_add(0xD1B5_4A32_D192_ED03);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub(crate) const fn unmask_rva_u64(masked: u64, idx: u64, key_hash: u64) -> u64 {
    let rot = ((idx % 53) + 7) as u32;
    (masked ^ rva_mix64(idx, key_hash)).rotate_right(rot)
}

pub(crate) const fn unmask_rva_u32(masked: u32, idx: u64, key_hash: u64) -> u32 {
    let rot = ((idx % 25) + 5) as u32;
    (masked ^ (rva_mix64(idx, key_hash) as u32)).rotate_right(rot)
}

/// Returns `true` when compiled-in zero-string packed default RVAs are embedded in this binary.
pub fn has_embedded_rvas() -> bool {
    embedded_rvas_gen::HAS_EMBEDDED_RVAS && !embedded_rvas_gen::EMBEDDED_RVA_PAIRS.is_empty()
}

fn decode_embedded_rvas_map() -> std::collections::HashMap<u64, u64> {
    let pairs = embedded_rvas_gen::EMBEDDED_RVA_PAIRS;
    let mut map = std::collections::HashMap::with_capacity(pairs.len());
    for (idx, &(kh, masked)) in pairs.iter().enumerate() {
        let val = unmask_rva_u64(masked, idx as u64, kh);
        if val != 0 {
            map.insert(kh, val);
        }
    }
    map
}

fn decode_embedded_veh_mod_categories() -> Vec<(String, u32)> {
    let rows = embedded_rvas_gen::EMBEDDED_VEH_MOD_CATS;
    let mut out = Vec::with_capacity(rows.len());
    for (idx, &(label, masked)) in rows.iter().enumerate() {
        let h = unmask_rva_u32(masked, idx as u64, fnv1a_64(label));
        if h != 0 {
            out.push((label.to_owned(), h));
        }
    }
    out
}

fn decode_embedded_builtin_vehicles() -> Vec<CheatVehicleEntry> {
    let rows = embedded_rvas_gen::EMBEDDED_BUILTIN_VEHS;
    let mut out = Vec::with_capacity(rows.len());
    for (idx, &(raw_name, category, masked)) in rows.iter().enumerate() {
        let hash64 = unmask_rva_u64(masked, idx as u64, fnv1a_64(raw_name));
        if hash64 != 0 {
            let db_name = crate::names::lookup_vehicle(hash64);
            let name = if raw_name.contains("[0x") || raw_name.eq_ignore_ascii_case("vehicle") {
                db_name.clone().unwrap_or_else(|| raw_name.to_owned())
            } else {
                raw_name.to_owned()
            };
            let has_display_name = !name.contains("[0x") && !name.eq_ignore_ascii_case("vehicle");
            let model_name = db_name.unwrap_or_default();
            out.push(CheatVehicleEntry {
                name,
                model_name,
                category: category.to_owned(),
                has_display_name,
                hash64,
            });
        }
    }
    out
}

impl RvaTable {
    /// Parses an isolated `RvaTable` strictly from a single JSON string (no embedded fallback).
    pub fn load_from_json_str(text: &str) -> Self {
        let raw = parse_all_json_hex_pairs(text);
        Self::from_merged_map("inline".to_owned(), raw, Some(text), false)
    }

    pub fn load(stuff_dir: &Path) -> Self {
        let _ = crate::names::reload(stuff_dir);
        let has_emb = has_embedded_rvas();
        let mut candidates: Vec<std::path::PathBuf> = vec![stuff_dir.join("rvas.json")];
        if let Some(parent) = stuff_dir.parent() {
            candidates.push(parent.join("rvas.json"));
            candidates.push(parent.join("config").join("rvas.json"));
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(exe_dir) = exe.parent()
        {
            candidates.push(exe_dir.join("menyooStuff").join("rvas.json"));
            candidates.push(exe_dir.join("config").join("rvas.json"));
            candidates.push(exe_dir.join("rvas.json"));
        }
        const MAIN_TICK_HASH: u64 = fnv1a_64("main_tick_callsite");
        let mut best_empty: Option<(std::path::PathBuf, String, std::collections::HashMap<u64, u64>)> = None;
        let mut chosen: Option<(std::path::PathBuf, String, std::collections::HashMap<u64, u64>)> = None;
        for cand in candidates {
            if let Ok(text) = std::fs::read_to_string(&cand) {
                let parsed = parse_all_json_hex_pairs(&text);
                if parsed.get(&MAIN_TICK_HASH).copied().unwrap_or(0) != 0 {
                    chosen = Some((cand, text, parsed));
                    break;
                } else if best_empty.is_none() {
                    best_empty = Some((cand, text, parsed));
                }
            }
        }
        let disk_pick = chosen.or(best_empty);
        if !has_emb && disk_pick.is_none() {
            return Self::default();
        }
        let mut merged_raw = if has_emb {
            decode_embedded_rvas_map()
        } else {
            std::collections::HashMap::with_capacity(512)
        };
        let mut disk_overlaid = 0usize;
        if let Some((_, _, ref disk_map)) = disk_pick {
            for (&kh, &v) in disk_map {
                if v != 0 {
                    merged_raw.insert(kh, v);
                    disk_overlaid += 1;
                }
            }
        }
        let source_label = match (has_emb, &disk_pick) {
            (true, Some((p, _, _))) if disk_overlaid > 0 => format!(
                "<embedded> + {}",
                p.file_name()
                    .map_or_else(|| "rvas.json".into(), |f| f.to_string_lossy().into_owned())
            ),
            (true, _) => "<embedded>".to_owned(),
            (false, Some((p, _, _))) => p
                .file_name()
                .map_or_else(|| "rvas.json".into(), |f| f.to_string_lossy().into_owned()),
            (false, None) => String::new(),
        };
        Self::from_merged_map(
            source_label,
            merged_raw,
            disk_pick.as_ref().map(|(_, s, _)| s.as_str()),
            has_emb,
        )
    }

    fn from_merged_map(
        source_label: String,
        raw_rvas: std::collections::HashMap<u64, u64>,
        disk_text: Option<&str>,
        use_embedded_extras: bool,
    ) -> Self {
        let mut t = Self {
            loaded: true,
            source_label,
            raw_rvas,
            ..Self::default()
        };
        // Zero-string O(1) lookup: every `$key` literal is FNV-1a hashed at compile time!
        macro_rules! rva_hex {
            ($key:literal) => {{
                const H: u64 = fnv1a_64($key);
                t.raw_rvas.get(&H).copied()
            }};
        }
        t.local_player_ped = rva_hex!("local_player_ped").unwrap_or(0);
        t.current_vehicle = rva_hex!("current_vehicle").unwrap_or(0);
        t.cam_mat_base = rva_hex!("cam_mat_base").unwrap_or(0);
        t.ped_pool = rva_hex!("ped_pool").unwrap_or(0);
        t.vehicle_pool = rva_hex!("vehicle_pool").unwrap_or(0);
        t.object_pool = rva_hex!("object_pool").unwrap_or(0);
        t.net_player_pool = rva_hex!("net_player_pool").unwrap_or(0);
        t.weather_struct = rva_hex!("weather_struct").unwrap_or(0);
        t.world_gravity_scale = rva_hex!("world_gravity_scale").unwrap_or(0);
        t.clock_datetime = rva_hex!("clock_datetime").unwrap_or(0);
        t.clock_pause_flag = rva_hex!("clock_pause_flag").unwrap_or(0);
        t.clock_ms_per_minute = rva_hex!("clock_ms_per_minute").unwrap_or(0);
        t.cheat_table = rva_hex!("cheat_table").unwrap_or(0);
        t.cheat_vehicle_handle = rva_hex!("cheat_vehicle_handle").unwrap_or(0);
        t.cheat_flags_base = rva_hex!("cheat_flags_base").unwrap_or(0);
        t.par_player_tunables_desc = rva_hex!("par_player_tunables_desc").unwrap_or(0);
        t.par_cam_debug_director_desc =
            rva_hex!("par_cam_debug_director_desc").unwrap_or(0);

        t.model_info_bitset = rva_hex!("model_info_bitset").unwrap_or(0);
        t.model_info_array = rva_hex!("model_info_array").unwrap_or(0);
        t.model_info_stride = rva_hex!("model_info_stride").unwrap_or(0);
        t.model_info_buckets = rva_hex!("model_info_buckets").unwrap_or(0);
        t.model_info_bucket_count = rva_hex!("model_info_bucket_count").unwrap_or(0);
        t.ped_density_mult_1 = rva_hex!("ped_density_mult_1").unwrap_or(0);
        t.ped_density_mult_2 = rva_hex!("ped_density_mult_2").unwrap_or(0);
        t.ped_density_mult_3 = rva_hex!("ped_density_mult_3").unwrap_or(0);
        t.ped_density_mult_4 = rva_hex!("ped_density_mult_4").unwrap_or(0);
        t.ped_density_mult_5 = rva_hex!("ped_density_mult_5").unwrap_or(0);
        t.ped_density_mult_6 = rva_hex!("ped_density_mult_6").unwrap_or(0);
        t.veh_density_mult_1 = rva_hex!("veh_density_mult_1").unwrap_or(0);
        t.veh_density_mult_2 = rva_hex!("veh_density_mult_2").unwrap_or(0);
        t.body_morph_table = rva_hex!("body_morph_table").unwrap_or(0);
        t.body_morph_count = rva_hex!("body_morph_count").unwrap_or(0);
        t.body_morph_axis_ids = rva_hex!("body_morph_axis_ids").unwrap_or(0);
        t.expr_slot_idx_global = rva_hex!("expr_slot_idx_global").unwrap_or(0);

        t.waypoint_active = rva_hex!("waypoint_active").unwrap_or(0);
        t.waypoint_pos = rva_hex!("waypoint_pos").unwrap_or(0);
        t.gps_waypoint_active = rva_hex!("gps_waypoint_active").unwrap_or(0);
        t.gps_waypoint_pos = rva_hex!("gps_waypoint_pos").unwrap_or(0);
        t.item_info_table = rva_hex!("item_info_table").unwrap_or(0);
        t.weapon_info_table = rva_hex!("weapon_info_table").unwrap_or(0);
        t.item_info_base = rva_hex!("item_info_base").unwrap_or(0);
        t.inv_item_db = rva_hex!("inv_item_db").unwrap_or(0);
        t.inv_catalog_db = rva_hex!("inv_catalog_db").unwrap_or(0);
        t.inv_catalog_price_db = rva_hex!("inv_catalog_price_db").unwrap_or(0);
        t.loadout_table_ptr = rva_hex!("loadout_table_ptr").unwrap_or(0);
        t.loadout_table_count = rva_hex!("loadout_table_count").unwrap_or(0);
        t.inv_add_item_req_vtable = rva_hex!("inv_add_item_req_vtable").unwrap_or(0);
        t.add_item_reason = rva_hex!("add_item_reason").unwrap_or(0) as u32;
        t.give_loadout_reason = rva_hex!("give_loadout_reason").unwrap_or(0) as u32;
        t.weapon_add_reason = rva_hex!("weapon_add_reason").unwrap_or(0) as u32;
        t.default_slot_hash = rva_hex!("default_slot_hash").unwrap_or(0) as u32;
        t.weapon_category_hash = rva_hex!("weapon_category_hash").unwrap_or(0) as u32;
        t.weapon_category_hash2 = rva_hex!("weapon_category_hash2").unwrap_or(0) as u32;
        t.currency_cash_hash = rva_hex!("currency_cash_hash").unwrap_or(0) as u32;
        t.cash_wallet_slot = rva_hex!("cash_wallet_slot").unwrap_or(0) as u32;
        t.cash_bank_slot = rva_hex!("cash_bank_slot").unwrap_or(0) as u32;
        t.cash_pocket_slot = rva_hex!("cash_pocket_slot").unwrap_or(0) as u32;
        t.inv_system_mgr = rva_hex!("inv_system_mgr").unwrap_or(0);
        t.remove_weapon_reason = rva_hex!("remove_weapon_reason").unwrap_or(0) as u32;
        t.wep_degradation_comp_hash =
            rva_hex!("wep_degradation_comp_hash").unwrap_or(0) as u32;
        t.wep_flashlight_comp_hash =
            rva_hex!("wep_flashlight_comp_hash").unwrap_or(0) as u32;
        t.wep_comp_pool = rva_hex!("wep_comp_pool").unwrap_or(0);
        t.wep_deg_vtable = rva_hex!("wep_deg_vtable").unwrap_or(0);
        t.rel_group_player = rva_hex!("rel_group_player").unwrap_or(0) as u32;
        t.rel_group_companion = rva_hex!("rel_group_companion").unwrap_or(0) as u32;
        t.rel_group_hates_player =
            rva_hex!("rel_group_hates_player").unwrap_or(0) as u32;
        t.rel_group_cop = rva_hex!("rel_group_cop").unwrap_or(0) as u32;
        t.max_wanted_level = rva_hex!("max_wanted_level").unwrap_or(0);
        t.cam_fov_deg = rva_hex!("cam_fov_deg").unwrap_or(0);
        t.cam_director_ptr = rva_hex!("cam_director_ptr").unwrap_or(0);
        t.cam_manager_ptr = rva_hex!("cam_manager_ptr").unwrap_or(0);
        t.cam_render_frames = rva_hex!("cam_render_frames").unwrap_or(0);
        t.weather_intensity_global = rva_hex!("weather_intensity_global").unwrap_or(0);
        t.wind_scale_global = rva_hex!("wind_scale_global").unwrap_or(0);
        t.thermal_fx_flag = rva_hex!("thermal_fx_flag").unwrap_or(0);
        t.nightvision_fx_flag = rva_hex!("nightvision_fx_flag").unwrap_or(0);
        t.weapon_comp_info_table = rva_hex!("weapon_comp_info_table").unwrap_or(0);
        t.meta_ped_outfit_store = rva_hex!("meta_ped_outfit_store").unwrap_or(0);

        t.entity_draw_handler = rva_hex!("entity_draw_handler").unwrap_or(0x28);
        t.entity_type = rva_hex!("entity_type").unwrap_or(0x30);
        t.entity_ph_inst = rva_hex!("entity_ph_inst").unwrap_or(0x38);
        t.ped_right_vec = rva_hex!("ped_right_vec").unwrap_or(0x40);
        t.ped_forward_vec = rva_hex!("ped_forward_vec").unwrap_or(0x50);
        t.ped_up_vec = rva_hex!("ped_up_vec").unwrap_or(0x60);
        t.ped_pos_packed = rva_hex!("ped_pos_packed").unwrap_or(0x70);
        t.ped_entity_id = rva_hex!("ped_entity_id").unwrap_or(0x9c);
        t.entity_flags = rva_hex!("entity_flags").unwrap_or(0xb0);
        t.pool_storage = rva_hex!("pool_storage").unwrap_or(0x00);
        t.pool_elem_size = rva_hex!("pool_elem_size").unwrap_or(0x08);
        t.pool_max_count = rva_hex!("pool_max_count").unwrap_or(0x0c);
        t.pool_active_count = rva_hex!("pool_active_count").unwrap_or(0x10);
        t.pool_flags = rva_hex!("pool_flags").unwrap_or(0x28);
        t.clock_hour = rva_hex!("clock_hour").unwrap_or(0x10);
        t.clock_minute = rva_hex!("clock_minute").unwrap_or(0x14);
        t.clock_second = rva_hex!("clock_second").unwrap_or(0x18);
        t.weather_prev_type = rva_hex!("weather_prev_type").unwrap_or(0x310);
        t.weather_next_type = rva_hex!("weather_next_type").unwrap_or(0x314);
        t.weather_interp = rva_hex!("weather_interp").unwrap_or(0x318);
        t.weather_force_lock = rva_hex!("weather_force_lock").unwrap_or(0x350);
        t.weather_cycle_idx = rva_hex!("weather_cycle_idx").unwrap_or(0x37c);
        t.weather_types_ptr_off = rva_hex!("weather_types_ptr_off").unwrap_or(0x38);
        t.wanted_level_off = rva_hex!("wanted_level_off").unwrap_or(0x5f2c);
        t.wanted_recog_level_off = rva_hex!("wanted_recog_level_off").unwrap_or(0x5f84);
        t.wanted_recognized_flag_off = rva_hex!("wanted_recognized_flag_off").unwrap_or(0x5ec1);
        t.wanted_witness_count_off = rva_hex!("wanted_witness_count_off").unwrap_or(0x5f8c);
        t.wanted_incident_recog_off = rva_hex!("wanted_incident_recog_off").unwrap_or(0xb268);
        t.veh_shader_rgb = rva_hex!("veh_shader_rgb").unwrap_or(0x154);
        t.veh_shader_rgb2 = rva_hex!("veh_shader_rgb2").unwrap_or(0x134);
        t.veh_shader_neon_rgb = rva_hex!("veh_shader_neon_rgb").unwrap_or(0x124);
        t.veh_mod_comp_off = rva_hex!("veh_mod_comp_off").unwrap_or(0xcc8);
        t.player_info_flags = rva_hex!("player_info_flags").unwrap_or(0x10);
        t.player_info_reset_flags = rva_hex!("player_info_reset_flags").unwrap_or(0x14);
        t.model_info_type_byte = rva_hex!("model_info_type_byte").unwrap_or(0x99);
        t.model_info_veh_type = rva_hex!("model_info_veh_type").unwrap_or(0x1dc);

        t.ped_config_flags_base = rva_hex!("ped_config_flags_base").unwrap_or(0x10);
        t.ped_config_flags_override =
            rva_hex!("ped_config_flags_override").unwrap_or(0x9c);
        t.ped_damage_mult_off = rva_hex!("ped_damage_mult_off").unwrap_or(0xcb8);
        t.ped_veh_damage_mult_off =
            rva_hex!("ped_veh_damage_mult_off").unwrap_or(0xcb4);
        t.wep_mgr_active_slot = rva_hex!("wep_mgr_active_slot").unwrap_or(0x1410);
        t.wep_mgr_array = rva_hex!("wep_mgr_array").unwrap_or(0x1488);
        t.wep_mgr_count = rva_hex!("wep_mgr_count").unwrap_or(0x1490);
        t.wep_clip_ammo = rva_hex!("wep_clip_ammo").unwrap_or(0x14);
        t.wep_max_clip = rva_hex!("wep_max_clip").unwrap_or(0x11a0);
        t.wep_inf_ammo_byte = rva_hex!("wep_inf_ammo_byte").unwrap_or(0x11ca);
        t.item_info_hash = rva_hex!("item_info_hash").unwrap_or(0x20);
        t.item_info_wep_ptr = rva_hex!("item_info_wep_ptr").unwrap_or(0x28);

        t.main_tick_callsite = rva_hex!("main_tick_callsite").unwrap_or(0);
        t.main_tick_orig_target = rva_hex!("main_tick_orig_target").unwrap_or(0);
        t.cam_update_callsite = rva_hex!("cam_update_callsite").unwrap_or(0);
        t.cam_update_orig_target = rva_hex!("cam_update_orig_target").unwrap_or(0);
        t.skin_mtx_callsite = rva_hex!("skin_mtx_callsite").unwrap_or(0);
        t.skin_mtx_orig_target = rva_hex!("skin_mtx_orig_target").unwrap_or(0);
        t.skin_mtx_lod_callsite_1 = rva_hex!("skin_mtx_lod_callsite_1").unwrap_or(0);
        t.skin_mtx_lod_callsite_2 = rva_hex!("skin_mtx_lod_callsite_2").unwrap_or(0);
        t.skin_mtx_lod_orig_target =
            rva_hex!("skin_mtx_lod_orig_target").unwrap_or(0);
        t.skin_mtx_mp_callsite_1 = rva_hex!("skin_mtx_mp_callsite_1").unwrap_or(0);
        t.skin_mtx_mp_callsite_2 = rva_hex!("skin_mtx_mp_callsite_2").unwrap_or(0);
        t.skin_mtx_mp_callsite_3 = rva_hex!("skin_mtx_mp_callsite_3").unwrap_or(0);
        t.skin_mtx_mp_callsite_4 = rva_hex!("skin_mtx_mp_callsite_4").unwrap_or(0);
        t.skin_mtx_mp_callsite_5 = rva_hex!("skin_mtx_mp_callsite_5").unwrap_or(0);
        t.skin_mtx_mp_orig_target = rva_hex!("skin_mtx_mp_orig_target").unwrap_or(0);
        t.skin_mtx_ped_callsite = rva_hex!("skin_mtx_ped_callsite").unwrap_or(0);
        t.skin_mtx_ped_orig_target =
            rva_hex!("skin_mtx_ped_orig_target").unwrap_or(0);

        t.fn_get_model_id_from_hash64 =
            rva_hex!("get_model_id_from_hash64").unwrap_or(0);
        t.fn_spawn_cheat_vehicle = rva_hex!("spawn_cheat_vehicle").unwrap_or(0);
        t.fn_replenish_and_repair = rva_hex!("cheat_replenish_and_repair").unwrap_or(0);
        t.fn_ped_replenish_silent = rva_hex!("ped_replenish_silent").unwrap_or(0);
        t.fn_ped_replenish_armor = rva_hex!("ped_replenish_armor").unwrap_or(0);
        t.fn_vehicle_repair_silent = rva_hex!("vehicle_repair_silent").unwrap_or(0);
        t.fn_set_entity_damage_proof = rva_hex!("set_entity_damage_proof").unwrap_or(0);
        t.fn_get_damage_proof_comp = rva_hex!("get_damage_proof_comp").unwrap_or(0);
        t.fn_get_or_create_damage_proof_comp =
            rva_hex!("get_or_create_damage_proof_comp").unwrap_or(0);
        t.fn_set_damage_proof_comp_flag =
            rva_hex!("set_damage_proof_comp_flag").unwrap_or(0);
        t.fn_get_player_info = rva_hex!("get_player_info").unwrap_or(0);
        t.fn_phys_freeze = rva_hex!("phys_freeze").unwrap_or(0);
        t.fn_phys_unfreeze = rva_hex!("phys_unfreeze").unwrap_or(0);
        t.fn_update_entity_world = rva_hex!("update_entity_world").unwrap_or(0);
        t.fn_get_phys_sync_comp = rva_hex!("get_phys_sync_comp").unwrap_or(0);
        t.fn_commit_phys_sync = rva_hex!("commit_phys_sync").unwrap_or(0);
        t.fn_ped_teleport = rva_hex!("ped_teleport").unwrap_or(0);
        t.fn_set_entity_velocity = rva_hex!("set_entity_velocity").unwrap_or(0);
        t.fn_get_ped_ragdoll_comp = rva_hex!("get_ped_ragdoll_comp").unwrap_or(0);
        t.fn_get_veh_shader_effect = rva_hex!("get_veh_shader_effect").unwrap_or(0);
        t.fn_get_wanted_comp_ex = rva_hex!("get_wanted_comp_ex").unwrap_or(0);
        t.fn_wanted_clear_recognition = rva_hex!("wanted_clear_recognition").unwrap_or(0);
        t.fn_get_active_wanted_incident = rva_hex!("get_active_wanted_incident").unwrap_or(0);
        t.fn_get_ped_net_player = rva_hex!("get_ped_net_player").unwrap_or(0);
        t.fn_get_entity_from_handle = rva_hex!("get_entity_from_handle").unwrap_or(0);
        t.fn_commit_veh_color = rva_hex!("commit_veh_color").unwrap_or(0);
        t.fn_cheat_wanted_up = rva_hex!("cheat_wanted_up").unwrap_or(0);
        t.fn_cheat_wanted_down = rva_hex!("cheat_wanted_down").unwrap_or(0);
        t.fn_cheat_cycle_weather = rva_hex!("cheat_cycle_weather").unwrap_or(0);
        t.fn_force_weather = rva_hex!("force_weather").unwrap_or(0);
        t.fn_cycle_weather = rva_hex!("cycle_weather").unwrap_or(0);
        t.fn_set_wanted_level = rva_hex!("set_wanted_level").unwrap_or(0);
        t.fn_clock_set_time = rva_hex!("clock_set_time").unwrap_or(0);
        t.fn_clock_set_ms_per_minute =
            rva_hex!("clock_set_ms_per_minute").unwrap_or(0);
        t.fn_show_cheat_feed = rva_hex!("cheat_show_feed").unwrap_or(0);
        t.fn_par_register_structure = rva_hex!("par_register_structure").unwrap_or(0);

        t.fn_set_entity_alpha = rva_hex!("set_entity_alpha").unwrap_or(0);
        t.fn_reset_entity_alpha = rva_hex!("reset_entity_alpha").unwrap_or(0);
        t.fn_get_ped_config_flags_comp =
            rva_hex!("get_ped_config_flags_comp").unwrap_or(0);
        t.fn_get_ped_damage_comp = rva_hex!("get_ped_damage_comp").unwrap_or(0);
        t.fn_get_net_player = rva_hex!("get_net_player").unwrap_or(0);
        t.fn_set_police_ignore_player =
            rva_hex!("set_police_ignore_player").unwrap_or(0);
        t.fn_set_everyone_ignore_player =
            rva_hex!("set_everyone_ignore_player").unwrap_or(0);
        t.fn_set_everyone_ignore_ped = rva_hex!("set_everyone_ignore_ped")
            .or_else(|| rva_hex!("fn_set_everyone_ignore_ped"))
            .unwrap_or(0);
        t.fn_set_everyone_ignore_wanted = rva_hex!("set_everyone_ignore_wanted")
            .or_else(|| rva_hex!("fn_set_everyone_ignore_wanted"))
            .unwrap_or(0);
        t.fn_set_police_ignore_ped = rva_hex!("set_police_ignore_ped")
            .or_else(|| rva_hex!("fn_set_police_ignore_ped"))
            .unwrap_or(0);
        t.fn_set_police_ignore_wanted = rva_hex!("set_police_ignore_wanted")
            .or_else(|| rva_hex!("fn_set_police_ignore_wanted"))
            .unwrap_or(0);
        t.fn_create_object = rva_hex!("create_object").unwrap_or(0);
        t.fn_create_object_no_offset =
            rva_hex!("create_object_no_offset").unwrap_or(0);
        t.fn_object_params_init = rva_hex!("object_params_init").unwrap_or(0);
        t.fn_create_object_direct = rva_hex!("create_object_direct").unwrap_or(0);
        t.fn_get_object_from_handle = rva_hex!("get_object_from_handle").unwrap_or(0);
        t.fn_destroy_entity = rva_hex!("destroy_entity").unwrap_or(0);
        t.fn_request_model_by_id = rva_hex!("request_model_by_id").unwrap_or(0);
        t.fn_has_model_loaded = rva_hex!("has_model_loaded").unwrap_or(0);
        t.fn_release_model_request = rva_hex!("release_model_request").unwrap_or(0);
        t.fn_add_explosion = rva_hex!("add_explosion").unwrap_or(0);
        t.fn_expl_substruct_ctor = rva_hex!("expl_substruct_ctor").unwrap_or(0);
        t.fn_get_item_info = rva_hex!("get_item_info").unwrap_or(0);
        t.fn_get_weapon_info = rva_hex!("get_weapon_info").unwrap_or(0);
        t.fn_get_ped_inventory = rva_hex!("get_ped_inventory").unwrap_or(0);
        t.fn_get_ped_inv_alt = rva_hex!("get_ped_inv_alt").unwrap_or(0);
        t.fn_get_ped_ammo_comp = rva_hex!("get_ped_ammo_comp").unwrap_or(0);
        t.fn_get_ped_weapon_mgr = rva_hex!("get_ped_weapon_mgr").unwrap_or(0);
        t.fn_get_current_weapon = rva_hex!("get_current_weapon").unwrap_or(0);
        t.fn_resolve_wep_from_slot = rva_hex!("resolve_wep_from_slot").unwrap_or(0);
        t.fn_resolve_slot_weapon_obj =
            rva_hex!("resolve_slot_weapon_obj").unwrap_or(0);
        t.fn_get_weapon_ammo_info = rva_hex!("get_weapon_ammo_info").unwrap_or(0);
        t.fn_get_weapon_obj_comp = rva_hex!("get_weapon_obj_comp").unwrap_or(0);
        t.fn_get_ped_held_weapon_obj = rva_hex!("get_ped_held_weapon_obj").unwrap_or(0);
        t.fn_give_weapon_to_ped = rva_hex!("give_weapon_to_ped").unwrap_or(0);
        t.fn_give_weapon_inner = rva_hex!("give_weapon_inner").unwrap_or(0);
        t.fn_inv_create_batch_tx = rva_hex!("inv_create_batch_tx").unwrap_or(0);
        t.fn_loadout_weapon_add_to_tx =
            rva_hex!("loadout_weapon_add_to_tx").unwrap_or(0);
        t.fn_inv_submit_batch_tx = rva_hex!("inv_submit_batch_tx").unwrap_or(0);
        t.fn_inv_add_weapon = rva_hex!("inv_add_weapon").unwrap_or(0);
        t.fn_inv_add_weapon_ammo = rva_hex!("inv_add_weapon_ammo").unwrap_or(0);
        t.fn_inv_add_item_direct_slot =
            rva_hex!("inv_add_item_direct_slot").unwrap_or(0);
        t.fn_get_text_by_hash = rva_hex!("get_text_by_hash").unwrap_or(0);
        t.fn_inv_add_item_by_hash = rva_hex!("inv_add_item_by_hash").unwrap_or(0);
        t.fn_inv_add_item_direct = rva_hex!("inv_add_item_direct").unwrap_or(0);
        t.fn_has_ped_got_weapon = rva_hex!("has_ped_got_weapon").unwrap_or(0);
        t.fn_equip_ped_weapon = rva_hex!("equip_ped_weapon").unwrap_or(0);
        t.fn_set_weapon_infinite_ammo =
            rva_hex!("set_weapon_infinite_ammo").unwrap_or(0);
        t.fn_set_ped_inf_ammo = rva_hex!("set_ped_inf_ammo").unwrap_or(0);
        t.fn_set_ped_inf_clip = rva_hex!("set_ped_inf_clip").unwrap_or(0);
        t.fn_set_ammo_in_clip = rva_hex!("set_ammo_in_clip").unwrap_or(0);
        t.fn_refill_weapon_clip = rva_hex!("refill_weapon_clip").unwrap_or(0);

        t.fn_set_world_gravity = rva_hex!("set_world_gravity").unwrap_or(0);
        t.fn_remove_all_ped_weapons = rva_hex!("remove_all_ped_weapons").unwrap_or(0);
        t.fn_inv_remove_category = rva_hex!("inv_remove_category").unwrap_or(0);
        t.fn_get_ped_seat_warp_comp = rva_hex!("get_ped_seat_warp_comp").unwrap_or(0);
        t.fn_warp_ped_into_vehicle = rva_hex!("warp_ped_into_vehicle").unwrap_or(0);
        t.fn_veh_door_open = rva_hex!("veh_door_open").unwrap_or(0);
        t.fn_veh_door_shut = rva_hex!("veh_door_shut").unwrap_or(0);
        t.fn_veh_door_break = rva_hex!("veh_door_break").unwrap_or(0);
        t.fn_get_veh_dirt_comp = rva_hex!("get_veh_dirt_comp").unwrap_or(0);
        t.fn_set_veh_dirt_level = rva_hex!("set_veh_dirt_level").unwrap_or(0);
        t.fn_get_veh_variation_comp = rva_hex!("get_veh_variation_comp").unwrap_or(0);
        t.fn_veh_set_mod_kit = rva_hex!("veh_set_mod_kit").unwrap_or(0);
        t.fn_veh_apply_variation = rva_hex!("veh_apply_variation").unwrap_or(0);
        t.fn_veh_set_neon_flags = rva_hex!("veh_set_neon_flags").unwrap_or(0);
        t.fn_get_veh_engine_comp = rva_hex!("get_veh_engine_comp").unwrap_or(0);
        t.fn_set_veh_engine_flag = rva_hex!("set_veh_engine_flag").unwrap_or(0);
        t.fn_inv_get_currency_balance =
            rva_hex!("inv_get_currency_balance").unwrap_or(0);
        t.fn_get_weapon_component = rva_hex!("get_weapon_component").unwrap_or(0);
        t.fn_set_weapon_comp_flag = rva_hex!("set_weapon_comp_flag").unwrap_or(0);
        t.fn_wep_get_owner_ped = rva_hex!("wep_get_owner_ped").unwrap_or(0);
        t.fn_get_ped_variation_comp = rva_hex!("get_ped_variation_comp").unwrap_or(0);
        t.fn_ped_params_ctor = rva_hex!("ped_params_ctor").unwrap_or(0);
        t.fn_create_ped_direct = rva_hex!("create_ped_direct").unwrap_or(0);
        t.fn_set_ped_random_variation =
            rva_hex!("set_ped_random_variation").unwrap_or(0);
        t.fn_add_ped_to_world = rva_hex!("add_ped_to_world").unwrap_or(0);

        t.fn_get_ped_metabolism_comp =
            rva_hex!("get_ped_metabolism_comp").unwrap_or(0);
        t.fn_get_ped_stamina_comp = rva_hex!("get_ped_stamina_comp").unwrap_or(0);
        t.fn_ped_replenish_stamina = rva_hex!("ped_replenish_stamina").unwrap_or(0);
        t.fn_ped_stamina_set = rva_hex!("ped_stamina_set").unwrap_or(0);
        t.fn_get_ped_cores_comp = rva_hex!("get_ped_cores_comp").unwrap_or(0);
        t.fn_replenish_core_full = rva_hex!("replenish_core_full").unwrap_or(0);
        t.fn_ped_replenish_special_cores =
            rva_hex!("ped_replenish_special_cores").unwrap_or(0);
        t.fn_get_ped_special_comp = rva_hex!("get_ped_special_comp").unwrap_or(0);
        t.fn_ped_refill_special_bar = rva_hex!("ped_refill_special_bar").unwrap_or(0);
        t.fn_ped_clean_damage = rva_hex!("ped_clean_damage").unwrap_or(0);
        t.fn_clear_bounty_global = rva_hex!("clear_bounty_global").unwrap_or(0);
        t.fn_get_veh_fuel_comp = rva_hex!("get_veh_fuel_comp").unwrap_or(0);
        t.fn_veh_refill_fuel_tank = rva_hex!("veh_refill_fuel_tank").unwrap_or(0);
        t.fn_veh_set_all_fuel_tanks = rva_hex!("veh_set_all_fuel_tanks").unwrap_or(0);
        t.fn_veh_set_lights_ex = rva_hex!("veh_set_lights_ex").unwrap_or(0);
        t.fn_veh_set_siren = rva_hex!("veh_set_siren").unwrap_or(0);
        t.fn_veh_set_light_mult = rva_hex!("veh_set_light_mult").unwrap_or(0);
        t.fn_veh_clear_override_max_speed = rva_hex!("veh_clear_override_max_speed")
            .or_else(|| rva_hex!("fn_veh_clear_override_max_speed"))
            .unwrap_or(0);
        t.fn_veh_light_build = rva_hex!("veh_light_build")
            .or_else(|| rva_hex!("fn_veh_light_build"))
            .unwrap_or(0);
        t.fn_veh_set_light_mode = rva_hex!("veh_set_light_mode").unwrap_or(0);
        t.fn_get_veh_extra_comp = rva_hex!("get_veh_extra_comp").unwrap_or(0);
        t.fn_inv_remove_weapon_item = rva_hex!("inv_remove_weapon_item").unwrap_or(0);
        t.fn_inv_remove_item_by_guid =
            rva_hex!("inv_remove_item_by_guid").unwrap_or(0);
        t.fn_set_weapon_ammo_type_idx =
            rva_hex!("set_weapon_ammo_type_idx").unwrap_or(0);

        t.fn_get_script_handle_for_entity =
            rva_hex!("get_script_handle_for_entity").unwrap_or(0);
        t.fn_get_ped_task_comp = rva_hex!("get_ped_task_comp").unwrap_or(0);
        t.fn_clear_ped_tasks = rva_hex!("clear_ped_tasks").unwrap_or(0);
        t.fn_task_combat_ped = rva_hex!("task_combat_ped").unwrap_or(0);
        t.fn_task_follow_to_offset = rva_hex!("task_follow_to_offset").unwrap_or(0);
        t.fn_task_hands_up = rva_hex!("task_hands_up").unwrap_or(0);
        t.fn_task_guard_pos = rva_hex!("task_guard_pos").unwrap_or(0);
        t.fn_set_ped_rel_group_hash = rva_hex!("set_ped_rel_group_hash").unwrap_or(0);
        t.fn_set_ped_rel_group_default =
            rva_hex!("set_ped_rel_group_default").unwrap_or(0);
        t.fn_add_ped_to_player_group =
            rva_hex!("add_ped_to_player_group").unwrap_or(0);
        t.fn_get_veh_wheel_comp = rva_hex!("get_veh_wheel_comp").unwrap_or(0);
        t.fn_veh_set_tyres_can_burst =
            rva_hex!("veh_set_tyres_can_burst").unwrap_or(0);
        t.fn_veh_set_reduce_grip = rva_hex!("veh_set_reduce_grip").unwrap_or(0);
        t.fn_veh_set_grip_mult = rva_hex!("veh_set_grip_mult").unwrap_or(0);

        t.fn_task_vehicle_chase = rva_hex!("task_vehicle_chase").unwrap_or(0);
        t.fn_task_vehicle_drive_wander =
            rva_hex!("task_vehicle_drive_wander").unwrap_or(0);
        t.fn_task_vehicle_drive_to_coord =
            rva_hex!("task_vehicle_drive_to_coord").unwrap_or(0);
        t.fn_task_use_nearest_scenario_to_pos =
            rva_hex!("task_use_nearest_scenario_to_pos").unwrap_or(0);
        t.fn_veh_set_shader_wetness = rva_hex!("veh_set_shader_wetness").unwrap_or(0);
        t.fn_veh_set_livery_byte = rva_hex!("veh_set_livery_byte").unwrap_or(0);
        t.fn_veh_get_livery_byte = rva_hex!("veh_get_livery_byte").unwrap_or(0);
        t.fn_veh_set_toggle_mod_bit = rva_hex!("veh_set_toggle_mod_bit").unwrap_or(0);
        t.fn_veh_set_fuel_rate = rva_hex!("veh_set_fuel_rate").unwrap_or(0);

        t.fn_veh_set_neon_channels = rva_hex!("veh_set_neon_channels").unwrap_or(0);
        t.fn_veh_set_primary_rgb_native =
            rva_hex!("veh_set_primary_rgb_native").unwrap_or(0);
        t.fn_veh_clear_toggle_mod_bit =
            rva_hex!("veh_clear_toggle_mod_bit").unwrap_or(0);
        t.fn_veh_clear_extra_bit2 = rva_hex!("veh_clear_extra_bit2").unwrap_or(0);
        t.fn_veh_set_mod_kit_handle = rva_hex!("veh_set_mod_kit_handle").unwrap_or(0);
        t.fn_veh_set_gravity_enabled =
            rva_hex!("veh_set_gravity_enabled").unwrap_or(0);
        t.fn_veh_set_gravity_float = rva_hex!("veh_set_gravity_float").unwrap_or(0);
        t.fn_veh_set_engine_flag_handle =
            rva_hex!("veh_set_engine_flag_handle").unwrap_or(0);
        t.fn_veh_set_engine_bit_224 = rva_hex!("veh_set_engine_bit_224").unwrap_or(0);
        t.fn_veh_set_engine_bit_228 = rva_hex!("veh_set_engine_bit_228").unwrap_or(0);
        t.fn_veh_set_engine_bit_220 = rva_hex!("veh_set_engine_bit_220").unwrap_or(0);
        t.fn_veh_set_lock_flag = rva_hex!("veh_set_lock_flag").unwrap_or(0);
        t.fn_veh_lock_comp = rva_hex!("veh_lock_comp_fn").unwrap_or(0);
        t.fn_veh_set_door_control = rva_hex!("veh_set_door_control").unwrap_or(0);
        t.fn_veh_set_shader_tint_param =
            rva_hex!("veh_set_shader_tint_param").unwrap_or(0);
        t.fn_veh_set_smoke_floats = rva_hex!("veh_set_smoke_floats").unwrap_or(0);
        t.fn_wep_set_soot = rva_hex!("wep_set_soot").unwrap_or(0);
        t.fn_wep_set_dirt = rva_hex!("wep_set_dirt").unwrap_or(0);
        t.fn_wep_set_rust = rva_hex!("wep_set_rust").unwrap_or(0);
        t.fn_wep_set_never_degrade_native =
            rva_hex!("wep_set_never_degrade_native").unwrap_or(0);
        t.fn_weather_set_intensity = rva_hex!("weather_set_intensity").unwrap_or(0);
        t.fn_weather_set_override_u32 =
            rva_hex!("weather_set_override_u32").unwrap_or(0);
        t.fn_world_set_wind_or_scale =
            rva_hex!("world_set_wind_or_scale").unwrap_or(0);
        t.fn_gfx_set_nightvision_fx = rva_hex!("gfx_set_nightvision_fx").unwrap_or(0);
        t.fn_gfx_set_thermal_fx = rva_hex!("gfx_set_thermal_fx").unwrap_or(0);

        t.fn_set_new_waypoint = rva_hex!("set_new_waypoint").unwrap_or(0);
        t.fn_set_waypoint_off = rva_hex!("set_waypoint_off").unwrap_or(0);
        t.fn_wep_get_attach_comp = rva_hex!("wep_get_attach_comp").unwrap_or(0);
        t.fn_wep_comp_list_add = rva_hex!("wep_comp_list_add").unwrap_or(0);
        t.fn_wep_comp_list_remove = rva_hex!("wep_comp_list_remove").unwrap_or(0);
        t.fn_wep_comp_apply = rva_hex!("wep_comp_apply").unwrap_or(0);
        t.fn_get_ped_metaped_comp = rva_hex!("get_ped_metaped_comp").unwrap_or(0);
        t.fn_lookup_metaped_outfit = rva_hex!("lookup_metaped_outfit").unwrap_or(0);
        t.fn_pick_random_metaped_outfit =
            rva_hex!("pick_random_metaped_outfit").unwrap_or(0);
        t.fn_stream_and_apply_metaped_outfit =
            rva_hex!("stream_and_apply_metaped_outfit").unwrap_or(0);
        t.fn_apply_metaped_outfit_direct =
            rva_hex!("apply_metaped_outfit_direct").unwrap_or(0);
        t.fn_veh_get_audio_comp = rva_hex!("veh_get_audio_comp").unwrap_or(0);
        t.fn_veh_get_audio_comp_alt = rva_hex!("veh_get_audio_comp_alt").unwrap_or(0);
        t.fn_veh_set_audio_flag_669 = rva_hex!("veh_set_audio_flag_669").unwrap_or(0);
        t.fn_veh_set_audio_mode_630 = rva_hex!("veh_set_audio_mode_630").unwrap_or(0);
        t.fn_veh_set_audio_flags_118 =
            rva_hex!("veh_set_audio_flags_118").unwrap_or(0);
        t.fn_change_player_ped = rva_hex!("change_player_ped").unwrap_or(0);
        t.fn_ped_set_mission_owner = rva_hex!("ped_set_mission_owner").unwrap_or(0);
        t.fn_ped_refresh_post_swap = rva_hex!("ped_refresh_post_swap").unwrap_or(0);
        t.fn_post_swap_flag = rva_hex!("post_swap_flag").unwrap_or(0);
        t.fn_get_post_swap_mgr = rva_hex!("get_post_swap_mgr").unwrap_or(0);
        t.fn_post_swap_mgr_commit = rva_hex!("post_swap_mgr_commit").unwrap_or(0);
        t.fn_override_lodscale_this_frame =
            rva_hex!("override_lodscale_this_frame").unwrap_or(0);
        t.fn_set_ped_metaped_expr = rva_hex!("set_ped_metaped_expr").unwrap_or(0);
        t.fn_apply_ped_metaped_exprs =
            rva_hex!("apply_ped_metaped_exprs").unwrap_or(0);
        t.fn_ped_set_scale_metab = rva_hex!("ped_set_scale_metab").unwrap_or(0);
        t.fn_get_ped_expr_slot = rva_hex!("get_ped_expr_slot").unwrap_or(0);
        t.fn_get_ped_anim_owner = rva_hex!("get_ped_anim_owner").unwrap_or(0);
        t.fn_skel_bone_id_to_idx = rva_hex!("skel_bone_id_to_idx").unwrap_or(0);
        t.fn_get_world_height_at_xy = rva_hex!("get_world_height_at_xy").unwrap_or(0);

        // Schema v14 globals & functions
        t.waypoint_pin_active = rva_hex!("waypoint_pin_active").unwrap_or(0);
        t.waypoint_pin_pos = rva_hex!("waypoint_pin_pos").unwrap_or(0);
        t.waypoint_blip_ptr = rva_hex!("waypoint_blip_ptr").unwrap_or(0);
        t.gps_route_slot0 = rva_hex!("gps_route_slot0").unwrap_or(0);
        t.gps_route_slot1 = rva_hex!("gps_route_slot1").unwrap_or(0);
        t.blip_pool = rva_hex!("blip_pool").unwrap_or(0);
        t.player_interaction_mgr = rva_hex!("player_interaction_mgr").unwrap_or(0);
        t.nm_relax_task_hash = rva_hex!("nm_relax_task_hash").unwrap_or(0) as u32;
        t.strip_base_outfit_hash =
            rva_hex!("strip_base_outfit_hash").unwrap_or(0) as u32;
        t.strip_underwear_outfit_hash =
            rva_hex!("strip_underwear_outfit_hash").unwrap_or(0) as u32;
        t.default_outfit_hash = rva_hex!("default_outfit_hash").unwrap_or(0) as u32;
        t.hands_up_clip_dict_hash =
            rva_hex!("hands_up_clip_dict_hash").unwrap_or(0) as u32;
        t.fn_get_ped_metaped_data = rva_hex!("get_ped_metaped_data").unwrap_or(0);
        t.fn_is_base_body_cat = rva_hex!("is_base_body_cat").unwrap_or(0);
        t.fn_metaped_remove_categories =
            rva_hex!("metaped_remove_categories").unwrap_or(0);
        t.fn_set_ped_stance = rva_hex!("set_ped_stance").unwrap_or(0);
        t.fn_give_ped_nm_message = rva_hex!("give_ped_nm_message").unwrap_or(0);
        t.fn_set_ped_can_ragdoll = rva_hex!("set_ped_can_ragdoll").unwrap_or(0);
        t.fn_set_enable_handcuffs = rva_hex!("set_enable_handcuffs").unwrap_or(0);
        t.fn_set_enable_bound_ankles =
            rva_hex!("set_enable_bound_ankles").unwrap_or(0);
        t.fn_task_duck = rva_hex!("task_duck").unwrap_or(0);
        t.fn_task_cower = rva_hex!("task_cower").unwrap_or(0);
        t.fn_get_protag_mgr = rva_hex!("get_protag_mgr").unwrap_or(0);
        t.fn_activate_protag_interactions =
            rva_hex!("activate_protag_interactions").unwrap_or(0);
        t.fn_refresh_protag_interactions =
            rva_hex!("refresh_protag_interactions").unwrap_or(0);
        t.fn_set_ped_into_vehicle_direct =
            rva_hex!("set_ped_into_vehicle_direct").unwrap_or(0);
        t.fn_ped_detach_from_vehicle =
            rva_hex!("ped_detach_from_vehicle").unwrap_or(0);
        t.fn_get_veh_seat_mgr = rva_hex!("get_veh_seat_mgr").unwrap_or(0);
        t.fn_request_clip_dict_by_hash =
            rva_hex!("request_clip_dict_by_hash").unwrap_or(0);
        t.fn_is_clip_dict_loaded = rva_hex!("is_clip_dict_loaded").unwrap_or(0);
        t.fn_release_clip_dict_by_hash =
            rva_hex!("release_clip_dict_by_hash").unwrap_or(0);
        t.water_manager = rva_hex!("water_manager").unwrap_or(0);
        t.water_height_offset = rva_hex!("water_height_offset").unwrap_or(0);
        t.rel_group_zombie = rva_hex!("rel_group_zombie").unwrap_or(0) as u32;
        t.zombie_ped_hash_1 = rva_hex!("zombie_ped_hash_1").unwrap_or(0);
        t.zombie_ped_hash_2 = rva_hex!("zombie_ped_hash_2").unwrap_or(0);
        t.zombie_ped_hash_3 = rva_hex!("zombie_ped_hash_3").unwrap_or(0);
        t.fn_set_water_sea_state = rva_hex!("set_water_sea_state").unwrap_or(0);
        t.fn_set_water_height_offset =
            rva_hex!("set_water_height_offset").unwrap_or(0);
        t.fn_is_player_free_aiming = rva_hex!("is_player_free_aiming").unwrap_or(0);
        t.fn_get_entity_player_is_free_aiming_at =
            rva_hex!("get_entity_player_is_free_aiming_at").unwrap_or(0);
        t.fn_get_player_target_entity =
            rva_hex!("get_player_target_entity").unwrap_or(0);
        t.fn_get_player_comp = rva_hex!("get_player_comp").unwrap_or(0);
        t.fn_get_ped_weapons = rva_hex!("get_ped_weapons").unwrap_or(0);
        t.fn_activate_physics = rva_hex!("activate_physics").unwrap_or(0);
        t.fn_set_ped_combat_attributes =
            rva_hex!("set_ped_combat_attributes").unwrap_or(0);
        t.fn_set_ped_combat_movement =
            rva_hex!("set_ped_combat_movement").unwrap_or(0);
        t.fn_apply_ped_damage_pack = rva_hex!("apply_ped_damage_pack").unwrap_or(0);
        t.fn_vfx_ped_lookup_1 = rva_hex!("vfx_ped_lookup_1").unwrap_or(0);
        t.fn_vfx_ped_lookup_2 = rva_hex!("vfx_ped_lookup_2").unwrap_or(0);
        t.fn_vfx_ped_damage_events = rva_hex!("vfx_ped_damage_events").unwrap_or(0);
        t.fn_set_ped_ai_flee_flags = rva_hex!("set_ped_ai_flee_flags").unwrap_or(0);
        t.protag_model_hash_0 = rva_hex!("protag_model_hash_0").unwrap_or(0);
        t.protag_model_hash_1 = rva_hex!("protag_model_hash_1").unwrap_or(0);
        t.metaped_default_var_hash =
            rva_hex!("metaped_default_var_hash").unwrap_or(0) as u32;
        t.hands_up_anim_dict_male =
            rva_hex!("hands_up_anim_dict_male").unwrap_or(0) as u32;
        t.hands_up_anim_dict_female =
            rva_hex!("hands_up_anim_dict_female").unwrap_or(0) as u32;
        t.hands_up_anim_clip = rva_hex!("hands_up_anim_clip").unwrap_or(0) as u32;
        t.fn_get_player_swap_mgr = rva_hex!("get_player_swap_mgr").unwrap_or(0);
        t.fn_change_player_ped_mgr = rva_hex!("change_player_ped_mgr").unwrap_or(0);
        t.fn_ped_factory_create_ped = rva_hex!("ped_factory_create_ped").unwrap_or(0);
        t.fn_get_model_info_by_id = rva_hex!("get_model_info_by_id").unwrap_or(0);
        t.fn_is_model_loaded_by_id = rva_hex!("is_model_loaded_by_id").unwrap_or(0);
        t.fn_get_metaped_type = rva_hex!("get_metaped_type").unwrap_or(0);
        t.fn_check_ped_has_metaped = rva_hex!("check_ped_has_metaped").unwrap_or(0);
        t.fn_metaped_lookup_item = rva_hex!("metaped_lookup_item").unwrap_or(0);
        t.fn_metaped_validate_item_var =
            rva_hex!("metaped_validate_item_var").unwrap_or(0);
        t.fn_build_metaped_item_handle_12b =
            rva_hex!("build_metaped_item_handle_12b").unwrap_or(0);
        t.fn_metaped_set_handle_lod_mask =
            rva_hex!("metaped_set_handle_lod_mask").unwrap_or(0);
        t.fn_request_metaped_handle_stream =
            rva_hex!("request_metaped_handle_stream").unwrap_or(0);
        t.fn_is_metaped_handle_loaded =
            rva_hex!("is_metaped_handle_loaded").unwrap_or(0);
        t.fn_apply_metaped_item_direct =
            rva_hex!("apply_metaped_item_direct").unwrap_or(0);
        t.fn_remove_shop_item_by_cat =
            rva_hex!("remove_shop_item_by_cat").unwrap_or(0);
        t.fn_task_play_anim = rva_hex!("task_play_anim").unwrap_or(0);
        t.fn_clear_ped_secondary_task =
            rva_hex!("clear_ped_secondary_task").unwrap_or(0);
        t.fn_clear_ped_tasks_immediately =
            rva_hex!("clear_ped_tasks_immediately").unwrap_or(0);
        t.fn_clear_ped_tasks_both = rva_hex!("clear_ped_tasks_both").unwrap_or(0);
        t.fn_replenish_ped_health = rva_hex!("replenish_ped_health").unwrap_or(0);
        t.fn_wake_physics = rva_hex!("wake_physics").unwrap_or(0);
        t.g_stats_interface = rva_hex!("g_stats_interface").unwrap_or(0);
        t.stat_write_guard_flag = rva_hex!("stat_write_guard_flag").unwrap_or(0);
        t.veh_class_byte = rva_hex!("veh_class_byte").unwrap_or(0);
        t.fn_stat_id_is_valid = rva_hex!("stat_id_is_valid").unwrap_or(0);
        t.fn_stat_id_is_set = rva_hex!("stat_id_is_set").unwrap_or(0);
        t.fn_stat_id_get_int = rva_hex!("stat_id_get_int").unwrap_or(0);
        t.fn_stat_id_get_float = rva_hex!("stat_id_get_float").unwrap_or(0);
        t.fn_stat_id_get_bool = rva_hex!("stat_id_get_bool").unwrap_or(0);
        t.fn_stat_id_get_u64 = rva_hex!("stat_id_get_u64").unwrap_or(0);
        t.fn_stat_id_set_int = rva_hex!("stat_id_set_int").unwrap_or(0);
        t.fn_stat_id_set_float = rva_hex!("stat_id_set_float").unwrap_or(0);
        t.fn_stat_id_set_bool = rva_hex!("stat_id_set_bool").unwrap_or(0);
        t.fn_stat_id_inc_int = rva_hex!("stat_id_inc_int").unwrap_or(0);
        t.fn_stat_id_inc_float = rva_hex!("stat_id_inc_float").unwrap_or(0);
        t.fn_stat_id_set_u32_ext = rva_hex!("stat_id_set_u32_ext").unwrap_or(0);
        t.fn_stat_map_lookup = rva_hex!("stat_map_lookup").unwrap_or(0);
        t.fn_set_ped_height_cm = rva_hex!("set_ped_height_cm").unwrap_or(0);
        t.fn_set_ped_height_ft_in = rva_hex!("set_ped_height_ft_in").unwrap_or(0);
        t.fn_ped_set_metab_3a4 = rva_hex!("ped_set_metab_3a4").unwrap_or(0);
        t.fn_ped_get_metab_3a4 = rva_hex!("ped_get_metab_3a4").unwrap_or(0);
        t.fn_ped_reset_metab_374 = rva_hex!("ped_reset_metab_374").unwrap_or(0);
        t.fn_get_ped_attribute_comp = rva_hex!("get_ped_attribute_comp").unwrap_or(0);
        t.fn_get_veh_variation_comp_fast =
            rva_hex!("get_veh_variation_comp_fast").unwrap_or(0);
        t.fn_veh_apply_variation_handle =
            rva_hex!("veh_apply_variation_handle").unwrap_or(0);
        t.fn_veh_set_extra_bit1 = rva_hex!("veh_set_extra_bit1").unwrap_or(0);
        t.fn_is_ped_dead = rva_hex!("is_ped_dead").unwrap_or(0);
        t.g_veh_shop_item_store = rva_hex!("g_veh_shop_item_store").unwrap_or(0);
        t.veh_paint_cat_primary =
            rva_hex!("veh_paint_cat_primary").unwrap_or(0) as u32;
        t.veh_paint_cat_secondary =
            rva_hex!("veh_paint_cat_secondary").unwrap_or(0) as u32;
        t.veh_paint_cat_tertiary =
            rva_hex!("veh_paint_cat_tertiary").unwrap_or(0) as u32;
        t.veh_paint_cat_trim = rva_hex!("veh_paint_cat_trim").unwrap_or(0) as u32;
        t.fn_veh_add_mod_item_native =
            rva_hex!("veh_add_mod_item_native").unwrap_or(0);
        t.fn_veh_remove_mod_item_native =
            rva_hex!("veh_remove_mod_item_native").unwrap_or(0);
        t.fn_veh_get_paint_item_rgb_native =
            rva_hex!("veh_get_paint_item_rgb_native").unwrap_or(0);
        t.fn_veh_get_items_for_category =
            rva_hex!("veh_get_items_for_category").unwrap_or(0);
        t.fn_veh_get_available_categories =
            rva_hex!("veh_get_available_categories").unwrap_or(0);
        t.fn_game_heap_free = rva_hex!("game_heap_free").unwrap_or(0);
        t.fn_veh_set_color_combo = rva_hex!("veh_set_color_combo").unwrap_or(0);
        t.fn_veh_get_color_combo_count =
            rva_hex!("veh_get_color_combo_count").unwrap_or(0);
        t.g_script_store = rva_hex!("g_script_store").unwrap_or(0);
        t.g_script_store_mod_id = rva_hex!("g_script_store_mod_id").unwrap_or(0);
        t.g_script_store_gen = rva_hex!("g_script_store_gen").unwrap_or(0);
        t.g_script_store_slots = rva_hex!("g_script_store_slots").unwrap_or(0);
        t.g_script_store_slot_stride =
            rva_hex!("g_script_store_slot_stride").unwrap_or(0);
        t.g_script_store_alloc_bitset =
            rva_hex!("g_script_store_alloc_bitset").unwrap_or(0);
        t.g_script_store_entries = rva_hex!("g_script_store_entries").unwrap_or(0);
        t.g_script_store_entry_count =
            rva_hex!("g_script_store_entry_count").unwrap_or(0);
        t.g_script_store_buckets = rva_hex!("g_script_store_buckets").unwrap_or(0);
        t.g_script_store_bucket_count =
            rva_hex!("g_script_store_bucket_count").unwrap_or(0);
        t.g_scr_threads = rva_hex!("g_scr_threads").unwrap_or(0);
        t.g_mission_mgr = rva_hex!("g_mission_mgr").unwrap_or(0);
        t.g_ui_script_event_mgr = rva_hex!("g_ui_script_event_mgr").unwrap_or(0);
        t.ui_event_channel_progress =
            rva_hex!("ui_event_channel_progress").unwrap_or(0) as u32;
        t.ui_event_type_item_select =
            rva_hex!("ui_event_type_item_select").unwrap_or(0) as u32;
        t.script_hash_main = rva_hex!("script_hash_main").unwrap_or(0) as u32;
        t.veh_model_info_flags0 = rva_hex!("veh_model_info_flags0").unwrap_or(0);
        t.veh_model_info_flags3 = rva_hex!("veh_model_info_flags3").unwrap_or(0);
        t.veh_model_info_flags4 = rva_hex!("veh_model_info_flags4").unwrap_or(0);
        t.veh_siren_flags = rva_hex!("veh_siren_flags").unwrap_or(0);
        t.scr_thread_program_ptr = rva_hex!("scr_thread_program_ptr").unwrap_or(0);
        t.scr_thread_script_hash = rva_hex!("scr_thread_script_hash").unwrap_or(0);
        t.scr_thread_state = rva_hex!("scr_thread_state").unwrap_or(0);
        t.scr_thread_id = rva_hex!("scr_thread_id").unwrap_or(0);
        t.scr_prog_ep_count = rva_hex!("scr_prog_ep_count").unwrap_or(0);
        t.scr_prog_ep_array = rva_hex!("scr_prog_ep_array").unwrap_or(0);
        t.fn_str_request_set = rva_hex!("str_request_set").unwrap_or(0);
        t.fn_str_request_release = rva_hex!("str_request_release").unwrap_or(0);
        t.fn_stream_has_object_loaded =
            rva_hex!("stream_has_object_loaded").unwrap_or(0);
        t.fn_start_script_by_hash = rva_hex!("start_script_by_hash").unwrap_or(0);
        t.fn_game_heap_alloc_16 = rva_hex!("game_heap_alloc_16").unwrap_or(0);
        t.fn_scr_gc_register_buf = rva_hex!("scr_gc_register_buf").unwrap_or(0);
        t.fn_scr_gc_unregister_buf = rva_hex!("scr_gc_unregister_buf").unwrap_or(0);
        t.fn_scr_gc_scope_enter = rva_hex!("scr_gc_scope_enter").unwrap_or(0);
        t.fn_scr_gc_scope_exit = rva_hex!("scr_gc_scope_exit").unwrap_or(0);
        t.fn_release_script_by_hash = rva_hex!("release_script_by_hash").unwrap_or(0);
        t.fn_terminate_script_thread =
            rva_hex!("terminate_script_thread").unwrap_or(0);
        t.fn_get_active_mission_hash =
            rva_hex!("get_active_mission_hash").unwrap_or(0);
        t.fn_dispatch_ui_script_event =
            rva_hex!("dispatch_ui_script_event").unwrap_or(0);
        t.weather_cycle_len = rva_hex!("weather_cycle_len").unwrap_or(0);
        t.weather_cycle_table = rva_hex!("weather_cycle_table").unwrap_or(0);
        t.fn_clock_add_time = rva_hex!("clock_add_time").unwrap_or(0);
        t.fn_clock_advance_to = rva_hex!("clock_advance_to").unwrap_or(0);
        t.fn_get_wanted_component = rva_hex!("get_wanted_component").unwrap_or(0);
        t.fn_par_build_structure = rva_hex!("par_build_structure").unwrap_or(0);
        t.fn_ui_game_feed_post = rva_hex!("ui_game_feed_post").unwrap_or(0);
        // Schema v19 (Wave 6)
        t.g_disable_veh_keyless = rva_hex!("g_disable_veh_keyless").unwrap_or(0);
        t.g_rel_temp_mgr = rva_hex!("g_rel_temp_mgr").unwrap_or(0);
        t.metaped_expr_ns_prefix =
            rva_hex!("metaped_expr_ns_prefix").unwrap_or(0) as u32;
        t.ui_event_channel_pause =
            rva_hex!("ui_event_channel_pause").unwrap_or(0) as u32;
        t.ui_event_item_selected =
            rva_hex!("ui_event_item_selected").unwrap_or(0) as u32;
        t.ui_event_skip_stage = rva_hex!("ui_event_skip_stage").unwrap_or(0) as u32;
        t.ui_event_restart_stage =
            rva_hex!("ui_event_restart_stage").unwrap_or(0) as u32;
        t.ui_event_restart_mission =
            rva_hex!("ui_event_restart_mission").unwrap_or(0) as u32;
        t.ui_event_quit_mission =
            rva_hex!("ui_event_quit_mission").unwrap_or(0) as u32;
        t.rel_temp_char_key_p0 =
            rva_hex!("rel_temp_char_key_p0").unwrap_or(0) as u32;
        t.rel_temp_char_key_p1 =
            rva_hex!("rel_temp_char_key_p1").unwrap_or(0) as u32;
        t.rel_thresh_t1 = rva_hex!("rel_thresh_t1").unwrap_or(0) as u32;
        t.rel_thresh_t2 = rva_hex!("rel_thresh_t2").unwrap_or(0) as u32;
        t.rel_thresh_t3 = rva_hex!("rel_thresh_t3").unwrap_or(0) as u32;
        t.veh_ign_flags_off = rva_hex!("veh_ign_flags_off").unwrap_or(0);
        t.veh_ign_cb_a_off = rva_hex!("veh_ign_cb_a_off").unwrap_or(0);
        t.veh_ign_cb_b_off = rva_hex!("veh_ign_cb_b_off").unwrap_or(0);
        t.veh_ign_cb_fn_off = rva_hex!("veh_ign_cb_fn_off").unwrap_or(0);
        t.veh_seat_mgr_lock_off = rva_hex!("veh_seat_mgr_lock_off").unwrap_or(0);
        t.veh_door_lock_flags_off = rva_hex!("veh_door_lock_flags_off").unwrap_or(0);
        t.ped_cap_flags_off = rva_hex!("ped_cap_flags_off").unwrap_or(0);
        t.rel_score_off = rva_hex!("rel_score_off").unwrap_or(0);
        t.rel_max_cap_off = rva_hex!("rel_max_cap_off").unwrap_or(0);
        t.rel_min_floor_off = rva_hex!("rel_min_floor_off").unwrap_or(0);
        t.rel_frosty_off = rva_hex!("rel_frosty_off").unwrap_or(0);
        t.rel_frozen_off = rva_hex!("rel_frozen_off").unwrap_or(0);
        t.rel_tier_off = rva_hex!("rel_tier_off").unwrap_or(0);
        t.temp_entry_char_key_off = rva_hex!("temp_entry_char_key_off").unwrap_or(0);
        t.temp_entry_score_off = rva_hex!("temp_entry_score_off").unwrap_or(0);
        t.temp_entry_lock_off = rva_hex!("temp_entry_lock_off").unwrap_or(0);
        t.fn_set_disable_veh_keyless_global =
            rva_hex!("set_disable_veh_keyless_global").unwrap_or(0);
        t.fn_get_veh_door_lock_comp = rva_hex!("get_veh_door_lock_comp").unwrap_or(0);
        t.fn_get_ped_cap_comp = rva_hex!("get_ped_cap_comp").unwrap_or(0);
        t.fn_set_relationship_score = rva_hex!("set_relationship_score").unwrap_or(0);
        t.fn_set_relationship_tier = rva_hex!("set_relationship_tier").unwrap_or(0);
        t.fn_set_relationship_frosty =
            rva_hex!("set_relationship_frosty").unwrap_or(0);
        t.fn_set_relationship_frozen =
            rva_hex!("set_relationship_frozen").unwrap_or(0);
        t.fn_get_relationship_tier = rva_hex!("get_relationship_tier").unwrap_or(0);
        t.fn_get_relationship_score = rva_hex!("get_relationship_score").unwrap_or(0);
        t.fn_set_relationship_max_cap =
            rva_hex!("set_relationship_max_cap").unwrap_or(0);
        t.fn_set_relationship_min_floor =
            rva_hex!("set_relationship_min_floor").unwrap_or(0);
        t.fn_get_rel_threshold = rva_hex!("get_rel_threshold").unwrap_or(0);
        t.fn_get_local_temp_entry = rva_hex!("get_local_temp_entry").unwrap_or(0);
        t.fn_find_temp_entry_by_key = rva_hex!("find_temp_entry_by_key").unwrap_or(0);
        t.fn_set_temperament_score = rva_hex!("set_temperament_score").unwrap_or(0);
        t.fn_set_temperament_lock = rva_hex!("set_temperament_lock").unwrap_or(0);
        t.fn_get_temperament_score = rva_hex!("get_temperament_score").unwrap_or(0);
        t.fn_get_temperament_tier = rva_hex!("get_temperament_tier").unwrap_or(0);
        t.fn_get_temperament_lock = rva_hex!("get_temperament_lock").unwrap_or(0);
        t.fn_get_temp_tier_from_score =
            rva_hex!("get_temp_tier_from_score").unwrap_or(0);
        t.fn_temp_tier_to_hud = rva_hex!("temp_tier_to_hud").unwrap_or(0);
        // Schema v20 (Wave 8)
        t.veh_tracker_cat_hash =
            rva_hex!("veh_tracker_cat_hash").unwrap_or(0) as u32;
        t.veh_tracker_flags_off = rva_hex!("veh_tracker_flags_off").unwrap_or(0);
        t.veh_tracker_timer_off = rva_hex!("veh_tracker_timer_off").unwrap_or(0);
        t.fn_get_veh_mod_by_cat = rva_hex!("get_veh_mod_by_cat").unwrap_or(0);
        t.fn_get_veh_tracker_comp = rva_hex!("get_veh_tracker_comp").unwrap_or(0);
        t.fn_set_entity_collision = rva_hex!("set_entity_collision").unwrap_or(0);
        // Schema v21 (Wave 9 Phase 2 + W10 Entity Attach)
        t.time_scale_max_mode = rva_hex!("time_scale_max_mode").unwrap_or(0);
        t.fw_timer_time_scale = rva_hex!("fw_timer_time_scale").unwrap_or(0);
        t.metaped_cat_haircolor =
            rva_hex!("metaped_cat_haircolor").unwrap_or(0) as u32;
        t.wep_item_info_off = rva_hex!("wep_item_info_off").unwrap_or(0);
        t.wep_holder_info_off = rva_hex!("wep_holder_info_off").unwrap_or(0);
        t.wep_info_tbs_min_off = rva_hex!("wep_info_tbs_min_off").unwrap_or(0);
        t.wep_info_tbs_max_off = rva_hex!("wep_info_tbs_max_off").unwrap_or(0);
        t.wep_info_tbs_cache_off = rva_hex!("wep_info_tbs_cache_off").unwrap_or(0);
        t.wep_info_spinup_off = rva_hex!("wep_info_spinup_off").unwrap_or(0);
        t.mp_item_parent_hash_off = rva_hex!("mp_item_parent_hash_off").unwrap_or(0);
        t.mp_item_var_count_off = rva_hex!("mp_item_var_count_off").unwrap_or(0);
        t.mp_item_var_ptr_off = rva_hex!("mp_item_var_ptr_off").unwrap_or(0);
        t.mp_item_var_stride = rva_hex!("mp_item_var_stride").unwrap_or(0);
        t.fn_veh_wash_native = rva_hex!("veh_wash_native").unwrap_or(0);
        t.fn_veh_set_headlights_native =
            rva_hex!("veh_set_headlights_native").unwrap_or(0);
        t.fn_veh_set_highbeams_native =
            rva_hex!("veh_set_highbeams_native").unwrap_or(0);
        t.fn_add_explosion_native = rva_hex!("add_explosion_native").unwrap_or(0);
        t.fn_start_script_fire_handle =
            rva_hex!("start_script_fire_handle").unwrap_or(0);
        t.fn_start_script_fire_timed =
            rva_hex!("start_script_fire_timed").unwrap_or(0);
        t.fn_stop_entity_fire = rva_hex!("stop_entity_fire").unwrap_or(0);
        t.fn_is_entity_on_fire = rva_hex!("is_entity_on_fire").unwrap_or(0);
        t.fn_start_entity_fire = rva_hex!("start_entity_fire").unwrap_or(0);
        t.fn_stop_entity_fire_handle = rva_hex!("stop_entity_fire_handle").unwrap_or(0);
        t.fn_get_veh_light_list = rva_hex!("get_veh_light_list").unwrap_or(0);
        t.fn_veh_light_is_working = rva_hex!("veh_light_is_working").unwrap_or(0);
        t.fn_worldprobe_raycast_sync =
            rva_hex!("worldprobe_raycast_sync").unwrap_or(0);
        t.fn_wep_refill_instant_native =
            rva_hex!("wep_refill_instant_native").unwrap_or(0);
        t.fn_metaped_lookup_variation =
            rva_hex!("metaped_lookup_variation").unwrap_or(0);
        t.fn_attach_entity_to_entity =
            rva_hex!("attach_entity_to_entity").unwrap_or(0);
        t.fn_attach_to_physical_direct =
            rva_hex!("attach_to_physical_direct").unwrap_or(0);
        t.fn_detach_entity = rva_hex!("detach_entity").unwrap_or(0);
        // Schema v22 (Wave 10D TRUE Rainbomizer)
        t.rainbo_veh_callsite_1 = rva_hex!("rainbo_veh_callsite_1").unwrap_or(0);
        t.rainbo_veh_callsite_2 = rva_hex!("rainbo_veh_callsite_2").unwrap_or(0);
        t.rainbo_veh_callsite_3 = rva_hex!("rainbo_veh_callsite_3").unwrap_or(0);
        t.rainbo_veh_callsite_4 = rva_hex!("rainbo_veh_callsite_4").unwrap_or(0);
        t.rainbo_veh_orig_target = rva_hex!("rainbo_veh_orig_target").unwrap_or(0);
        t.rainbo_ped_street_callsite =
            rva_hex!("rainbo_ped_street_callsite").unwrap_or(0);
        t.rainbo_ped_driver_callsite =
            rva_hex!("rainbo_ped_driver_callsite").unwrap_or(0);
        t.rainbo_ped_pass_callsite =
            rva_hex!("rainbo_ped_pass_callsite").unwrap_or(0);
        t.rainbo_ped_scen_callsite =
            rva_hex!("rainbo_ped_scen_callsite").unwrap_or(0);
        t.rainbo_ped_orig_target = rva_hex!("rainbo_ped_orig_target").unwrap_or(0);
        t.veh_create_model_id_off = rva_hex!("veh_create_model_id_off").unwrap_or(0);
        t.veh_create_pop_type_off = rva_hex!("veh_create_pop_type_off").unwrap_or(0);
        t.veh_create_reason_off = rva_hex!("veh_create_reason_off").unwrap_or(0);
        t.ped_create_model_id_off = rva_hex!("ped_create_model_id_off").unwrap_or(0);
        // Schema v23 (Wave 10 Community RE upgrades)
        t.map_target_mode = rva_hex!("map_target_mode").unwrap_or(0);
        t.map_target_pos = rva_hex!("map_target_pos").unwrap_or(0);
        t.map_focus_pos = rva_hex!("map_focus_pos").unwrap_or(0);
        t.map_focus_priority = rva_hex!("map_focus_priority").unwrap_or(0);
        t.gps_route_slots_base = rva_hex!("gps_route_slots_base").unwrap_or(0);
        t.primary_map_blip_ptr = rva_hex!("primary_map_blip_ptr").unwrap_or(0);
        t.stat_prefix_protag_a = rva_hex!("stat_prefix_protag_a").unwrap_or(0) as u32;
        t.stat_prefix_protag_b = rva_hex!("stat_prefix_protag_b").unwrap_or(0) as u32;
        t.stat_prefix_sp_global = rva_hex!("stat_prefix_sp_global").unwrap_or(0) as u32;
        t.stat_base_current_level =
            rva_hex!("stat_base_current_level").unwrap_or(0) as u32;
        t.stat_base_level_ups = rva_hex!("stat_base_level_ups").unwrap_or(0) as u32;
        t.stat_base_level_downs = rva_hex!("stat_base_level_downs").unwrap_or(0) as u32;
        t.stat_base_attr_points = rva_hex!("stat_base_attr_points").unwrap_or(0) as u32;
        t.stat_base_attr_rank = rva_hex!("stat_base_attr_rank").unwrap_or(0) as u32;
        t.stat_perm_muscle = rva_hex!("stat_perm_muscle").unwrap_or(0) as u32;
        t.stat_perm_body_weight = rva_hex!("stat_perm_body_weight").unwrap_or(0) as u32;
        t.stat_perm_cardio = rva_hex!("stat_perm_cardio").unwrap_or(0) as u32;
        t.stat_perm_focus = rva_hex!("stat_perm_focus").unwrap_or(0) as u32;
        t.stat_perm_health_max = rva_hex!("stat_perm_health_max").unwrap_or(0) as u32;
        t.stat_perm_stamina_max = rva_hex!("stat_perm_stamina_max").unwrap_or(0) as u32;
        t.stat_perm_focus_max = rva_hex!("stat_perm_focus_max").unwrap_or(0) as u32;
        t.stat_perm_special_max = rva_hex!("stat_perm_special_max").unwrap_or(0) as u32;
        t.inv_slot_duffel_bag = rva_hex!("inv_slot_duffel_bag").unwrap_or(0) as u32;
        t.inv_slot_none_sentinel =
            rva_hex!("inv_slot_none_sentinel").unwrap_or(0) as u32;
        t.inv_tag_duffel_bag = rva_hex!("inv_tag_duffel_bag").unwrap_or(0) as u32;
        t.metaped_cat_duffel_bag =
            rva_hex!("metaped_cat_duffel_bag").unwrap_or(0) as u32;
        t.item_hash_backpack = rva_hex!("item_hash_backpack").unwrap_or(0) as u32;
        t.item_hash_duffel_bag = rva_hex!("item_hash_duffel_bag").unwrap_or(0) as u32;
        t.item_hash_stash_bag = rva_hex!("item_hash_stash_bag").unwrap_or(0) as u32;
        t.item_hash_explosives_bag =
            rva_hex!("item_hash_explosives_bag").unwrap_or(0) as u32;
        t.item_hash_tote_bag = rva_hex!("item_hash_tote_bag").unwrap_or(0) as u32;
        t.item_hash_briefcase = rva_hex!("item_hash_briefcase").unwrap_or(0) as u32;
        t.item_hash_cooler = rva_hex!("item_hash_cooler").unwrap_or(0) as u32;
        t.item_hash_crate = rva_hex!("item_hash_crate").unwrap_or(0) as u32;
        t.item_hash_wallet = rva_hex!("item_hash_wallet").unwrap_or(0) as u32;
        t.fow_map_primary = rva_hex!("fow_map_primary").unwrap_or(0) as u32;
        t.clipset_protag_a_move = rva_hex!("clipset_protag_a_move").unwrap_or(0) as u32;
        t.clipset_protag_b_move = rva_hex!("clipset_protag_b_move").unwrap_or(0) as u32;
        t.clipset_npc_male_move = rva_hex!("clipset_npc_male_move").unwrap_or(0) as u32;
        t.clipset_npc_female_move =
            rva_hex!("clipset_npc_female_move").unwrap_or(0) as u32;
        t.brawling_style_protag_a =
            rva_hex!("brawling_style_protag_a").unwrap_or(0) as u32;
        t.brawling_style_protag_b =
            rva_hex!("brawling_style_protag_b").unwrap_or(0) as u32;
        t.brawling_style_ai = rva_hex!("brawling_style_ai").unwrap_or(0) as u32;
        t.weapon_unarmed_human = rva_hex!("weapon_unarmed_human").unwrap_or(0) as u32;
        t.metaped_var_blacklist = rva_hex!("metaped_var_blacklist").unwrap_or(0) as u32;
        t.speech_params_force = rva_hex!("speech_params_force").unwrap_or(0) as u32;
        t.speech_params_standard =
            rva_hex!("speech_params_standard").unwrap_or(0) as u32;
        t.speech_hash_greet = rva_hex!("speech_hash_greet").unwrap_or(0) as u32;
        t.speech_hash_greet_friendly =
            rva_hex!("speech_hash_greet_friendly").unwrap_or(0) as u32;
        t.speech_hash_taunt = rva_hex!("speech_hash_taunt").unwrap_or(0) as u32;
        t.speech_hash_curse = rva_hex!("speech_hash_curse").unwrap_or(0) as u32;
        t.speech_hash_cheer = rva_hex!("speech_hash_cheer").unwrap_or(0) as u32;
        t.speech_hash_thanks = rva_hex!("speech_hash_thanks").unwrap_or(0) as u32;
        t.speech_hash_shocked = rva_hex!("speech_hash_shocked").unwrap_or(0) as u32;
        t.speech_hash_insult = rva_hex!("speech_hash_insult").unwrap_or(0) as u32;
        t.speech_hash_bye = rva_hex!("speech_hash_bye").unwrap_or(0) as u32;
        t.speech_hash_animal = rva_hex!("speech_hash_animal").unwrap_or(0) as u32;
        t.animal_speech_comp_hash =
            rva_hex!("animal_speech_comp_hash").unwrap_or(0) as u32;
        t.animal_vocal_bark = rva_hex!("animal_vocal_bark").unwrap_or(0) as u32;
        t.animal_vocal_growl = rva_hex!("animal_vocal_growl").unwrap_or(0) as u32;
        t.animal_vocal_roar = rva_hex!("animal_vocal_roar").unwrap_or(0) as u32;
        t.animal_vocal_hiss = rva_hex!("animal_vocal_hiss").unwrap_or(0) as u32;
        t.animal_vocal_attack = rva_hex!("animal_vocal_attack").unwrap_or(0) as u32;
        t.animal_vocal_call = rva_hex!("animal_vocal_call").unwrap_or(0) as u32;
        t.animal_vocal_warning = rva_hex!("animal_vocal_warning").unwrap_or(0) as u32;
        t.animal_vocal_squawk = rva_hex!("animal_vocal_squawk").unwrap_or(0) as u32;
        t.animal_vocal_purr = rva_hex!("animal_vocal_purr").unwrap_or(0) as u32;
        t.animal_vocal_scream = rva_hex!("animal_vocal_scream").unwrap_or(0) as u32;
        t.animal_vocal_snort = rva_hex!("animal_vocal_snort").unwrap_or(0) as u32;
        t.animal_vocal_idle = rva_hex!("animal_vocal_idle").unwrap_or(0) as u32;
        t.animal_vocal_pain = rva_hex!("animal_vocal_pain").unwrap_or(0) as u32;
        t.fn_get_blip_coords = rva_hex!("get_blip_coords").unwrap_or(0);
        t.fn_does_blip_exist = rva_hex!("does_blip_exist").unwrap_or(0);
        t.fn_get_primary_blip_handle =
            rva_hex!("get_primary_blip_handle").unwrap_or(0);
        t.fn_get_blip_from_entity = rva_hex!("get_blip_from_entity").unwrap_or(0);
        t.fn_get_uiapp_mgr = rva_hex!("get_uiapp_mgr").unwrap_or(0);
        t.fn_is_uiapp_running_by_hash =
            rva_hex!("is_uiapp_running_by_hash").unwrap_or(0);
        t.fn_is_uiapp_active_core = rva_hex!("is_uiapp_active_core").unwrap_or(0);
        t.fn_close_uiapp_by_hash = rva_hex!("close_uiapp_by_hash").unwrap_or(0);
        t.fn_close_uiapp_direct = rva_hex!("close_uiapp_direct").unwrap_or(0);
        t.fn_launch_uiapp_with_entry =
            rva_hex!("launch_uiapp_with_entry").unwrap_or(0);
        t.fn_launch_uiapp_direct = rva_hex!("launch_uiapp_direct").unwrap_or(0);
        t.fn_mission_mgr_clear = rva_hex!("mission_mgr_clear").unwrap_or(0);
        t.fn_get_ped_default_unarmed_weapon =
            rva_hex!("get_ped_default_unarmed_weapon").unwrap_or(0);
        t.fn_set_ped_brawling_style = rva_hex!("set_ped_brawling_style").unwrap_or(0);
        t.fn_get_ped_effective_voice_hash =
            rva_hex!("get_ped_effective_voice_hash").unwrap_or(0);
        t.fn_audio_refresh_ped_voice = rva_hex!("audio_refresh_ped_voice").unwrap_or(0);
        t.fn_audio_refresh_ped_voice_ctx = rva_hex!("audio_refresh_ped_voice_ctx").unwrap_or(0);
        t.fn_get_ped_speech_comp_slot0f = rva_hex!("get_ped_speech_comp_slot0f").unwrap_or(0);
        t.fn_audio_set_speech_voice_hash = rva_hex!("audio_set_speech_voice_hash").unwrap_or(0);
        t.fn_audio_voice_is_valid = rva_hex!("audio_voice_is_valid").unwrap_or(0);
        t.fn_audio_get_voice_holder_group =
            rva_hex!("audio_get_voice_holder_group").unwrap_or(0);
        t.fn_audio_get_protag_voice_by_slot =
            rva_hex!("audio_get_protag_voice_by_slot").unwrap_or(0);
        t.fn_get_ped_audio_entity = rva_hex!("get_ped_audio_entity").unwrap_or(0);
        t.fn_get_ped_speech_audio_entity =
            rva_hex!("get_ped_speech_audio_entity").unwrap_or(0);
        t.fn_audio_play_pain = rva_hex!("audio_play_pain").unwrap_or(0);
        t.fn_audio_play_ped_speech_hash =
            rva_hex!("audio_play_ped_speech_hash").unwrap_or(0);
        t.fn_audio_stop_ped_speech_hash =
            rva_hex!("audio_stop_ped_speech_hash").unwrap_or(0);
        t.fn_audio_play_pain_id = rva_hex!("audio_play_pain_id").unwrap_or(0);
        t.fn_audio_is_ambient_speech_playing =
            rva_hex!("audio_is_ambient_speech_playing").unwrap_or(0);
        t.fn_audio_set_ped_flag = rva_hex!("audio_set_ped_flag").unwrap_or(0);
        t.fn_audio_set_ambient_voice_hash =
            rva_hex!("audio_set_ambient_voice_hash").unwrap_or(0);
        t.fn_audio_set_mood_or_animal_hash =
            rva_hex!("audio_set_mood_or_animal_hash").unwrap_or(0);
        t.fn_audio_play_sound_hash_on_ped =
            rva_hex!("audio_play_sound_hash_on_ped").unwrap_or(0);
        t.fn_audio_play_speech_at_pos =
            rva_hex!("audio_play_speech_at_pos").unwrap_or(0);
        t.fn_get_fitness_current_level =
            rva_hex!("get_fitness_current_level").unwrap_or(0);
        t.fn_ped_set_metabolism_full =
            rva_hex!("ped_set_metabolism_full").unwrap_or(0);
        t.fn_ped_set_metabolism_94 = rva_hex!("ped_set_metabolism_94").unwrap_or(0);
        t.fn_ped_set_metabolism_3a8 = rva_hex!("ped_set_metabolism_3a8").unwrap_or(0);
        t.fn_ped_set_metabolism_388_38c =
            rva_hex!("ped_set_metabolism_388_38c").unwrap_or(0);
        t.fn_inv_add_equip_item = rva_hex!("inv_add_equip_item").unwrap_or(0);
        t.fn_inv_can_carry_item = rva_hex!("inv_can_carry_item").unwrap_or(0);
        t.fn_inv_resolve_duffel_slot =
            rva_hex!("inv_resolve_duffel_slot").unwrap_or(0);
        t.fn_inv_equip_slot_direct = rva_hex!("inv_equip_slot_direct").unwrap_or(0);
        t.fn_inv_get_item_equip_slot =
            rva_hex!("inv_get_item_equip_slot").unwrap_or(0);
        t.fn_inv_lookup_catalog_item =
            rva_hex!("inv_lookup_catalog_item").unwrap_or(0);
        t.fn_set_minimap_fow_enabled =
            rva_hex!("set_minimap_fow_enabled").unwrap_or(0);
        t.fn_fow_set_layer_enabled = rva_hex!("fow_set_layer_enabled").unwrap_or(0);
        t.fn_fow_get_layer_enabled = rva_hex!("fow_get_layer_enabled").unwrap_or(0);
        t.fn_reset_minimap_fow = rva_hex!("reset_minimap_fow").unwrap_or(0);
        t.fn_get_fow_mgr = rva_hex!("get_fow_mgr").unwrap_or(0);
        t.fn_request_clip_set_by_hash =
            rva_hex!("request_clip_set_by_hash").unwrap_or(0);
        t.fn_rerequest_clip_set_by_hash =
            rva_hex!("rerequest_clip_set_by_hash").unwrap_or(0);
        t.fn_has_clip_set_loaded_by_hash =
            rva_hex!("has_clip_set_loaded_by_hash").unwrap_or(0);
        t.fn_get_ped_motion_comp = rva_hex!("get_ped_motion_comp").unwrap_or(0);
        t.fn_set_ped_movement_clipset_direct =
            rva_hex!("set_ped_movement_clipset_direct").unwrap_or(0);
        t.fn_reset_ped_movement_clipset_owner =
            rva_hex!("reset_ped_movement_clipset_owner").unwrap_or(0);
        t.fn_reset_ped_movement_clipset_full =
            rva_hex!("reset_ped_movement_clipset_full").unwrap_or(0);
        t.fn_clear_ped_motion_clipset_slot =
            rva_hex!("clear_ped_motion_clipset_slot").unwrap_or(0);
        t.fn_set_ped_clipset_blend = rva_hex!("set_ped_clipset_blend").unwrap_or(0);
        t.fn_is_clipset_valid_for_ped =
            rva_hex!("is_clipset_valid_for_ped").unwrap_or(0);
        t.fn_is_ped_protag_male = rva_hex!("is_ped_protag_male").unwrap_or(0);
        t.fn_is_ped_protag_female = rva_hex!("is_ped_protag_female").unwrap_or(0);
        t.fn_metaped_get_variations = rva_hex!("metaped_get_variations").unwrap_or(0);
        t.fn_speech_req_init = rva_hex!("speech_req_init").unwrap_or(0);
        t.fn_speech_req_set_params = rva_hex!("speech_req_set_params").unwrap_or(0);
        t.fn_speech_play_ped_direct = rva_hex!("speech_play_ped_direct").unwrap_or(0);
        t.fn_speech_req_dtor_inner = rva_hex!("speech_req_dtor_inner").unwrap_or(0);
        t.fn_speech_req_heap_free = rva_hex!("speech_req_heap_free").unwrap_or(0);
        t.fn_get_component_by_hash = rva_hex!("get_component_by_hash").unwrap_or(0);
        t.fn_play_animal_vocalization =
            rva_hex!("play_animal_vocalization").unwrap_or(0);
        t.fn_play_pain_native = rva_hex!("play_pain_native").unwrap_or(0);
        t.fn_get_ped_pain_comp = rva_hex!("get_ped_pain_comp").unwrap_or(0);
        t.fn_pain_params_init = rva_hex!("pain_params_init").unwrap_or(0);
        t.fn_play_pain_direct = rva_hex!("play_pain_direct").unwrap_or(0);
        t.fn_pain_params_free = rva_hex!("pain_params_free").unwrap_or(0);
        // Schema v24 (v3.0.1 Gap-Closure)
        t.uiapp_hash_progress = rva_hex!("uiapp_hash_progress").unwrap_or(0) as u32;
        t.uiapp_entry_progress_main =
            rva_hex!("uiapp_entry_progress_main").unwrap_or(0) as u32;
        t.uiapp_entry_from_pause =
            rva_hex!("uiapp_entry_from_pause").unwrap_or(0) as u32;
        t.metaped_cat_backpack = rva_hex!("metaped_cat_backpack").unwrap_or(0) as u32;
        t.metaped_bag_backpack_m =
            rva_hex!("metaped_bag_backpack_m").unwrap_or(0) as u32;
        t.metaped_bag_backpack_f =
            rva_hex!("metaped_bag_backpack_f").unwrap_or(0) as u32;
        t.metaped_bag_duffels = [
            rva_hex!("metaped_bag_duffel_0").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_1").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_2").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_3").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_4").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_5").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_6").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_7").unwrap_or(0) as u32,
        ];
        t.map_marker_active_id = rva_hex!("map_marker_active_id").unwrap_or(0);
        t.map_marker_pos = rva_hex!("map_marker_pos").unwrap_or(0);
        t.map_pin_alt_active = rva_hex!("map_pin_alt_active").unwrap_or(0);
        t.map_pin_alt_pos = rva_hex!("map_pin_alt_pos").unwrap_or(0);
        t.g_speech_queue_count = rva_hex!("g_speech_queue_count").unwrap_or(0);
        t.fow_mgr_hide_flag_off = rva_hex!("fow_mgr_hide_flag_off").unwrap_or(0);
        t.fow_mgr_hide_render_off = rva_hex!("fow_mgr_hide_render_off").unwrap_or(0);
        t.fow_layer_enabled_off = rva_hex!("fow_layer_enabled_off").unwrap_or(0);
        t.fow_layer_revealed_all_off =
            rva_hex!("fow_layer_revealed_all_off").unwrap_or(0);
        t.motion_clipset_owner_off =
            rva_hex!("motion_clipset_owner_off").unwrap_or(0);
        t.motion_active_clipset_off =
            rva_hex!("motion_active_clipset_off").unwrap_or(0);
        t.motion_blend_clipset_off =
            rva_hex!("motion_blend_clipset_off").unwrap_or(0);
        t.fn_launch_uiapp_by_hash_ret =
            rva_hex!("launch_uiapp_by_hash_ret").unwrap_or(0);
        t.fn_fow_is_layer_revealed_all =
            rva_hex!("fow_is_layer_revealed_all").unwrap_or(0);
        // Schema v25: 3D Bags CAT + Female Duffels/Totes + Inv GUID Offsets + Real LocoController
        t.metaped_cat_bags_3d = rva_hex!("metaped_cat_bags_3d").unwrap_or(0) as u32;
        t.metaped_cat_fannypack =
            rva_hex!("metaped_cat_fannypack").unwrap_or(0) as u32;
        t.metaped_bag_duffels_f = [
            rva_hex!("metaped_bag_duffel_f_0").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_f_1").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_f_2").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_f_3").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_f_4").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_f_5").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_f_6").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_duffel_f_7").unwrap_or(0) as u32,
        ];
        t.g_loco_manager = rva_hex!("g_loco_manager").unwrap_or(0);
        t.loco_motion_type_table_groups =
            rva_hex!("loco_motion_type_table_groups").unwrap_or(0);
        t.loco_motion_type_table_ptr =
            rva_hex!("loco_motion_type_table_ptr").unwrap_or(0);
        t.loco_mt_stairs = rva_hex!("loco_mt_stairs").unwrap_or(0) as u32;
        t.loco_mt_style_a = rva_hex!("loco_mt_style_a").unwrap_or(0) as u32;
        t.loco_mt_style_b = rva_hex!("loco_mt_style_b").unwrap_or(0) as u32;
        t.loco_mt_style_c = rva_hex!("loco_mt_style_c").unwrap_or(0) as u32;
        t.loco_mt_style_d = rva_hex!("loco_mt_style_d").unwrap_or(0) as u32;
        t.inv_item_def_off = rva_hex!("inv_item_def_off").unwrap_or(0);
        t.inv_def_hash_off = rva_hex!("inv_def_hash_off").unwrap_or(0);
        t.loco_ctrl_off = rva_hex!("loco_ctrl_off").unwrap_or(0);
        t.loco_arch_hash_off = rva_hex!("loco_arch_hash_off").unwrap_or(0);
        t.loco_arch_ptr_off = rva_hex!("loco_arch_ptr_off").unwrap_or(0);
        t.fn_get_ped_loco_comp = rva_hex!("get_ped_loco_comp").unwrap_or(0);
        t.fn_set_ped_movement_style = rva_hex!("set_ped_movement_style").unwrap_or(0);
        t.fn_reset_ped_movement_style =
            rva_hex!("reset_ped_movement_style").unwrap_or(0);
        t.fn_get_ped_movement_style = rva_hex!("get_ped_movement_style").unwrap_or(0);
        t.fn_loco_set_motion_style = rva_hex!("loco_set_motion_style").unwrap_or(0);
        t.fn_loco_reset_motion_style =
            rva_hex!("loco_reset_motion_style").unwrap_or(0);
        t.fn_loco_has_motion_type = rva_hex!("loco_has_motion_type").unwrap_or(0);
        t.fn_loco_find_motion_type = rva_hex!("loco_find_motion_type").unwrap_or(0);
        t.fn_loco_get_active_archetype =
            rva_hex!("loco_get_active_archetype").unwrap_or(0);
        t.fn_loco_refresh_archetype = rva_hex!("loco_refresh_archetype").unwrap_or(0);
        t.fn_loco_invalidate = rva_hex!("loco_invalidate").unwrap_or(0);
        // Schema v26: Direct Melee, Animal Vocal Chain, Pause-Safe Tick + DeepLink, Async Bag GUID
        t.g_is_game_paused = rva_hex!("g_is_game_paused").unwrap_or(0);
        t.inv_invalid_tx_id = rva_hex!("inv_invalid_tx_id").unwrap_or(0);
        t.uiapp_cat_missions_ch1 =
            rva_hex!("uiapp_cat_missions_ch1").unwrap_or(0) as u32;
        t.uiapp_cat_missions_card =
            rva_hex!("uiapp_cat_missions_card").unwrap_or(0) as u32;
        t.uiapp_deeplink_flags = rva_hex!("uiapp_deeplink_flags").unwrap_or(0) as u32;
        t.ped_vtable_get_speech_off =
            rva_hex!("ped_vtable_get_speech_off").unwrap_or(0);
        t.audio_ent_vtable_get_comp_mgr_off =
            rva_hex!("audio_ent_vtable_get_comp_mgr_off").unwrap_or(0);
        t.model_info_animal_audio_hash_off =
            rva_hex!("model_info_animal_audio_hash_off").unwrap_or(0);
        t.pause_safe_tick_callsite = rva_hex!("pause_safe_tick_callsite").unwrap_or(0);
        t.pause_safe_tick_orig_target =
            rva_hex!("pause_safe_tick_orig_target").unwrap_or(0);
        t.fn_task_put_ped_into_melee =
            rva_hex!("task_put_ped_into_melee").unwrap_or(0);
        t.fn_get_ped_speech_entity_direct =
            rva_hex!("get_ped_speech_entity_direct").unwrap_or(0);
        t.fn_get_component_by_hash_alt =
            rva_hex!("get_component_by_hash_alt").unwrap_or(0);
        t.fn_get_game_dat_mgr = rva_hex!("get_game_dat_mgr").unwrap_or(0);
        t.fn_game_dat_lookup_class = rva_hex!("game_dat_lookup_class").unwrap_or(0);
        t.fn_inv_lookup_item_db = rva_hex!("inv_lookup_item_db").unwrap_or(0);
        t.fn_is_game_paused = rva_hex!("is_game_paused").unwrap_or(0);
        // Schema v27: Dual-Layer 3D Bag Bodies, CHealthComponent, 3-Tier Animal Vocal, 0-Arg Scripts
        t.metaped_cat_back_gear = rva_hex!("metaped_cat_back_gear").unwrap_or(0) as u32;
        t.metaped_bag_body_backpack_f =
            rva_hex!("metaped_bag_body_backpack_f").unwrap_or(0) as u32;
        t.metaped_bag_body_backpack_f_tank =
            rva_hex!("metaped_bag_body_backpack_f_tank").unwrap_or(0) as u32;
        t.metaped_bag_body_backpack_m =
            rva_hex!("metaped_bag_body_backpack_m").unwrap_or(0) as u32;
        t.metaped_bag_body_loot = [
            rva_hex!("metaped_bag_body_loot_0").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_body_loot_1").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_body_loot_2").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_body_loot_3").unwrap_or(0) as u32,
            rva_hex!("metaped_bag_body_loot_4").unwrap_or(0) as u32,
        ];
        t.animal_vocal_ctx_default =
            rva_hex!("animal_vocal_ctx_default").unwrap_or(0) as u32;
        t.animal_vocal_engine_call =
            rva_hex!("animal_vocal_engine_call").unwrap_or(0) as u32;
        t.script_hash_standalone_0arg =
            rva_hex!("script_hash_standalone_0arg").unwrap_or(0) as u32;
        t.script_hash_photomode = rva_hex!("script_hash_photomode").unwrap_or(0) as u32;
        t.script_hash_gym = rva_hex!("script_hash_gym").unwrap_or(0) as u32;
        t.script_hash_arcade = rva_hex!("script_hash_arcade").unwrap_or(0) as u32;
        t.health_comp_cur_off = rva_hex!("health_comp_cur_off").unwrap_or(0);
        t.health_comp_max_off = rva_hex!("health_comp_max_off").unwrap_or(0);
        t.fn_get_ped_health_comp = rva_hex!("get_ped_health_comp").unwrap_or(0);
        t.fn_health_comp_set_health = rva_hex!("health_comp_set_health").unwrap_or(0);
        t.fn_health_comp_is_dead = rva_hex!("health_comp_is_dead").unwrap_or(0);
        t.fn_get_ped_speech_ent_direct =
            rva_hex!("get_ped_speech_ent_direct").unwrap_or(0);
        t.fn_speech_play_sound_hash = rva_hex!("speech_play_sound_hash").unwrap_or(0);
        // Schema v28: Character Appearance Swap, Full Base-Body Strip, 5-Layer Owned-Car Unlock,
        // Pause-Map POI Star Marker Swiss-Table, and True 6-Star Max Wanted API
        t.metaped_cat_bodyuppers =
            rva_hex!("metaped_cat_bodyuppers").unwrap_or(0) as u32;
        t.metaped_cat_bodylowers =
            rva_hex!("metaped_cat_bodylowers").unwrap_or(0) as u32;
        t.metaped_cat_bodynipples =
            rva_hex!("metaped_cat_bodynipples").unwrap_or(0) as u32;
        t.metaped_cat_bodygenitals =
            rva_hex!("metaped_cat_bodygenitals").unwrap_or(0) as u32;
        t.metaped_cat_body_lower_f_detail =
            rva_hex!("metaped_cat_body_lower_f_detail").unwrap_or(0) as u32;
        t.metaped_body_upper_root_m =
            rva_hex!("metaped_body_upper_root_m").unwrap_or(0) as u32;
        t.metaped_body_upper_root_f =
            rva_hex!("metaped_body_upper_root_f").unwrap_or(0) as u32;
        t.metaped_body_upper_protag_m =
            rva_hex!("metaped_body_upper_protag_m").unwrap_or(0) as u32;
        t.metaped_body_upper_protag_f =
            rva_hex!("metaped_body_upper_protag_f").unwrap_or(0) as u32;
        t.metaped_body_lower_root_m =
            rva_hex!("metaped_body_lower_root_m").unwrap_or(0) as u32;
        t.metaped_body_lower_root_f =
            rva_hex!("metaped_body_lower_root_f").unwrap_or(0) as u32;
        t.metaped_body_lower_bare_m =
            rva_hex!("metaped_body_lower_bare_m").unwrap_or(0) as u32;
        t.metaped_body_lower_bare_f =
            rva_hex!("metaped_body_lower_bare_f").unwrap_or(0) as u32;
        t.metaped_body_lower_protag_m =
            rva_hex!("metaped_body_lower_protag_m").unwrap_or(0) as u32;
        t.metaped_body_lower_protag_f =
            rva_hex!("metaped_body_lower_protag_f").unwrap_or(0) as u32;
        t.metaped_body_nipples_f =
            rva_hex!("metaped_body_nipples_f").unwrap_or(0) as u32;
        t.metaped_body_nipples_f_base =
            rva_hex!("metaped_body_nipples_f_base").unwrap_or(0) as u32;
        t.g_map_marker_mgr = rva_hex!("g_map_marker_mgr").unwrap_or(0);
        t.max_wanted_points = rva_hex!("max_wanted_points").unwrap_or(0);
        t.wanted_max_points_cap = rva_hex!("wanted_max_points_cap").unwrap_or(0);
        t.entity_model_info_off = rva_hex!("entity_model_info_off").unwrap_or(0);
        t.model_info_hash64_off = rva_hex!("model_info_hash64_off").unwrap_or(0);
        t.model_info_filed_hash_off =
            rva_hex!("model_info_filed_hash_off").unwrap_or(0);
        t.outfit_record_lod_off = rva_hex!("outfit_record_lod_off").unwrap_or(0);
        t.outfit_record_token_off = rva_hex!("outfit_record_token_off").unwrap_or(0);
        t.veh_entry_state_off = rva_hex!("veh_entry_state_off").unwrap_or(0);
        t.veh_door_lock_bitset_off =
            rva_hex!("veh_door_lock_bitset_off").unwrap_or(0);
        t.veh_door_lock_override_off =
            rva_hex!("veh_door_lock_override_off").unwrap_or(0);
        t.veh_door_lock_flags61_off =
            rva_hex!("veh_door_lock_flags61_off").unwrap_or(0);
        t.veh_door_lock_flags62_off =
            rva_hex!("veh_door_lock_flags62_off").unwrap_or(0);
        t.veh_door_lock_flags63_off =
            rva_hex!("veh_door_lock_flags63_off").unwrap_or(0);
        t.veh_seat_mgr_flags10_off =
            rva_hex!("veh_seat_mgr_flags10_off").unwrap_or(0);
        t.veh_seat_mgr_flags14_off =
            rva_hex!("veh_seat_mgr_flags14_off").unwrap_or(0);
        t.veh_seat_mgr_block_entry_off =
            rva_hex!("veh_seat_mgr_block_entry_off").unwrap_or(0);
        t.veh_seat_mgr_excl_driver_off =
            rva_hex!("veh_seat_mgr_excl_driver_off").unwrap_or(0);
        t.veh_var_comp_flags_off = rva_hex!("veh_var_comp_flags_off").unwrap_or(0);
        t.veh_tracker_arr_count_off =
            rva_hex!("veh_tracker_arr_count_off").unwrap_or(0);
        t.veh_tracker_arr_ptr_off = rva_hex!("veh_tracker_arr_ptr_off").unwrap_or(0);
        t.veh_tracker_entry_stride =
            rva_hex!("veh_tracker_entry_stride").unwrap_or(0);
        t.veh_tracker_entry_flags_off =
            rva_hex!("veh_tracker_entry_flags_off").unwrap_or(0);
        t.map_marker_groups_count_off =
            rva_hex!("map_marker_groups_count_off").unwrap_or(0);
        t.map_marker_groups_ptr_off =
            rva_hex!("map_marker_groups_ptr_off").unwrap_or(0);
        t.map_marker_group_stride = rva_hex!("map_marker_group_stride").unwrap_or(0);
        t.map_marker_bucket_stride =
            rva_hex!("map_marker_bucket_stride").unwrap_or(0);
        t.map_marker_entries_off = rva_hex!("map_marker_entries_off").unwrap_or(0);
        t.map_marker_entry_stride = rva_hex!("map_marker_entry_stride").unwrap_or(0);
        t.map_marker_count_off = rva_hex!("map_marker_count_off").unwrap_or(0);
        t.map_marker_max_entries = rva_hex!("map_marker_max_entries").unwrap_or(0);
        t.ped_factory_callsite_1 = rva_hex!("ped_factory_callsite_1").unwrap_or(0);
        t.ped_factory_callsite_2 = rva_hex!("ped_factory_callsite_2").unwrap_or(0);
        t.ped_factory_orig_target = rva_hex!("ped_factory_orig_target").unwrap_or(0);
        t.dress_ped_callsite_1 = rva_hex!("dress_ped_callsite_1").unwrap_or(0);
        t.dress_ped_callsite_2 = rva_hex!("dress_ped_callsite_2").unwrap_or(0);
        t.dress_ped_callsite_3 = rva_hex!("dress_ped_callsite_3").unwrap_or(0);
        t.dress_ped_callsite_4 = rva_hex!("dress_ped_callsite_4").unwrap_or(0);
        t.dress_ped_callsite_5 = rva_hex!("dress_ped_callsite_5").unwrap_or(0);
        t.dress_ped_callsite_6 = rva_hex!("dress_ped_callsite_6").unwrap_or(0);
        t.dress_ped_orig_target = rva_hex!("dress_ped_orig_target").unwrap_or(0);
        t.session_reset_callsite_1 =
            rva_hex!("session_reset_callsite_1").unwrap_or(0);
        t.session_reset_callsite_2 =
            rva_hex!("session_reset_callsite_2").unwrap_or(0);
        t.session_reset_orig_target =
            rva_hex!("session_reset_orig_target").unwrap_or(0);
        t.fn_get_model_look_appearance =
            rva_hex!("get_model_look_appearance").unwrap_or(0);
        t.fn_is_model_and_look_loaded =
            rva_hex!("is_model_and_look_loaded").unwrap_or(0);
        t.fn_request_model_and_look_async =
            rva_hex!("request_model_and_look_async").unwrap_or(0);
        t.fn_is_stream_req_loaded = rva_hex!("is_stream_req_loaded").unwrap_or(0);
        t.fn_resolve_stream_req_look =
            rva_hex!("resolve_stream_req_look").unwrap_or(0);
        t.fn_pin_outfit_record = rva_hex!("pin_outfit_record").unwrap_or(0);
        t.fn_stream_req_dtor = rva_hex!("stream_req_dtor").unwrap_or(0);
        t.fn_stream_look_for_model =
            rva_hex!("stream_look_for_model").unwrap_or(0);
        t.fn_lookup_outfit_record = rva_hex!("lookup_outfit_record").unwrap_or(0);
        t.fn_dress_existing_ped = rva_hex!("dress_existing_ped").unwrap_or(0);
        t.fn_session_reset = rva_hex!("session_reset").unwrap_or(0);
        t.fn_composer_alloc = rva_hex!("composer_alloc").unwrap_or(0);
        t.fn_composer_clear = rva_hex!("composer_clear").unwrap_or(0);
        t.fn_composer_add_look = rva_hex!("composer_add_look").unwrap_or(0);
        t.fn_composer_read_entry = rva_hex!("composer_read_entry").unwrap_or(0);
        t.fn_composer_release = rva_hex!("composer_release").unwrap_or(0);
        t.fn_veh_set_doors_locked_direct =
            rva_hex!("veh_set_doors_locked_direct").unwrap_or(0);
        t.fn_veh_door_lock_set_state =
            rva_hex!("veh_door_lock_set_state").unwrap_or(0);
        t.fn_veh_clear_exclusive_drivers =
            rva_hex!("veh_clear_exclusive_drivers").unwrap_or(0);
        t.fn_set_max_wanted_level = rva_hex!("set_max_wanted_level").unwrap_or(0);
        t.fn_wanted_points_for_level =
            rva_hex!("wanted_points_for_level").unwrap_or(0);
        t.fn_wanted_level_for_points =
            rva_hex!("wanted_level_for_points").unwrap_or(0);
        // Schema v29: Real Story Mission Replay Launcher
        t.ui_event_channel_feed =
            rva_hex!("ui_event_channel_feed").unwrap_or(0) as u32;
        t.ui_event_confirm_yes =
            rva_hex!("ui_event_confirm_yes").unwrap_or(0) as u32;
        t.stat_base_highest_medal =
            rva_hex!("stat_base_highest_medal").unwrap_or(0) as u32;
        t.uiapp_cat_missions_ch2 =
            rva_hex!("uiapp_cat_missions_ch2").unwrap_or(0) as u32;
        t.uiapp_cat_missions_ch3 =
            rva_hex!("uiapp_cat_missions_ch3").unwrap_or(0) as u32;
        t.uiapp_cat_missions_ch4 =
            rva_hex!("uiapp_cat_missions_ch4").unwrap_or(0) as u32;
        t.uiapp_cat_missions_ch5 =
            rva_hex!("uiapp_cat_missions_ch5").unwrap_or(0) as u32;
        t.mission_gate_prolo = rva_hex!("mission_gate_prolo").unwrap_or(0) as u32;
        t.mission_gate_chase = rva_hex!("mission_gate_chase").unwrap_or(0) as u32;
        t.mission_gate_ch2 = rva_hex!("mission_gate_ch2").unwrap_or(0) as u32;
        t.mission_gate_ch3 = rva_hex!("mission_gate_ch3").unwrap_or(0) as u32;
        t.mission_gate_ch4 = rva_hex!("mission_gate_ch4").unwrap_or(0) as u32;
        t.mission_gate_ch5 = rva_hex!("mission_gate_ch5").unwrap_or(0) as u32;
        t.fn_launch_uiapp_queued = rva_hex!("launch_uiapp_queued").unwrap_or(0);
        t.fn_launch_uiapp_with_deeplink_ret =
            rva_hex!("launch_uiapp_with_deeplink_ret").unwrap_or(0);
        t.fn_launch_uiapp_with_deeplink_bool =
            rva_hex!("launch_uiapp_with_deeplink_bool").unwrap_or(0);
        t.fn_close_pause_menu = rva_hex!("close_pause_menu").unwrap_or(0);
        t.fn_stat_id_is_unlocked_mission =
            rva_hex!("stat_id_is_unlocked_mission").unwrap_or(0);
        t.fn_get_mission_replay_flags =
            rva_hex!("get_mission_replay_flags").unwrap_or(0);
        t.fn_ui_events_is_pending = rva_hex!("ui_events_is_pending").unwrap_or(0);
        t.fn_mission_is_flag_set = rva_hex!("mission_is_flag_set").unwrap_or(0);
        // Schema v30: Direct In-VM Story Mission Replay Invocation
        t.g_scr_type_map_cap = rva_hex!("g_scr_type_map_cap").unwrap_or(0);
        t.g_scr_type_map_ptr = rva_hex!("g_scr_type_map_ptr").unwrap_or(0);
        t.scr_prog_hash_imp01 = rva_hex!("scr_prog_hash_imp01").unwrap_or(0) as u32;
        t.scr_prog_hash_imp03 = rva_hex!("scr_prog_hash_imp03").unwrap_or(0) as u32;
        t.scr_type_id_mission_replay =
            rva_hex!("scr_type_id_mission_replay").unwrap_or(0) as u32;
        t.scr_pc_story_tick_steady =
            rva_hex!("scr_pc_story_tick_steady").unwrap_or(0) as u32;
        t.scr_pc_resolve_mission_guid =
            rva_hex!("scr_pc_resolve_mission_guid").unwrap_or(0) as u32;
        t.scr_pc_start_replay_movenext =
            rva_hex!("scr_pc_start_replay_movenext").unwrap_or(0) as u32;
        t.scr_thread_tick_cb_handle =
            rva_hex!("scr_thread_tick_cb_handle").unwrap_or(0);
        t.scr_prog_types_ptr = rva_hex!("scr_prog_types_ptr").unwrap_or(0);
        t.scr_prog_imports_cnt = rva_hex!("scr_prog_imports_cnt").unwrap_or(0);
        t.scr_prog_imports_ptr = rva_hex!("scr_prog_imports_ptr").unwrap_or(0);
        t.fn_scr_vm_switch_thread = rva_hex!("scr_vm_switch_thread").unwrap_or(0);
        t.fn_scr_vm_restore_thread = rva_hex!("scr_vm_restore_thread").unwrap_or(0);
        t.fn_scr_gc_handle_resolve = rva_hex!("scr_gc_handle_resolve").unwrap_or(0);
        t.fn_scr_vm_invoke_method = rva_hex!("scr_vm_invoke_method").unwrap_or(0);
        t.fn_scr_thread_find_by_id = rva_hex!("scr_thread_find_by_id").unwrap_or(0);
        t.veh_mod_comp_plate_text_off =
            rva_hex!("veh_mod_comp_plate_text_off").unwrap_or(0);
        t.veh_mod_comp_plate_dirty_off =
            rva_hex!("veh_mod_comp_plate_dirty_off").unwrap_or(0);
        t.veh_vis_comp_owner_off = rva_hex!("veh_vis_comp_owner_off").unwrap_or(0);
        t.fn_get_veh_visual_comp = rva_hex!("get_veh_visual_comp").unwrap_or(0);
        t.fn_get_veh_mod_comp = rva_hex!("get_veh_mod_comp").unwrap_or(0);
        t.fn_get_veh_plate_data = rva_hex!("get_veh_plate_data").unwrap_or(0);
        t.fn_veh_plate_set_string = rva_hex!("veh_plate_set_string").unwrap_or(0);
        t.fn_veh_plate_rebuild = rva_hex!("veh_plate_rebuild").unwrap_or(0);
        t.fn_veh_plate_sync_all_cse = rva_hex!("veh_plate_sync_all_cse").unwrap_or(0);
        t.fn_veh_plate_get_text = rva_hex!("veh_plate_get_text").unwrap_or(0);
        t.fn_veh_plate_attr_query_init =
            rva_hex!("veh_plate_attr_query_init").unwrap_or(0);
        t.fn_veh_mod_comp_find_attr = rva_hex!("veh_mod_comp_find_attr").unwrap_or(0);
        t.fn_veh_mod_comp_remove_item =
            rva_hex!("veh_mod_comp_remove_item").unwrap_or(0);
        t.fn_veh_randomize_plate_direct =
            rva_hex!("veh_randomize_plate_direct").unwrap_or(0);
        t.water_manager_ptr = rva_hex!("water_manager_ptr").unwrap_or(0);
        t.water_level_vfx = rva_hex!("water_level_vfx").unwrap_or(0);
        // Schema v31: Exact `CVehicleModelInfo::m_vehicleClass` + `CWeaponInfoData` Categories
        t.model_info_veh_class = rva_hex!("model_info_veh_class").unwrap_or(0);
        t.wep_data_group_off = rva_hex!("wep_data_group_off").unwrap_or(0);
        t.wep_data_type_off = rva_hex!("wep_data_type_off").unwrap_or(0);
        t.wep_data_flags_off = rva_hex!("wep_data_flags_off").unwrap_or(0);
        t.wep_group_pistol = rva_hex!("wep_group_pistol").unwrap_or(0) as u32;
        t.wep_group_revolver = rva_hex!("wep_group_revolver").unwrap_or(0) as u32;
        t.wep_group_stungun = rva_hex!("wep_group_stungun").unwrap_or(0) as u32;
        t.wep_group_smg = rva_hex!("wep_group_smg").unwrap_or(0) as u32;
        t.wep_group_rifle = rva_hex!("wep_group_rifle").unwrap_or(0) as u32;
        t.wep_group_sniper = rva_hex!("wep_group_sniper").unwrap_or(0) as u32;
        t.wep_group_mg = rva_hex!("wep_group_mg").unwrap_or(0) as u32;
        t.wep_group_repeater = rva_hex!("wep_group_repeater").unwrap_or(0) as u32;
        t.wep_group_shotgun = rva_hex!("wep_group_shotgun").unwrap_or(0) as u32;
        t.wep_group_heavy = rva_hex!("wep_group_heavy").unwrap_or(0) as u32;
        t.wep_group_launcher = rva_hex!("wep_group_launcher").unwrap_or(0) as u32;
        t.wep_group_thrown = rva_hex!("wep_group_thrown").unwrap_or(0) as u32;
        t.wep_group_bow = rva_hex!("wep_group_bow").unwrap_or(0) as u32;
        t.wep_group_melee = rva_hex!("wep_group_melee").unwrap_or(0) as u32;
        t.wep_group_unarmed = rva_hex!("wep_group_unarmed").unwrap_or(0) as u32;
        // Schema v32 (v3.1.3): Motorbike Seatbelt (`SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE` core)
        t.fn_set_ped_can_be_knocked_off_vehicle =
            rva_hex!("set_ped_can_be_knocked_off_vehicle").unwrap_or(0);
        // Schema v33 (v3.1.4): Native Vehicle Camera Auto-Center & Standalone Co-Op Vehicle Creation
        t.veh_cam_autocenter_base = rva_hex!("veh_cam_autocenter_base").unwrap_or(0);
        t.veh_cam_autocenter_air = rva_hex!("veh_cam_autocenter_air").unwrap_or(0);
        t.fn_veh_params_ctor = rva_hex!("veh_params_ctor").unwrap_or(0);
        t.fn_veh_params_dtor = rva_hex!("veh_params_dtor").unwrap_or(0);
        // Schema v34 (v3.1.4): Explicit-Slot Cash & Zero-Leak Co-Op Entity Teardown
        t.cash_safe_slot = rva_hex!("cash_safe_slot").unwrap_or(0) as u32;
        t.cash_holding_slot = rva_hex!("cash_holding_slot").unwrap_or(0) as u32;
        t.cash_atm_alt_slot = rva_hex!("cash_atm_alt_slot").unwrap_or(0) as u32;
        t.inv_empty_guid = rva_hex!("inv_empty_guid").unwrap_or(0);
        t.fn_inv_lookup_slot_def = rva_hex!("inv_lookup_slot_def").unwrap_or(0);
        t.fn_inv_find_slots_for_item =
            rva_hex!("inv_find_slots_for_item").unwrap_or(0);
        t.fn_inv_get_root_guid = rva_hex!("inv_get_root_guid").unwrap_or(0);
        t.fn_inv_add_req_ctor = rva_hex!("inv_add_req_ctor").unwrap_or(0);
        t.fn_inv_submit_single_req = rva_hex!("inv_submit_single_req").unwrap_or(0);
        t.fn_inv_add_req_dtor = rva_hex!("inv_add_req_dtor").unwrap_or(0);
        t.fn_destroy_vehicle_now = rva_hex!("destroy_vehicle_now").unwrap_or(0);
        t.fn_destroy_ped_deferred = rva_hex!("destroy_ped_deferred").unwrap_or(0);
        t.fn_delete_vehicle_helper = rva_hex!("delete_vehicle_helper").unwrap_or(0);
        // Schema v36 (v3.1.6): Sky Color (`CTimeCycle`), Wind Speed/Dir (`CWind`) & 3 extra ambient ped hooks
        t.wind_base_speed = rva_hex!("wind_base_speed").unwrap_or(0);
        t.wind_base_dir_deg = rva_hex!("wind_base_dir_deg").unwrap_or(0);
        t.wind_gust_force = rva_hex!("wind_gust_force").unwrap_or(0);
        t.wind_speed_override = rva_hex!("wind_speed_override").unwrap_or(0);
        t.wind_speed_override_active =
            rva_hex!("wind_speed_override_active").unwrap_or(0);
        t.wind_dir_override_vec4 = rva_hex!("wind_dir_override_vec4").unwrap_or(0);
        t.wind_dir_override_active =
            rva_hex!("wind_dir_override_active").unwrap_or(0);
        t.tc_keyframe_buf_a = rva_hex!("tc_keyframe_buf_a").unwrap_or(0);
        t.tc_keyframe_buf_b = rva_hex!("tc_keyframe_buf_b").unwrap_or(0);
        t.sky_rayleigh_rgb_off = rva_hex!("sky_rayleigh_rgb_off").unwrap_or(0);
        t.sky_mie_scat_rgb_off = rva_hex!("sky_mie_scat_rgb_off").unwrap_or(0);
        t.sky_tint1_rgb_off = rva_hex!("sky_tint1_rgb_off").unwrap_or(0);
        t.sky_tint2_rgb_off = rva_hex!("sky_tint2_rgb_off").unwrap_or(0);
        t.sky_tint3_rgb_off = rva_hex!("sky_tint3_rgb_off").unwrap_or(0);
        t.sky_night1_rgb_off = rva_hex!("sky_night1_rgb_off").unwrap_or(0);
        t.sky_night2_rgb_off = rva_hex!("sky_night2_rgb_off").unwrap_or(0);
        t.sky_moon_rgb_off = rva_hex!("sky_moon_rgb_off").unwrap_or(0);
        t.sky_tc_apply_callsite = rva_hex!("sky_tc_apply_callsite").unwrap_or(0);
        t.sky_tc_apply_orig_target =
            rva_hex!("sky_tc_apply_orig_target").unwrap_or(0);
        t.rainbo_ped_ambient_callsite_5 =
            rva_hex!("rainbo_ped_ambient_callsite_5").unwrap_or(0);
        t.rainbo_ped_ambient_callsite_6 =
            rva_hex!("rainbo_ped_ambient_callsite_6").unwrap_or(0);
        t.rainbo_ped_inline_callsite =
            rva_hex!("rainbo_ped_inline_callsite").unwrap_or(0);
        t.rainbo_ped_inline_orig_target =
            rva_hex!("rainbo_ped_inline_orig_target").unwrap_or(0);
        t.fn_set_wind_speed = rva_hex!("set_wind_speed")
            .or_else(|| rva_hex!("fn_set_wind_speed"))
            .unwrap_or(0);
        // Schema v37 functions (Native Ped Height Scale Readback & Override)
        t.fn_ped_get_scale_metab = rva_hex!("ped_get_scale_metab")
            .or_else(|| rva_hex!("fn_ped_get_scale_metab"))
            .unwrap_or(0);
        t.fn_ped_set_scale_override = rva_hex!("ped_set_scale_override")
            .or_else(|| rva_hex!("fn_ped_set_scale_override"))
            .unwrap_or(0);
        t.fn_ped_clear_scale_override = rva_hex!("ped_clear_scale_override")
            .or_else(|| rva_hex!("fn_ped_clear_scale_override"))
            .unwrap_or(0);
        // Schema v38 functions (True Aimbot Camera Aim, Orbit Controller, Head Bone World Pos, Persistent RPG Attribute Ranks)
        t.fn_cam_set_world_heading_and_pitch =
            rva_hex!("cam_set_world_heading_and_pitch")
                .or_else(|| rva_hex!("fn_cam_set_world_heading_and_pitch"))
                .unwrap_or(0);
        t.fn_cam_has_orbit = rva_hex!("cam_has_orbit")
            .or_else(|| rva_hex!("fn_cam_has_orbit"))
            .unwrap_or(0);
        t.fn_cam_get_orbit = rva_hex!("cam_get_orbit")
            .or_else(|| rva_hex!("fn_cam_get_orbit"))
            .unwrap_or(0);
        t.fn_cam_orbit_set_angles = rva_hex!("cam_orbit_set_angles")
            .or_else(|| rva_hex!("fn_cam_orbit_set_angles"))
            .unwrap_or(0);
        t.fn_ped_get_skeleton = rva_hex!("ped_get_skeleton")
            .or_else(|| rva_hex!("fn_ped_get_skeleton"))
            .unwrap_or(0);
        t.fn_skel_get_bone_obj_mtx = rva_hex!("skel_get_bone_obj_mtx")
            .or_else(|| rva_hex!("fn_skel_get_bone_obj_mtx"))
            .unwrap_or(0);
        t.fn_protag_set_attr_rank = rva_hex!("protag_set_attr_rank")
            .or_else(|| rva_hex!("fn_protag_set_attr_rank"))
            .unwrap_or(0);
        t.fn_ped_set_attr_rank = rva_hex!("ped_set_attr_rank")
            .or_else(|| rva_hex!("fn_ped_set_attr_rank"))
            .unwrap_or(0);
        t.fn_ped_get_attr_obj = rva_hex!("ped_get_attr_obj")
            .or_else(|| rva_hex!("fn_ped_get_attr_obj"))
            .unwrap_or(0);
        // Schema v39 functions & offsets (`#578`: Combat Unlock, Protected NPCs, Native First-Person Camera)
        t.fn_get_player_info_comp = rva_hex!("get_player_info_comp")
            .or_else(|| rva_hex!("fn_get_player_info_comp"))
            .unwrap_or(0);
        t.fn_set_damage_proof_reset_flag = rva_hex!("set_damage_proof_reset_flag")
            .or_else(|| rva_hex!("fn_set_damage_proof_reset_flag"))
            .unwrap_or(0);
        t.fn_set_entity_invincible_reset = rva_hex!("set_entity_invincible_reset")
            .or_else(|| rva_hex!("fn_set_entity_invincible_reset"))
            .unwrap_or(0);
        t.fn_get_ped_slot25_comp = rva_hex!("get_ped_slot25_comp")
            .or_else(|| rva_hex!("fn_get_ped_slot25_comp"))
            .unwrap_or(0);
        t.fn_get_cam_view_mode_safe = rva_hex!("get_cam_view_mode_safe")
            .or_else(|| rva_hex!("fn_get_cam_view_mode_safe"))
            .unwrap_or(0);
        t.fn_set_cam_view_mode = rva_hex!("set_cam_view_mode")
            .or_else(|| rva_hex!("fn_set_cam_view_mode"))
            .unwrap_or(0);
        t.fn_get_first_person_cam = rva_hex!("get_first_person_cam")
            .or_else(|| rva_hex!("fn_get_first_person_cam"))
            .unwrap_or(0);
        t.fn_get_cam_fp_settings = rva_hex!("get_cam_fp_settings")
            .or_else(|| rva_hex!("fn_get_cam_fp_settings"))
            .unwrap_or(0);
        t.fn_is_fp_view_mode = rva_hex!("is_fp_view_mode")
            .or_else(|| rva_hex!("fn_is_fp_view_mode"))
            .unwrap_or(0);
        t.dp_comp_reset_flags_off = rva_hex!("dp_comp_reset_flags_off").unwrap_or(0);
        t.cam_dir_fp_allowed_off = rva_hex!("cam_dir_fp_allowed_off").unwrap_or(0);
        t.cam_dir_fp_avail_off = rva_hex!("cam_dir_fp_avail_off").unwrap_or(0);
        t.cam_dir_fp_active_off = rva_hex!("cam_dir_fp_active_off").unwrap_or(0);
        t.cam_vm_cur_off = rva_hex!("cam_vm_cur_off").unwrap_or(0);
        t.cam_vm_prev_off = rva_hex!("cam_vm_prev_off").unwrap_or(0);
        t.cam_vm_tp_dist_off = rva_hex!("cam_vm_tp_dist_off").unwrap_or(0);
        t.cam_fp_settings_block_off =
            rva_hex!("cam_fp_settings_block_off").unwrap_or(0);
        // Schema v40 (`#601`: Co-Op v3 ped locomotion, bullet tracers & vehicle seat readback)
        t.fn_task_go_straight_to_coord = rva_hex!("task_go_straight_to_coord")
            .or_else(|| rva_hex!("fn_task_go_straight_to_coord"))
            .unwrap_or(0);
        t.fn_task_go_straight_to_coord_real = rva_hex!("task_go_straight_to_coord_real")
            .or_else(|| rva_hex!("fn_task_go_straight_to_coord_real"))
            .unwrap_or(0);
        t.fn_task_go_to_coord_while_aiming_at_coord =
            rva_hex!("task_go_to_coord_while_aiming_at_coord")
                .or_else(|| rva_hex!("fn_task_go_to_coord_while_aiming_at_coord"))
                .unwrap_or(0);
        t.fn_task_go_to_coord_simple = rva_hex!("task_go_to_coord_simple")
            .or_else(|| rva_hex!("fn_task_go_to_coord_simple"))
            .unwrap_or(0);
        t.fn_task_jump = rva_hex!("task_jump")
            .or_else(|| rva_hex!("fn_task_jump"))
            .unwrap_or(0);
        t.fn_task_vehicle_aim_at_coord = rva_hex!("task_vehicle_aim_at_coord")
            .or_else(|| rva_hex!("fn_task_vehicle_aim_at_coord"))
            .unwrap_or(0);
        t.fn_task_vehicle_shoot_at_coord = rva_hex!("task_vehicle_shoot_at_coord")
            .or_else(|| rva_hex!("fn_task_vehicle_shoot_at_coord"))
            .unwrap_or(0);
        t.fn_set_ped_desired_move_blend = rva_hex!("set_ped_desired_move_blend")
            .or_else(|| rva_hex!("fn_set_ped_desired_move_blend"))
            .unwrap_or(0);
        t.fn_shoot_bullet_between_coords = rva_hex!("shoot_bullet_between_coords")
            .or_else(|| rva_hex!("fn_shoot_bullet_between_coords"))
            .unwrap_or(0);
        t.fn_veh_get_ped_seat_idx = rva_hex!("veh_get_ped_seat_idx")
            .or_else(|| rva_hex!("fn_veh_get_ped_seat_idx"))
            .unwrap_or(0);
        t.fn_veh_get_max_seats = rva_hex!("veh_get_max_seats")
            .or_else(|| rva_hex!("fn_veh_get_max_seats"))
            .unwrap_or(0);
        t.fn_veh_get_ped_in_seat = rva_hex!("veh_get_ped_in_seat")
            .or_else(|| rva_hex!("fn_veh_get_ped_in_seat"))
            .unwrap_or(0);
        t.veh_seat_mgr_driver_seat_off = rva_hex!("veh_seat_mgr_driver_seat_off").unwrap_or(0);
        t.veh_seat_mgr_max_seat_off = rva_hex!("veh_seat_mgr_max_seat_off").unwrap_or(0);

        // Schema v41 (v3.2.2: Hold Crouch -> Prone, Door/Vault System, Hidden Vehicle Mods / 4th Kit,
        // Unlimited Multi-Part Dismemberment, and MetaPed Pure-Detail Slot Guard)
        t.g_player_info_tunables = rva_hex!("g_player_info_tunables").unwrap_or(0);
        t.fn_set_ped_stance_012 = rva_hex!("set_ped_stance_012")
            .or_else(|| rva_hex!("fn_set_ped_stance_012"))
            .unwrap_or(0);
        t.fn_loco_set_stand = rva_hex!("loco_set_stand")
            .or_else(|| rva_hex!("fn_loco_set_stand"))
            .unwrap_or(0);
        t.fn_loco_set_crouch = rva_hex!("loco_set_crouch")
            .or_else(|| rva_hex!("fn_loco_set_crouch"))
            .unwrap_or(0);
        t.fn_loco_set_prone = rva_hex!("loco_set_prone")
            .or_else(|| rva_hex!("fn_loco_set_prone"))
            .unwrap_or(0);
        t.fn_can_ped_go_prone = rva_hex!("can_ped_go_prone")
            .or_else(|| rva_hex!("fn_can_ped_go_prone"))
            .unwrap_or(0);
        t.fn_loco_set_stance_all = rva_hex!("loco_set_stance_all")
            .or_else(|| rva_hex!("fn_loco_set_stance_all"))
            .unwrap_or(0);
        t.fn_can_ped_enter_stance = rva_hex!("can_ped_enter_stance")
            .or_else(|| rva_hex!("fn_can_ped_enter_stance"))
            .unwrap_or(0);
        t.fn_get_door_comp = rva_hex!("get_door_comp")
            .or_else(|| rva_hex!("fn_get_door_comp"))
            .unwrap_or(0);
        t.fn_door_set_flag_layer = rva_hex!("door_set_flag_layer")
            .or_else(|| rva_hex!("fn_door_set_flag_layer"))
            .unwrap_or(0);
        t.fn_door_set_open_ratio = rva_hex!("door_set_open_ratio")
            .or_else(|| rva_hex!("fn_door_set_open_ratio"))
            .unwrap_or(0);
        t.fn_door_comp_set_open_ratio = rva_hex!("door_comp_set_open_ratio")
            .or_else(|| rva_hex!("fn_door_comp_set_open_ratio"))
            .unwrap_or(0);
        t.fn_door_comp_swing_away = rva_hex!("door_comp_swing_away")
            .or_else(|| rva_hex!("fn_door_comp_swing_away"))
            .unwrap_or(0);
        t.fn_door_comp_get_open_ratio = rva_hex!("door_comp_get_open_ratio")
            .or_else(|| rva_hex!("fn_door_comp_get_open_ratio"))
            .unwrap_or(0);
        t.fn_get_closest_door_entity = rva_hex!("get_closest_door_entity")
            .or_else(|| rva_hex!("fn_get_closest_door_entity"))
            .unwrap_or(0);
        t.g_door_reg_cap = rva_hex!("g_door_reg_cap").unwrap_or(0);
        t.g_door_reg_count = rva_hex!("g_door_reg_count").unwrap_or(0);
        t.g_door_reg_ptr = rva_hex!("g_door_reg_ptr").unwrap_or(0);
        t.fn_door_reg_set_locked = rva_hex!("door_reg_set_locked")
            .or_else(|| rva_hex!("fn_door_reg_set_locked"))
            .unwrap_or(0);
        t.fn_get_veh_mod_kit_hash = rva_hex!("get_veh_mod_kit_hash")
            .or_else(|| rva_hex!("fn_get_veh_mod_kit_hash"))
            .unwrap_or(0);
        t.fn_apply_veh_mod_item_by_hash = rva_hex!("apply_veh_mod_item_by_hash")
            .or_else(|| rva_hex!("fn_apply_veh_mod_item_by_hash"))
            .unwrap_or(0);
        t.fn_veh_mod_comp_apply_item = rva_hex!("veh_mod_comp_apply_item")
            .or_else(|| rva_hex!("fn_veh_mod_comp_apply_item"))
            .unwrap_or(0);
        t.fn_remove_veh_mod_item_by_hash = rva_hex!("remove_veh_mod_item_by_hash")
            .or_else(|| rva_hex!("fn_remove_veh_mod_item_by_hash"))
            .unwrap_or(0);
        t.fn_get_veh_kit_preset_items = rva_hex!("get_veh_kit_preset_items")
            .or_else(|| rva_hex!("fn_get_veh_kit_preset_items"))
            .unwrap_or(0);
        t.fn_get_veh_kit_preset_items_inner = rva_hex!("get_veh_kit_preset_items_inner")
            .or_else(|| rva_hex!("fn_get_veh_kit_preset_items_inner"))
            .unwrap_or(0);
        t.fn_has_veh_mod_tag = rva_hex!("has_veh_mod_tag")
            .or_else(|| rva_hex!("fn_has_veh_mod_tag"))
            .unwrap_or(0);
        t.fn_get_veh_installed_mods = rva_hex!("get_veh_installed_mods")
            .or_else(|| rva_hex!("fn_get_veh_installed_mods"))
            .unwrap_or(0);
        t.fn_get_veh_installed_mod_cats = rva_hex!("get_veh_installed_mod_cats")
            .or_else(|| rva_hex!("fn_get_veh_installed_mod_cats"))
            .unwrap_or(0);
        t.fn_get_veh_extra_comp_inline = rva_hex!("get_veh_extra_comp_inline")
            .or_else(|| rva_hex!("fn_get_veh_extra_comp_inline"))
            .unwrap_or(0);
        t.g_dismember_mgr = rva_hex!("g_dismember_mgr").unwrap_or(0);
        t.fn_apply_ped_dismemberment = rva_hex!("apply_ped_dismemberment")
            .or_else(|| rva_hex!("fn_apply_ped_dismemberment"))
            .unwrap_or(0);
        t.fn_dismember_req_init = rva_hex!("dismember_req_init")
            .or_else(|| rva_hex!("fn_dismember_req_init"))
            .unwrap_or(0);
        t.fn_dismember_req_add_limb = rva_hex!("dismember_req_add_limb")
            .or_else(|| rva_hex!("fn_dismember_req_add_limb"))
            .unwrap_or(0);
        t.fn_get_ped_dismember_mask = rva_hex!("get_ped_dismember_mask")
            .or_else(|| rva_hex!("fn_get_ped_dismember_mask"))
            .unwrap_or(0);
        t.fn_set_ped_dismember_mask = rva_hex!("set_ped_dismember_mask")
            .or_else(|| rva_hex!("fn_set_ped_dismember_mask"))
            .unwrap_or(0);
        t.fn_can_ped_be_dismembered = rva_hex!("can_ped_be_dismembered")
            .or_else(|| rva_hex!("fn_can_ped_be_dismembered"))
            .unwrap_or(0);
        t.fn_get_ped_damage_comp_by_id = rva_hex!("get_ped_damage_comp_by_id")
            .or_else(|| rva_hex!("fn_get_ped_damage_comp_by_id"))
            .unwrap_or(0);
        t.fn_get_ped_weapon_comp = rva_hex!("get_ped_weapon_comp")
            .or_else(|| rva_hex!("fn_get_ped_weapon_comp"))
            .unwrap_or(0);
        t.fn_get_game_time_ms = rva_hex!("get_game_time_ms")
            .or_else(|| rva_hex!("fn_get_game_time_ms"))
            .unwrap_or(0);
        t.g_game_time_ms = rva_hex!("g_game_time_ms").unwrap_or(0);
        t.fn_get_ms_since_death = rva_hex!("get_ms_since_death")
            .or_else(|| rva_hex!("fn_get_ms_since_death"))
            .unwrap_or(0);
        t.g_dismember_thresh_limb = rva_hex!("g_dismember_thresh_limb").unwrap_or(0);
        t.g_dismember_thresh_limb_init = rva_hex!("g_dismember_thresh_limb_init").unwrap_or(0);
        t.g_dismember_thresh_head = rva_hex!("g_dismember_thresh_head").unwrap_or(0);
        t.g_dismember_thresh_head_init = rva_hex!("g_dismember_thresh_head_init").unwrap_or(0);
        t.g_dismember_disabled = rva_hex!("g_dismember_disabled").unwrap_or(0);
        t.metaped_cat_body_detail_extra =
            rva_hex!("metaped_cat_body_detail_extra").unwrap_or(0) as u32;
        t.g_metaped_item_catalog_count = rva_hex!("g_metaped_item_catalog_count").unwrap_or(0);
        t.g_metaped_item_catalogs = rva_hex!("g_metaped_item_catalogs").unwrap_or(0);
        t.metaped_body_detail_m_0 = rva_hex!("metaped_body_detail_m_0").unwrap_or(0) as u32;
        t.metaped_body_detail_m_1 = rva_hex!("metaped_body_detail_m_1").unwrap_or(0) as u32;
        t.metaped_body_detail_f_0 = rva_hex!("metaped_body_detail_f_0").unwrap_or(0) as u32;
        t.metaped_body_detail_f_1 = rva_hex!("metaped_body_detail_f_1").unwrap_or(0) as u32;
        t.metaped_body_lower_f_detail_base =
            rva_hex!("metaped_body_lower_f_detail_base").unwrap_or(0) as u32;
        t.metaped_body_genitals_m_base =
            rva_hex!("metaped_body_genitals_m_base").unwrap_or(0) as u32;
        t.fn_metaped_lookup_item_inner = rva_hex!("metaped_lookup_item_inner")
            .or_else(|| rva_hex!("fn_metaped_lookup_item_inner"))
            .unwrap_or(0);
        t.fn_metaped_is_protected_cat = rva_hex!("metaped_is_protected_cat")
            .or_else(|| rva_hex!("fn_metaped_is_protected_cat"))
            .unwrap_or(0);
        t.fn_metaped_get_anatomy_cats = rva_hex!("metaped_get_anatomy_cats")
            .or_else(|| rva_hex!("fn_metaped_get_anatomy_cats"))
            .unwrap_or(0);
        // Schema v41 Bonus Target #6: Combat Walk/Jog/Sprint & Named NPC Walk Styles
        t.fn_set_ped_using_action_mode_comp = rva_hex!("set_ped_using_action_mode_comp")
            .or_else(|| rva_hex!("fn_set_ped_using_action_mode_comp"))
            .unwrap_or(0);
        t.fn_is_ped_using_action_mode = rva_hex!("is_ped_using_action_mode")
            .or_else(|| rva_hex!("fn_is_ped_using_action_mode"))
            .unwrap_or(0);
        t.fn_clear_player_action_mode_timers = rva_hex!("clear_player_action_mode_timers")
            .or_else(|| rva_hex!("fn_clear_player_action_mode_timers"))
            .unwrap_or(0);
        t.fn_loco_inc_world_situation = rva_hex!("loco_inc_world_situation")
            .or_else(|| rva_hex!("fn_loco_inc_world_situation"))
            .unwrap_or(0);
        t.fn_loco_dec_world_situation = rva_hex!("loco_dec_world_situation")
            .or_else(|| rva_hex!("fn_loco_dec_world_situation"))
            .unwrap_or(0);
        t.fn_loco_refresh_archetype_full = rva_hex!("loco_refresh_archetype_full")
            .or_else(|| rva_hex!("fn_loco_refresh_archetype_full"))
            .unwrap_or(0);
        t.fn_loco_lookup_archetype = rva_hex!("loco_lookup_archetype")
            .or_else(|| rva_hex!("fn_loco_lookup_archetype"))
            .unwrap_or(0);
        t.fn_loco_lookup_arch_group = rva_hex!("loco_lookup_arch_group")
            .or_else(|| rva_hex!("fn_loco_lookup_arch_group"))
            .unwrap_or(0);
        t.fn_ped_get_loco_archetype = rva_hex!("ped_get_loco_archetype")
            .or_else(|| rva_hex!("fn_ped_get_loco_archetype"))
            .unwrap_or(0);
        t.wep_comp_action_flags_off = rva_hex!("wep_comp_action_flags_off").unwrap_or(0);
        t.wep_comp_action_end_time_off = rva_hex!("wep_comp_action_end_time_off").unwrap_or(0);
        t.loco_ctrl_upper_arch_off = rva_hex!("loco_ctrl_upper_arch_off").unwrap_or(0);
        t.loco_ctrl_world_sit_ref_off = rva_hex!("loco_ctrl_world_sit_ref_off").unwrap_or(0);
        t.loco_ctrl_dirty_default_off = rva_hex!("loco_ctrl_dirty_default_off").unwrap_or(0);
        t.loco_mgr_arch_tbl_off = rva_hex!("loco_mgr_arch_tbl_off").unwrap_or(0);
        t.loco_mgr_arch_group_tbl_off = rva_hex!("loco_mgr_arch_group_tbl_off").unwrap_or(0);
        t.model_info_loco_group_off = rva_hex!("model_info_loco_group_off").unwrap_or(0);
        t.loco_arch_name_off = rva_hex!("loco_arch_name_off").unwrap_or(0);
        t.loco_arch_fallback_name_off = rva_hex!("loco_arch_fallback_name_off").unwrap_or(0);
        t.loco_arch_default_mt_off = rva_hex!("loco_arch_default_mt_off").unwrap_or(0);
        t.loco_arch_fallback_ptr_off = rva_hex!("loco_arch_fallback_ptr_off").unwrap_or(0);
        t.loco_arch_gamemode_off = rva_hex!("loco_arch_gamemode_off").unwrap_or(0);
        t.loco_arch_upper_ptr_off = rva_hex!("loco_arch_upper_ptr_off").unwrap_or(0);
        // Schema v42 (`v3.2.3`)
        t.g_loco_motion_type_ptrs = rva_hex!("g_loco_motion_type_ptrs").unwrap_or(0);
        t.g_loco_motion_array = rva_hex!("g_loco_motion_array").unwrap_or(0);
        t.fn_get_player_info_ecs = rva_hex!("get_player_info_ecs")
            .or_else(|| rva_hex!("fn_get_player_info_ecs"))
            .unwrap_or(0);
        t.fn_set_player_action_mode_timer = rva_hex!("set_player_action_mode_timer")
            .or_else(|| rva_hex!("fn_set_player_action_mode_timer"))
            .unwrap_or(0);
        t.fn_add_player_action_mode_charge = rva_hex!("add_player_action_mode_charge")
            .or_else(|| rva_hex!("fn_add_player_action_mode_charge"))
            .unwrap_or(0);
        t.fn_get_ped_timer_comp = rva_hex!("get_ped_timer_comp")
            .or_else(|| rva_hex!("fn_get_ped_timer_comp"))
            .unwrap_or(0);
        t.fn_set_ped_timer = rva_hex!("set_ped_timer")
            .or_else(|| rva_hex!("fn_set_ped_timer"))
            .unwrap_or(0);
        t.fn_is_using_action_mode_condition = rva_hex!("is_using_action_mode_condition")
            .or_else(|| rva_hex!("fn_is_using_action_mode_condition"))
            .unwrap_or(0);
        t.fn_get_phys_vel_comp = rva_hex!("get_phys_vel_comp")
            .or_else(|| rva_hex!("fn_get_phys_vel_comp"))
            .unwrap_or(0);
        t.fn_get_phys_velocity_inner = rva_hex!("get_phys_velocity_inner")
            .or_else(|| rva_hex!("fn_get_phys_velocity_inner"))
            .unwrap_or(0);
        t.loco_eval_ctx_callsite = rva_hex!("loco_eval_ctx_callsite").unwrap_or(0);
        t.loco_eval_ctx_orig_target = rva_hex!("loco_eval_ctx_orig_target").unwrap_or(0);
        t.pi_action_ctrl_off = rva_hex!("pi_action_ctrl_off").unwrap_or(0);
        t.action_ctrl_charge_off = rva_hex!("action_ctrl_charge_off").unwrap_or(0);
        t.pi_targeting_off = rva_hex!("pi_targeting_off").unwrap_or(0);
        t.targeting_aim_input_off = rva_hex!("targeting_aim_input_off").unwrap_or(0);
        t.targeting_lockon_ent_off = rva_hex!("targeting_lockon_ent_off").unwrap_or(0);
        t.targeting_free_aim_off = rva_hex!("targeting_free_aim_off").unwrap_or(0);
        t.phys_vel_vec_off = rva_hex!("phys_vel_vec_off").unwrap_or(0);
        t.loco_arch_lut_off = rva_hex!("loco_arch_lut_off").unwrap_or(0);
        t.loco_arch_default_mt_ptr_off = rva_hex!("loco_arch_default_mt_ptr_off").unwrap_or(0);
        t.loco_mt_motion_start_off = rva_hex!("loco_mt_motion_start_off").unwrap_or(0);
        t.loco_mt_motion_count_off = rva_hex!("loco_mt_motion_count_off").unwrap_or(0);
        t.loco_mt_motion_idx_off = rva_hex!("loco_mt_motion_idx_off").unwrap_or(0);
        t.loco_motion_clipset_off = rva_hex!("loco_motion_clipset_off").unwrap_or(0);
        t.loco_motion_min_gait_off = rva_hex!("loco_motion_min_gait_off").unwrap_or(0);
        t.loco_motion_max_gait_off = rva_hex!("loco_motion_max_gait_off").unwrap_or(0);
        t.fn_get_veh_perf_mod_comp = rva_hex!("get_veh_perf_mod_comp")
            .or_else(|| rva_hex!("fn_get_veh_perf_mod_comp"))
            .unwrap_or(0);
        t.fn_ped_apply_scale_metab_inner = rva_hex!("ped_apply_scale_metab_inner")
            .or_else(|| rva_hex!("fn_ped_apply_scale_metab_inner"))
            .unwrap_or(0);
        t.fn_get_entity_render_comp = rva_hex!("get_entity_render_comp")
            .or_else(|| rva_hex!("fn_get_entity_render_comp"))
            .unwrap_or(0);
        t.fn_get_ped_combat_slot2a = rva_hex!("get_ped_combat_slot2a")
            .or_else(|| rva_hex!("fn_get_ped_combat_slot2a"))
            .unwrap_or(0);
        t.fn_temp_apply_delta_with_hud = rva_hex!("temp_apply_delta_with_hud")
            .or_else(|| rva_hex!("fn_temp_apply_delta_with_hud"))
            .unwrap_or(0);
        // Schema v44 (Wave B v3.3.0: Multiplayer v4 & Story Mode Co-Op)
        t.g_scr_threads_count = rva_hex!("g_scr_threads_count").unwrap_or(0);
        t.g_mission_replay_mgr = rva_hex!("g_mission_replay_mgr").unwrap_or(0);
        t.g_cutscene_mgr_handle = rva_hex!("g_cutscene_mgr_handle").unwrap_or(0);
        t.g_primary_blip_route_slot = rva_hex!("g_primary_blip_route_slot").unwrap_or(0);
        t.entity_pop_type_flags_off = rva_hex!("entity_pop_type_flags_off").unwrap_or(0);
        t.blip_world_pos_off = rva_hex!("blip_world_pos_off").unwrap_or(0);
        t.blip_display_state_off = rva_hex!("blip_display_state_off").unwrap_or(0);
        t.blip_style_ptr_off = rva_hex!("blip_style_ptr_off").unwrap_or(0);
        t.blip_style_gps_flags_off = rva_hex!("blip_style_gps_flags_off").unwrap_or(0);
        t.blip_attached_ent_handle_off = rva_hex!("blip_attached_ent_handle_off").unwrap_or(0);
        t.veh_lights_headlights_off = rva_hex!("veh_lights_headlights_off").unwrap_or(0);
        t.veh_lights_highbeams_off = rva_hex!("veh_lights_highbeams_off").unwrap_or(0);
        t.veh_lights_forced_off = rva_hex!("veh_lights_forced_off").unwrap_or(0);
        t.veh_lights_brake_flags_off = rva_hex!("veh_lights_brake_flags_off").unwrap_or(0);
        t.veh_audio_horn_float_off = rva_hex!("veh_audio_horn_float_off").unwrap_or(0);
        t.veh_audio_siren_mode_off = rva_hex!("veh_audio_siren_mode_off").unwrap_or(0);
        t.veh_door_count_off = rva_hex!("veh_door_count_off").unwrap_or(0);
        t.veh_door_array_ptr_off = rva_hex!("veh_door_array_ptr_off").unwrap_or(0);
        t.veh_door_entry_stride = rva_hex!("veh_door_entry_stride").unwrap_or(0);
        t.veh_door_entry_sub_ptr_off = rva_hex!("veh_door_entry_sub_ptr_off").unwrap_or(0);
        t.veh_door_sub_open_ratio_off = rva_hex!("veh_door_sub_open_ratio_off").unwrap_or(0);
        t.veh_door_sub_flags_off = rva_hex!("veh_door_sub_flags_off").unwrap_or(0);
        t.veh_door_entry_flags_off = rva_hex!("veh_door_entry_flags_off").unwrap_or(0);
        t.veh_door_entry_id_off = rva_hex!("veh_door_entry_id_off").unwrap_or(0);
        t.veh_mod_comp_kit_hash_off = rva_hex!("veh_mod_comp_kit_hash_off").unwrap_or(0);
        t.veh_mod_comp_installed_count_off = rva_hex!("veh_mod_comp_installed_count_off").unwrap_or(0);
        t.veh_mod_comp_installed_arr_off = rva_hex!("veh_mod_comp_installed_arr_off").unwrap_or(0);
        t.veh_mod_item_hash_off = rva_hex!("veh_mod_item_hash_off").unwrap_or(0);
        t.ped_wardrobe_container_off = rva_hex!("ped_wardrobe_container_off").unwrap_or(0);
        t.ped_wardrobe_item_count_off = rva_hex!("ped_wardrobe_item_count_off").unwrap_or(0);
        t.ped_wardrobe_chunk_ptrs_off = rva_hex!("ped_wardrobe_chunk_ptrs_off").unwrap_or(0);
        t.ped_wardrobe_slot_stride = rva_hex!("ped_wardrobe_slot_stride").unwrap_or(0);
        t.ped_wardrobe_item_hash_off = rva_hex!("ped_wardrobe_item_hash_off").unwrap_or(0);
        t.ped_wardrobe_cat_hash_off = rva_hex!("ped_wardrobe_cat_hash_off").unwrap_or(0);
        t.ped_loco_cur_stance_off = rva_hex!("ped_loco_cur_stance_off").unwrap_or(0);
        t.ped_ragdoll_state_flags_off = rva_hex!("ped_ragdoll_state_flags_off").unwrap_or(0);
        t.ped_status_flags_off = rva_hex!("ped_status_flags_off").unwrap_or(0);
        t.health_comp_dead_flag_off = rva_hex!("health_comp_dead_flag_off").unwrap_or(0);
        t.targeting_comp_ptr_off = rva_hex!("targeting_comp_ptr_off").unwrap_or(0);
        t.targeting_aimed_entity_off = rva_hex!("targeting_aimed_entity_off").unwrap_or(0);
        t.fn_is_any_cutscene_active = rva_hex!("is_any_cutscene_active")
            .or_else(|| rva_hex!("fn_is_any_cutscene_active"))
            .unwrap_or(0);
        t.fn_is_cutscene_active = rva_hex!("is_cutscene_active")
            .or_else(|| rva_hex!("fn_is_cutscene_active"))
            .unwrap_or(0);
        t.fn_veh_ctrl_get_steering = rva_hex!("veh_ctrl_get_steering")
            .or_else(|| rva_hex!("fn_veh_ctrl_get_steering"))
            .unwrap_or(0);
        t.fn_veh_ctrl_get_throttle = rva_hex!("veh_ctrl_get_throttle")
            .or_else(|| rva_hex!("fn_veh_ctrl_get_throttle"))
            .unwrap_or(0);
        t.fn_veh_ctrl_get_brake = rva_hex!("veh_ctrl_get_brake")
            .or_else(|| rva_hex!("fn_veh_ctrl_get_brake"))
            .unwrap_or(0);
        t.fn_veh_ctrl_get_handbrake = rva_hex!("veh_ctrl_get_handbrake")
            .or_else(|| rva_hex!("fn_veh_ctrl_get_handbrake"))
            .unwrap_or(0);
        t.fn_veh_ctrl_set_channel = rva_hex!("veh_ctrl_set_channel")
            .or_else(|| rva_hex!("fn_veh_ctrl_set_channel"))
            .unwrap_or(0);
        t.fn_veh_ctrl_set_handbrake = rva_hex!("veh_ctrl_set_handbrake")
            .or_else(|| rva_hex!("fn_veh_ctrl_set_handbrake"))
            .unwrap_or(0);
        t.fn_veh_ctrl_set_brake = rva_hex!("veh_ctrl_set_brake")
            .or_else(|| rva_hex!("fn_veh_ctrl_set_brake"))
            .unwrap_or(0);
        t.fn_get_veh_lights_comp = rva_hex!("get_veh_lights_comp")
            .or_else(|| rva_hex!("fn_get_veh_lights_comp"))
            .unwrap_or(0);
        t.fn_veh_lights_apply_state = rva_hex!("veh_lights_apply_state")
            .or_else(|| rva_hex!("fn_veh_lights_apply_state"))
            .unwrap_or(0);
        t.fn_veh_set_brake_lights = rva_hex!("veh_set_brake_lights")
            .or_else(|| rva_hex!("fn_veh_set_brake_lights"))
            .unwrap_or(0);
        t.fn_get_veh_audio_comp = rva_hex!("get_veh_audio_comp")
            .or_else(|| rva_hex!("fn_get_veh_audio_comp"))
            .unwrap_or(0);
        t.fn_veh_is_horn_active = rva_hex!("veh_is_horn_active")
            .or_else(|| rva_hex!("fn_veh_is_horn_active"))
            .unwrap_or(0);
        t.fn_get_veh_door_comp = rva_hex!("get_veh_door_comp")
            .or_else(|| rva_hex!("fn_get_veh_door_comp"))
            .unwrap_or(0);
        t.fn_veh_door_find = rva_hex!("veh_door_find")
            .or_else(|| rva_hex!("fn_veh_door_find"))
            .unwrap_or(0);
        t.fn_get_ped_loco_state = rva_hex!("get_ped_loco_state")
            .or_else(|| rva_hex!("fn_get_ped_loco_state"))
            .unwrap_or(0);
        t.fn_task_aim_gun_at_coord = rva_hex!("task_aim_gun_at_coord")
            .or_else(|| rva_hex!("fn_task_aim_gun_at_coord"))
            .unwrap_or(0);
        t.fn_task_shoot_at_coord = rva_hex!("task_shoot_at_coord")
            .or_else(|| rva_hex!("fn_task_shoot_at_coord"))
            .unwrap_or(0);
        t.fn_get_ped_ragdoll_state = rva_hex!("get_ped_ragdoll_state")
            .or_else(|| rva_hex!("fn_get_ped_ragdoll_state"))
            .unwrap_or(0);
        t.fn_set_ped_can_ragdoll_direct = rva_hex!("set_ped_can_ragdoll_direct")
            .or_else(|| rva_hex!("fn_set_ped_can_ragdoll_direct"))
            .unwrap_or(0);
        t.fn_set_ped_ragdoll_direct = rva_hex!("set_ped_ragdoll_direct")
            .or_else(|| rva_hex!("fn_set_ped_ragdoll_direct"))
            .unwrap_or(0);
        t.fn_ragdoll_ctrl_clear = rva_hex!("ragdoll_ctrl_clear")
            .or_else(|| rva_hex!("fn_ragdoll_ctrl_clear"))
            .unwrap_or(0);
        t.fn_get_ped_flags_comp = rva_hex!("get_ped_flags_comp")
            .or_else(|| rva_hex!("fn_get_ped_flags_comp"))
            .unwrap_or(0);
        // Schema v45 (`v3.3.4`): Phone Savings, live per-account `GetMaxCapacity`, and `CInventoryManager`
        t.inv_manager = rva_hex!("inv_manager").unwrap_or(0);
        t.fn_inv_get_max_capacity = rva_hex!("inv_get_max_capacity")
            .or_else(|| rva_hex!("fn_inv_get_max_capacity"))
            .unwrap_or(0);
        t.fn_publish_phone_bank_balances = rva_hex!("publish_phone_bank_balances")
            .or_else(|| rva_hex!("fn_publish_phone_bank_balances"))
            .unwrap_or(0);
        // Schema v46 (`v3.3.6`): Real waypoint manager, native cheats, accuracy, gender, fuel, carry, interior & scripts
        t.g_waypoint_mgr = rva_hex!("g_waypoint_mgr").unwrap_or(0);
        t.g_interior_proxy_pool = rva_hex!("g_interior_proxy_pool").unwrap_or(0);
        t.fn_is_waypoint_active = rva_hex!("is_waypoint_active")
            .or_else(|| rva_hex!("fn_is_waypoint_active"))
            .unwrap_or(0);
        t.fn_get_waypoint_coords = rva_hex!("get_waypoint_coords")
            .or_else(|| rva_hex!("fn_get_waypoint_coords"))
            .unwrap_or(0);
        t.fn_set_explosive_ammo_cheat_inner = rva_hex!("set_explosive_ammo_cheat_inner")
            .or_else(|| rva_hex!("fn_set_explosive_ammo_cheat_inner"))
            .unwrap_or(0);
        t.fn_set_fire_ammo_cheat_inner = rva_hex!("set_fire_ammo_cheat_inner")
            .or_else(|| rva_hex!("fn_set_fire_ammo_cheat_inner"))
            .unwrap_or(0);
        t.fn_set_player_shot_inacc_inner = rva_hex!("set_player_shot_inacc_inner")
            .or_else(|| rva_hex!("fn_set_player_shot_inacc_inner"))
            .unwrap_or(0);
        t.fn_set_ped_accuracy_direct = rva_hex!("set_ped_accuracy_direct")
            .or_else(|| rva_hex!("fn_set_ped_accuracy_direct"))
            .unwrap_or(0);
        t.fn_is_ped_male_direct = rva_hex!("is_ped_male_direct")
            .or_else(|| rva_hex!("fn_is_ped_male_direct"))
            .unwrap_or(0);
        t.fn_veh_set_min_petrol_level_frac = rva_hex!("veh_set_min_petrol_level_frac")
            .or_else(|| rva_hex!("fn_veh_set_min_petrol_level_frac"))
            .unwrap_or(0);
        t.fn_set_portable_carry_enabled_inner = rva_hex!("set_portable_carry_enabled_inner")
            .or_else(|| rva_hex!("fn_set_portable_carry_enabled_inner"))
            .unwrap_or(0);
        t.fn_set_all_carrying_flags_inner = rva_hex!("set_all_carrying_flags_inner")
            .or_else(|| rva_hex!("fn_set_all_carrying_flags_inner"))
            .unwrap_or(0);
        t.fn_get_entity_carry_comp = rva_hex!("get_entity_carry_comp")
            .or_else(|| rva_hex!("fn_get_entity_carry_comp"))
            .unwrap_or(0);
        t.fn_get_interior_from_entity_inner = rva_hex!("get_interior_from_entity_inner")
            .or_else(|| rva_hex!("fn_get_interior_from_entity_inner"))
            .unwrap_or(0);
        t.fn_pin_interior_in_memory_inner = rva_hex!("pin_interior_in_memory_inner")
            .or_else(|| rva_hex!("fn_pin_interior_in_memory_inner"))
            .unwrap_or(0);
        t.fn_retain_entity_in_interior_inner = rva_hex!("retain_entity_in_interior_inner")
            .or_else(|| rva_hex!("fn_retain_entity_in_interior_inner"))
            .unwrap_or(0);
        t.fn_req_script_hash_async_inner = rva_hex!("req_script_hash_async_inner")
            .or_else(|| rva_hex!("fn_req_script_hash_async_inner"))
            .unwrap_or(0);
        t.fn_has_script_hash_loaded_inner = rva_hex!("has_script_hash_loaded_inner")
            .or_else(|| rva_hex!("fn_has_script_hash_loaded_inner"))
            .unwrap_or(0);
        t.fn_start_new_script_hash_inner = rva_hex!("start_new_script_hash_inner")
            .or_else(|| rva_hex!("fn_start_new_script_hash_inner"))
            .unwrap_or(0);
        // Schema v47 (`v3.3.7`): Savegame inventory PostLoad hooks for persistent over-cap cash across save/reload
        t.fn_savegame_inv_v2_post_load = rva_hex!("savegame_inv_v2_post_load")
            .or_else(|| rva_hex!("fn_savegame_inv_v2_post_load"))
            .unwrap_or(0);
        t.fn_savegame_inv_v1_post_load = rva_hex!("savegame_inv_v1_post_load")
            .or_else(|| rva_hex!("fn_savegame_inv_v1_post_load"))
            .unwrap_or(0);
        // Schema v48 (`v3.3.8`): Native MetaPed OutfitComposer + anatomy tag whitelist + entity damage comp
        t.g_metaped_composer_lock = rva_hex!("g_metaped_composer_lock").unwrap_or(0);
        t.metaped_body_nipples_npc_root =
            rva_hex!("metaped_body_nipples_npc_root").unwrap_or(0) as u32;
        t.metaped_body_genitals_npc_m =
            rva_hex!("metaped_body_genitals_npc_m").unwrap_or(0) as u32;
        t.fn_metaped_lock_acquire = rva_hex!("metaped_lock_acquire")
            .or_else(|| rva_hex!("fn_metaped_lock_acquire"))
            .unwrap_or(0);
        t.fn_metaped_lock_release = rva_hex!("metaped_lock_release")
            .or_else(|| rva_hex!("fn_metaped_lock_release"))
            .unwrap_or(0);
        t.fn_metaped_composer_alloc = rva_hex!("metaped_composer_alloc")
            .or_else(|| rva_hex!("fn_metaped_composer_alloc"))
            .unwrap_or(0);
        t.fn_metaped_composer_release = rva_hex!("metaped_composer_release")
            .or_else(|| rva_hex!("fn_metaped_composer_release"))
            .unwrap_or(0);
        t.fn_metaped_composer_clear = rva_hex!("metaped_composer_clear")
            .or_else(|| rva_hex!("fn_metaped_composer_clear"))
            .unwrap_or(0);
        t.fn_metaped_composer_lookup = rva_hex!("metaped_composer_lookup")
            .or_else(|| rva_hex!("fn_metaped_composer_lookup"))
            .unwrap_or(0);
        t.fn_metaped_composer_add_item = rva_hex!("metaped_composer_add_item")
            .or_else(|| rva_hex!("fn_metaped_composer_add_item"))
            .unwrap_or(0);
        t.fn_metaped_composer_finalize = rva_hex!("metaped_composer_finalize")
            .or_else(|| rva_hex!("fn_metaped_composer_finalize"))
            .unwrap_or(0);
        t.fn_metaped_lookup_item_tag_92f4 = rva_hex!("metaped_lookup_item_tag_92f4")
            .or_else(|| rva_hex!("fn_metaped_lookup_item_tag_92f4"))
            .unwrap_or(0);
        t.fn_metaped_whitelist_add = rva_hex!("metaped_whitelist_add")
            .or_else(|| rva_hex!("fn_metaped_whitelist_add"))
            .unwrap_or(0);
        t.fn_metaped_whitelist_remove = rva_hex!("metaped_whitelist_remove")
            .or_else(|| rva_hex!("fn_metaped_whitelist_remove"))
            .unwrap_or(0);
        t.fn_get_entity_damage_comp = rva_hex!("get_entity_damage_comp")
            .or_else(|| rva_hex!("fn_get_entity_damage_comp"))
            .unwrap_or(0);
        t.fn_get_animal_tuning_comp = rva_hex!("get_animal_tuning_comp")
            .or_else(|| rva_hex!("fn_get_animal_tuning_comp"))
            .unwrap_or(0);
        t.fn_get_animal_tuning = rva_hex!("get_animal_tuning")
            .or_else(|| rva_hex!("fn_get_animal_tuning"))
            .unwrap_or(0);
        t.fn_task_combat_animal = rva_hex!("task_combat_animal")
            .or_else(|| rva_hex!("fn_task_combat_animal"))
            .unwrap_or(0);
        t.fn_task_combat_animal_charge = rva_hex!("task_combat_animal_charge")
            .or_else(|| rva_hex!("fn_task_combat_animal_charge"))
            .unwrap_or(0);
        t.fn_task_combat_animal_warn = rva_hex!("task_combat_animal_warn")
            .or_else(|| rva_hex!("fn_task_combat_animal_warn"))
            .unwrap_or(0);
        t.fn_get_ped_player_comp = rva_hex!("get_ped_player_comp")
            .or_else(|| rva_hex!("fn_get_ped_player_comp"))
            .unwrap_or(0);
        t.fn_task_melee_state6_decide = rva_hex!("task_melee_state6_decide")
            .or_else(|| rva_hex!("fn_task_melee_state6_decide"))
            .unwrap_or(0);
        t.fn_task_melee_pre_fsm = rva_hex!("task_melee_pre_fsm")
            .or_else(|| rva_hex!("fn_task_melee_pre_fsm"))
            .unwrap_or(0);
        t.fn_task_melee_state0 = rva_hex!("task_melee_state0")
            .or_else(|| rva_hex!("fn_task_melee_state0"))
            .unwrap_or(0);
        t.g_fallen_snow_mgr = rva_hex!("g_fallen_snow_mgr").unwrap_or(0);
        t.g_fallen_snow_level = rva_hex!("g_fallen_snow_level").unwrap_or(0);
        t.g_minimap = rva_hex!("g_minimap").unwrap_or(0);
        t.g_radar_zoom_scale = rva_hex!("g_radar_zoom_scale").unwrap_or(0);
        t.g_radar_zoom_mult_flag = rva_hex!("g_radar_zoom_mult_flag").unwrap_or(0);
        t.ped_density_persist_1 = rva_hex!("ped_density_persist_1").unwrap_or(0);
        t.ped_density_persist_2 = rva_hex!("ped_density_persist_2").unwrap_or(0);
        t.ped_density_persist_3 = rva_hex!("ped_density_persist_3").unwrap_or(0);
        t.veh_traffic_density_frame = rva_hex!("veh_traffic_density_frame").unwrap_or(0);
        t.veh_traffic_density_persist = rva_hex!("veh_traffic_density_persist").unwrap_or(0);
        t.veh_traffic_density_cap = rva_hex!("veh_traffic_density_cap").unwrap_or(0);
        t.veh_random_density = rva_hex!("veh_random_density").unwrap_or(0);
        t.veh_parked_density_frame = rva_hex!("veh_parked_density_frame").unwrap_or(0);
        t.veh_parked_density_persist = rva_hex!("veh_parked_density_persist").unwrap_or(0);
        t.veh_parked_density_cap = rva_hex!("veh_parked_density_cap").unwrap_or(0);
        t.fn_postfx_frame_finalize = rva_hex!("postfx_frame_finalize")
            .or_else(|| rva_hex!("fn_postfx_frame_finalize"))
            .unwrap_or(0);
        t.fn_postfx_dof_reset = rva_hex!("postfx_dof_reset")
            .or_else(|| rva_hex!("fn_postfx_dof_reset"))
            .unwrap_or(0);
        t.fn_set_bigmap_mode = rva_hex!("set_bigmap_mode")
            .or_else(|| rva_hex!("fn_set_bigmap_mode"))
            .unwrap_or(0);
        t.fn_set_radar_zoom_range = rva_hex!("set_radar_zoom_range")
            .or_else(|| rva_hex!("fn_set_radar_zoom_range"))
            .unwrap_or(0);
        t.fn_veh_toggle_nitrous = rva_hex!("veh_toggle_nitrous")
            .or_else(|| rva_hex!("fn_veh_toggle_nitrous"))
            .unwrap_or(0);
        t.fn_metaped_get_base_skin_tone = rva_hex!("metaped_get_base_skin_tone")
            .or_else(|| rva_hex!("fn_metaped_get_base_skin_tone"))
            .unwrap_or(0);
        t.fn_metaped_lookup_outfit_meta = rva_hex!("metaped_lookup_outfit_meta")
            .or_else(|| rva_hex!("fn_metaped_lookup_outfit_meta"))
            .unwrap_or(0);
        t.fn_metaped_composer_add_hash_tag = rva_hex!("metaped_composer_add_hash_tag")
            .or_else(|| rva_hex!("fn_metaped_composer_add_hash_tag"))
            .unwrap_or(0);
        t.fn_metaped_composer_add_int_tag = rva_hex!("metaped_composer_add_int_tag")
            .or_else(|| rva_hex!("fn_metaped_composer_add_int_tag"))
            .unwrap_or(0);
        t.fn_veh_set_pop_type = rva_hex!("veh_set_pop_type")
            .or_else(|| rva_hex!("fn_veh_set_pop_type"))
            .unwrap_or(0);
        t.g_snow_mask_tex = rva_hex!("g_snow_mask_tex").unwrap_or(0);
        t.g_snow_coverage_cb = rva_hex!("g_snow_coverage_cb").unwrap_or(0);
        t.g_fallen_snow_season0 = rva_hex!("g_fallen_snow_season0").unwrap_or(0);
        t.g_fallen_snow_season2 = rva_hex!("g_fallen_snow_season2").unwrap_or(0);
        t.g_weather_snow_override = rva_hex!("g_weather_snow_override").unwrap_or(0);
        t.g_tex_none_white = rva_hex!("g_tex_none_white").unwrap_or(0);
        t.g_metaped_composer_pool_cap = rva_hex!("g_metaped_composer_pool_cap").unwrap_or(0);
        t.fn_minimap_push_enhance_radar = rva_hex!("minimap_push_enhance_radar")
            .or_else(|| rva_hex!("fn_minimap_push_enhance_radar"))
            .unwrap_or(0);
        t.fn_minimap_pop_enhance_radar = rva_hex!("minimap_pop_enhance_radar")
            .or_else(|| rva_hex!("fn_minimap_pop_enhance_radar"))
            .unwrap_or(0);
        t.fn_fallen_snow_set_mode = rva_hex!("fallen_snow_set_mode")
            .or_else(|| rva_hex!("fn_fallen_snow_set_mode"))
            .unwrap_or(0);
        t.fn_fallen_snow_create_buf = rva_hex!("fallen_snow_create_buf")
            .or_else(|| rva_hex!("fn_fallen_snow_create_buf"))
            .unwrap_or(0);
        t.scr_vm_ioffset_load_site = rva_hex!("scr_vm_ioffset_load_site")
            .or_else(|| rva_hex!("fn_scr_vm_ioffset_load_site"))
            .unwrap_or(0);
        t.scr_vm_method_call_site = rva_hex!("scr_vm_method_call_site")
            .or_else(|| rva_hex!("fn_scr_vm_method_call_site"))
            .unwrap_or(0);
        t.fn_weather_set_now = rva_hex!("weather_set_now")
            .or_else(|| rva_hex!("fn_weather_set_now"))
            .unwrap_or(0);
        t.fn_get_veh_transmission_comp = rva_hex!("get_veh_transmission_comp")
            .or_else(|| rva_hex!("fn_get_veh_transmission_comp"))
            .unwrap_or(0);
        t.fn_veh_set_max_min_gear = rva_hex!("veh_set_max_min_gear")
            .or_else(|| rva_hex!("fn_veh_set_max_min_gear"))
            .unwrap_or(0);
        t.fn_veh_has_broken_frag_bits = rva_hex!("veh_has_broken_frag_bits")
            .or_else(|| rva_hex!("fn_veh_has_broken_frag_bits"))
            .unwrap_or(0);
        t.fn_veh_num_broken_off_parts = rva_hex!("veh_num_broken_off_parts")
            .or_else(|| rva_hex!("fn_veh_num_broken_off_parts"))
            .unwrap_or(0);
        t.fn_veh_perm_deformation = rva_hex!("veh_perm_deformation")
            .or_else(|| rva_hex!("fn_veh_perm_deformation"))
            .unwrap_or(0);
        t.g_rain_override_vec = rva_hex!("g_rain_override_vec").unwrap_or(0);
        t.fn_set_rain = rva_hex!("set_rain")
            .or_else(|| rva_hex!("fn_set_rain"))
            .unwrap_or(0);
        t.fn_postfx_vignette_upload = rva_hex!("postfx_vignette_upload")
            .or_else(|| rva_hex!("fn_postfx_vignette_upload"))
            .unwrap_or(0);
        t.fn_get_player_control = rva_hex!("get_player_control")
            .or_else(|| rva_hex!("fn_get_player_control"))
            .unwrap_or(0);
        t.fn_ccontrol_enable_action = rva_hex!("ccontrol_enable_action")
            .or_else(|| rva_hex!("fn_ccontrol_enable_action"))
            .unwrap_or(0);
        t.fn_ccontrol_disable_action = rva_hex!("ccontrol_disable_action")
            .or_else(|| rva_hex!("fn_ccontrol_disable_action"))
            .unwrap_or(0);
        t.fn_place_entity_on_ground = rva_hex!("place_entity_on_ground")
            .or_else(|| rva_hex!("fn_place_entity_on_ground"))
            .unwrap_or(0);
        t.fn_set_vehicle_on_ground = rva_hex!("set_vehicle_on_ground")
            .or_else(|| rva_hex!("fn_set_vehicle_on_ground"))
            .unwrap_or(0);
        t.fn_set_veh_owned_by_player = rva_hex!("set_veh_owned_by_player")
            .or_else(|| rva_hex!("fn_set_veh_owned_by_player"))
            .unwrap_or(0);
        t.fn_stat_write_fitness_lvl = rva_hex!("stat_write_fitness_lvl")
            .or_else(|| rva_hex!("fn_stat_write_fitness_lvl"))
            .unwrap_or(0);
        t.fn_stat_write_attr_int = rva_hex!("stat_write_attr_int")
            .or_else(|| rva_hex!("fn_stat_write_attr_int"))
            .unwrap_or(0);
        t.fn_veh_set_lod_multiplier = rva_hex!("veh_set_lod_multiplier")
            .or_else(|| rva_hex!("fn_veh_set_lod_multiplier"))
            .unwrap_or(0);
        t.fn_veh_request_high_detail_model = rva_hex!("veh_request_high_detail_model")
            .or_else(|| rva_hex!("fn_veh_request_high_detail_model"))
            .unwrap_or(0);
        t.fn_entity_set_visible = rva_hex!("entity_set_visible")
            .or_else(|| rva_hex!("fn_entity_set_visible"))
            .unwrap_or(0);
        t.stat_write_guard_flag2 = rva_hex!("stat_write_guard_flag2").unwrap_or(0);
        t.fn_get_entity_velocity_inner = rva_hex!("get_entity_velocity_inner")
            .or_else(|| rva_hex!("fn_get_entity_velocity_inner"))
            .unwrap_or(0);
        t.fn_set_ped_weapon_selection_enabled = rva_hex!("set_ped_weapon_selection_enabled")
            .or_else(|| rva_hex!("fn_set_ped_weapon_selection_enabled"))
            .unwrap_or(0);
        t.fn_veh_comp_set_forced_lod = rva_hex!("veh_comp_set_forced_lod")
            .or_else(|| rva_hex!("fn_veh_comp_set_forced_lod"))
            .unwrap_or(0);
        t.fn_get_veh_composite_holder = rva_hex!("get_veh_composite_holder")
            .or_else(|| rva_hex!("fn_get_veh_composite_holder"))
            .unwrap_or(0);
        t.fn_hide_ped_equipped_weapons = rva_hex!("hide_ped_equipped_weapons")
            .or_else(|| rva_hex!("fn_hide_ped_equipped_weapons"))
            .unwrap_or(0);
        // Schema v57 Wave 4 (`v3.5.0`)
        t.g_unlock_mgr = rva_hex!("g_unlock_mgr").unwrap_or(0);
        t.g_data_binding_mgr = rva_hex!("g_data_binding_mgr").unwrap_or(0);
        t.g_veh_physics_wake_tag = rva_hex!("g_veh_physics_wake_tag").unwrap_or(0);
        t.slotid_banks = rva_hex!("slotid_banks").unwrap_or(0) as u32;
        t.item_bank_frozen = rva_hex!("item_bank_frozen").unwrap_or(0) as u32;
        t.item_bank_checking = rva_hex!("item_bank_checking").unwrap_or(0) as u32;
        t.item_bank_savings = rva_hex!("item_bank_savings").unwrap_or(0) as u32;
        t.inv_char_root_slot_idx = rva_hex!("inv_char_root_slot_idx").unwrap_or(0);
        t.protag_stats_key_p0 = rva_hex!("protag_stats_key_p0").unwrap_or(0) as u32;
        t.protag_stats_key_p1 = rva_hex!("protag_stats_key_p1").unwrap_or(0) as u32;
        t.stat_base_workout_lvl = rva_hex!("stat_base_workout_lvl").unwrap_or(0) as u32;
        t.fn_get_ped_inv_comp = rva_hex!("get_ped_inv_comp")
            .or_else(|| rva_hex!("fn_get_ped_inv_comp"))
            .unwrap_or(0);
        t.fn_rebind_ped_inv_comp = rva_hex!("rebind_ped_inv_comp")
            .or_else(|| rva_hex!("fn_rebind_ped_inv_comp"))
            .unwrap_or(0);
        t.fn_inv_get_char_inv_id = rva_hex!("inv_get_char_inv_id")
            .or_else(|| rva_hex!("fn_inv_get_char_inv_id"))
            .unwrap_or(0);
        t.fn_inv_lookup_by_id = rva_hex!("inv_lookup_by_id")
            .or_else(|| rva_hex!("fn_inv_lookup_by_id"))
            .unwrap_or(0);
        t.fn_inv_equip_item_with_guid = rva_hex!("inv_equip_item_with_guid")
            .or_else(|| rva_hex!("fn_inv_equip_item_with_guid"))
            .unwrap_or(0);
        t.fn_get_ped_wep_guid_at_attach = rva_hex!("get_ped_wep_guid_at_attach")
            .or_else(|| rva_hex!("fn_get_ped_wep_guid_at_attach"))
            .unwrap_or(0);
        t.fn_get_wep_guid_equipped_in_inv = rva_hex!("get_wep_guid_equipped_in_inv")
            .or_else(|| rva_hex!("fn_get_wep_guid_equipped_in_inv"))
            .unwrap_or(0);
        t.fn_wep_inv_sync_wheel_cache = rva_hex!("wep_inv_sync_wheel_cache")
            .or_else(|| rva_hex!("fn_wep_inv_sync_wheel_cache"))
            .unwrap_or(0);
        t.fn_unlock_mgr_lookup_ptr = rva_hex!("unlock_mgr_lookup_ptr")
            .or_else(|| rva_hex!("fn_unlock_mgr_lookup_ptr"))
            .unwrap_or(0);
        t.fn_unlock_mgr_ensure_entry = rva_hex!("unlock_mgr_ensure_entry")
            .or_else(|| rva_hex!("fn_unlock_mgr_ensure_entry"))
            .unwrap_or(0);
        t.fn_unlock_mgr_write_flags_byte = rva_hex!("unlock_mgr_write_flags_byte")
            .or_else(|| rva_hex!("fn_unlock_mgr_write_flags_byte"))
            .unwrap_or(0);
        t.fn_unlock_mgr_set_flags = rva_hex!("unlock_mgr_set_flags")
            .or_else(|| rva_hex!("fn_unlock_mgr_set_flags"))
            .unwrap_or(0);
        t.fn_unlock_mgr_mark_persist = rva_hex!("unlock_mgr_mark_persist")
            .or_else(|| rva_hex!("fn_unlock_mgr_mark_persist"))
            .unwrap_or(0);
        t.fn_get_or_create_ped_fitness_comp = rva_hex!("get_or_create_ped_fitness_comp")
            .or_else(|| rva_hex!("fn_get_or_create_ped_fitness_comp"))
            .unwrap_or(0);
        t.fn_get_ped_fitness_comp = rva_hex!("get_ped_fitness_comp")
            .or_else(|| rva_hex!("fn_get_ped_fitness_comp"))
            .unwrap_or(0);
        t.fn_build_ped_fitness_data = rva_hex!("build_ped_fitness_data")
            .or_else(|| rva_hex!("fn_build_ped_fitness_data"))
            .unwrap_or(0);
        t.fn_find_protag_handle_entry = rva_hex!("find_protag_handle_entry")
            .or_else(|| rva_hex!("fn_find_protag_handle_entry"))
            .unwrap_or(0);
        t.fn_remove_ped_weapons_of_type = rva_hex!("remove_ped_weapons_of_type")
            .or_else(|| rva_hex!("fn_remove_ped_weapons_of_type"))
            .unwrap_or(0);
        t.fn_remove_all_ped_weapons_of_category = rva_hex!("remove_all_ped_weapons_of_category")
            .or_else(|| rva_hex!("fn_remove_all_ped_weapons_of_category"))
            .unwrap_or(0);
        t.fn_hide_ped_weapon_for_cutscene = rva_hex!("hide_ped_weapon_for_cutscene")
            .or_else(|| rva_hex!("fn_hide_ped_weapon_for_cutscene"))
            .unwrap_or(0);
        t.fn_set_allow_weapon_for_ped = rva_hex!("set_allow_weapon_for_ped")
            .or_else(|| rva_hex!("fn_set_allow_weapon_for_ped"))
            .unwrap_or(0);
        t.fn_veh_wheel_set_suspension_raise = rva_hex!("veh_wheel_set_suspension_raise")
            .or_else(|| rva_hex!("fn_veh_wheel_set_suspension_raise"))
            .unwrap_or(0);
        t.fn_veh_wheel_comp_reset = rva_hex!("veh_wheel_comp_reset")
            .or_else(|| rva_hex!("fn_veh_wheel_comp_reset"))
            .unwrap_or(0);
        t.fn_get_veh_physics_comp = rva_hex!("get_veh_physics_comp")
            .or_else(|| rva_hex!("fn_get_veh_physics_comp"))
            .unwrap_or(0);
        t.fn_veh_physics_wake = rva_hex!("veh_physics_wake")
            .or_else(|| rva_hex!("fn_veh_physics_wake"))
            .unwrap_or(0);
        t.fn_veh_mod_comp_set_window_tint_byte = rva_hex!("veh_mod_comp_set_window_tint_byte")
            .or_else(|| rva_hex!("fn_veh_mod_comp_set_window_tint_byte"))
            .unwrap_or(0);
        t.fn_veh_flush_visual_colors = rva_hex!("veh_flush_visual_colors")
            .or_else(|| rva_hex!("fn_veh_flush_visual_colors"))
            .unwrap_or(0);
        t.fn_veh_rebuild_color_state = rva_hex!("veh_rebuild_color_state")
            .or_else(|| rva_hex!("fn_veh_rebuild_color_state"))
            .unwrap_or(0);
        t.fn_veh_apply_color_state_to_shader = rva_hex!("veh_apply_color_state_to_shader")
            .or_else(|| rva_hex!("fn_veh_apply_color_state_to_shader"))
            .unwrap_or(0);
        t.fn_player_spatial_worker_inner = rva_hex!("player_spatial_worker_inner")
            .or_else(|| rva_hex!("fn_player_spatial_worker_inner"))
            .unwrap_or(0);
        t.fn_ped_zone_restriction_check = rva_hex!("ped_zone_restriction_check")
            .or_else(|| rva_hex!("fn_ped_zone_restriction_check"))
            .unwrap_or(0);
        t.fn_proj_can_detonate = rva_hex!("proj_can_detonate")
            .or_else(|| rva_hex!("fn_proj_can_detonate"))
            .unwrap_or(0);
        t.fn_proj_owner_check = rva_hex!("proj_owner_check")
            .or_else(|| rva_hex!("fn_proj_owner_check"))
            .unwrap_or(0);
        t.fn_proj_detonate_blocked = rva_hex!("proj_detonate_blocked")
            .or_else(|| rva_hex!("fn_proj_detonate_blocked"))
            .unwrap_or(0);
        t.fn_proj_weapon_is_detonable = rva_hex!("proj_weapon_is_detonable")
            .or_else(|| rva_hex!("fn_proj_weapon_is_detonable"))
            .unwrap_or(0);
        t.fn_back_wep_strap_equip = rva_hex!("back_wep_strap_equip")
            .or_else(|| rva_hex!("fn_back_wep_strap_equip"))
            .unwrap_or(0);
        t.fn_back_wep_strap_update = rva_hex!("back_wep_strap_update")
            .or_else(|| rva_hex!("fn_back_wep_strap_update"))
            .unwrap_or(0);
        t.fn_back_wep_strap_apply = rva_hex!("back_wep_strap_apply")
            .or_else(|| rva_hex!("fn_back_wep_strap_apply"))
            .unwrap_or(0);
        t.fn_metaped_remove_item_by_hash = rva_hex!("metaped_remove_item_by_hash")
            .or_else(|| rva_hex!("fn_metaped_remove_item_by_hash"))
            .unwrap_or(0);
        t.fn_veh_dirt_rebuild_wear_from_mods = rva_hex!("veh_dirt_rebuild_wear_from_mods")
            .or_else(|| rva_hex!("fn_veh_dirt_rebuild_wear_from_mods"))
            .unwrap_or(0);
        t.fn_get_veh_damage_comp = rva_hex!("get_veh_damage_comp")
            .or_else(|| rva_hex!("fn_get_veh_damage_comp"))
            .unwrap_or(0);
        // Schema v58 Wave 5 (`v3.6.0`)
        t.stat_prefix_workout = rva_hex!("stat_prefix_workout").unwrap_or(0) as u32;
        t.fn_veh_set_siren_native = rva_hex!("veh_set_siren_native")
            .or_else(|| rva_hex!("fn_veh_set_siren_native"))
            .unwrap_or(0);
        t.fn_veh_set_muted_sirens = rva_hex!("veh_set_muted_sirens")
            .or_else(|| rva_hex!("fn_veh_set_muted_sirens"))
            .unwrap_or(0);
        t.fn_veh_set_siren_no_driver = rva_hex!("veh_set_siren_no_driver")
            .or_else(|| rva_hex!("fn_veh_set_siren_no_driver"))
            .unwrap_or(0);
        t.fn_get_ped_targeting_comp = rva_hex!("get_ped_targeting_comp")
            .or_else(|| rva_hex!("fn_get_ped_targeting_comp"))
            .unwrap_or(0);
        t.fn_veh_wheel_rebuild_raycast = rva_hex!("veh_wheel_rebuild_raycast")
            .or_else(|| rva_hex!("fn_veh_wheel_rebuild_raycast"))
            .unwrap_or(0);
        t.fn_veh_mod_comp_set_window_tint_shade = rva_hex!("veh_mod_comp_set_window_tint_shade")
            .or_else(|| rva_hex!("fn_veh_mod_comp_set_window_tint_shade"))
            .unwrap_or(0);
        t.fn_veh_populate_color_state = rva_hex!("veh_populate_color_state")
            .or_else(|| rva_hex!("fn_veh_populate_color_state"))
            .unwrap_or(0);
        t.fn_can_ped_equip_in_interior = rva_hex!("can_ped_equip_in_interior")
            .or_else(|| rva_hex!("fn_can_ped_equip_in_interior"))
            .unwrap_or(0);
        t.fn_postfx_vignette_build = rva_hex!("postfx_vignette_build")
            .or_else(|| rva_hex!("fn_postfx_vignette_build"))
            .unwrap_or(0);
        t.g_window_tint_table = rva_hex!("g_window_tint_table").unwrap_or(0);
        t.g_meta_pool_base = rva_hex!("g_meta_pool_base").unwrap_or(0);
        // Schema v59 Wave 6 (`v3.6.1`)
        t.fn_inv_init_player_handler = rva_hex!("inv_init_player_handler")
            .or_else(|| rva_hex!("fn_inv_init_player_handler"))
            .unwrap_or(0);
        t.fn_set_entity_ownership = rva_hex!("set_entity_ownership")
            .or_else(|| rva_hex!("fn_set_entity_ownership"))
            .unwrap_or(0);
        t.fn_player_targeting_clear_functor = rva_hex!("player_targeting_clear_functor")
            .or_else(|| rva_hex!("fn_player_targeting_clear_functor"))
            .unwrap_or(0);
        t.fn_player_targeting_set_functor = rva_hex!("player_targeting_set_functor")
            .or_else(|| rva_hex!("fn_player_targeting_set_functor"))
            .unwrap_or(0);
        t.fn_player_zone_restrict_update = rva_hex!("player_zone_restrict_update")
            .or_else(|| rva_hex!("fn_player_zone_restrict_update"))
            .unwrap_or(0);
        t.fn_player_zone_restrict_accum = rva_hex!("player_zone_restrict_accum")
            .or_else(|| rva_hex!("fn_player_zone_restrict_accum"))
            .unwrap_or(0);
        t.fn_player_targeting_nofire_zone_update = rva_hex!("player_targeting_nofire_zone_update")
            .or_else(|| rva_hex!("fn_player_targeting_nofire_zone_update"))
            .unwrap_or(0);
        // Schema v60 Wave 7 (`v3.6.2`)
        t.g_lens_flare_en_a = rva_hex!("g_lens_flare_en_a").unwrap_or(0);
        t.g_lens_flare_en_b = rva_hex!("g_lens_flare_en_b").unwrap_or(0);
        t.g_lens_flare_intensity = rva_hex!("g_lens_flare_intensity").unwrap_or(0);
        t.fn_is_ped_using_phone = rva_hex!("is_ped_using_phone")
            .or_else(|| rva_hex!("fn_is_ped_using_phone"))
            .unwrap_or(0);
        // Schema v60 Wave 7.5 (`v3.6.2` deep-fix pass)
        t.fn_get_world_min_height_at_xy = rva_hex!("get_world_min_height_at_xy")
            .or_else(|| rva_hex!("fn_get_world_min_height_at_xy"))
            .unwrap_or(0);
        t.fn_ccontrol_disable_action_hard = rva_hex!("ccontrol_disable_action_hard")
            .or_else(|| rva_hex!("fn_ccontrol_disable_action_hard"))
            .unwrap_or(0);
        t.fn_is_ped_firing_blocked = rva_hex!("is_ped_firing_blocked")
            .or_else(|| rva_hex!("fn_is_ped_firing_blocked"))
            .unwrap_or(0);
        t.fn_can_ped_fire_weapon = rva_hex!("can_ped_fire_weapon")
            .or_else(|| rva_hex!("fn_can_ped_fire_weapon"))
            .unwrap_or(0);
        t.fn_set_ped_health_cannot_die = rva_hex!("set_ped_health_cannot_die")
            .or_else(|| rva_hex!("fn_set_ped_health_cannot_die"))
            .unwrap_or(0);
        t.fn_set_ped_health_threshold = rva_hex!("set_ped_health_threshold")
            .or_else(|| rva_hex!("fn_set_ped_health_threshold"))
            .unwrap_or(0);
        t.fn_get_entity_protected_comp = rva_hex!("get_entity_protected_comp")
            .or_else(|| rva_hex!("fn_get_entity_protected_comp"))
            .unwrap_or(0);
        // Schema v62 Wave 8 (`v3.7.1` core engine fixes)
        t.veh_mod_preset_store = rva_hex!("veh_mod_preset_store").unwrap_or(0);
        t.veh_mod_kit_store = rva_hex!("veh_mod_kit_store").unwrap_or(0);
        t.fn_is_pos_in_damage_restrict_zone = rva_hex!("is_pos_in_damage_restrict_zone")
            .or_else(|| rva_hex!("fn_is_pos_in_damage_restrict_zone"))
            .unwrap_or(0);
        t.fn_spatial_vol_test_bit = rva_hex!("spatial_vol_test_bit")
            .or_else(|| rva_hex!("fn_spatial_vol_test_bit"))
            .unwrap_or(0);
        t.fn_get_player_radio_station_hash = rva_hex!("get_player_radio_station_hash")
            .or_else(|| rva_hex!("fn_get_player_radio_station_hash"))
            .unwrap_or(0);
        t.fn_set_player_radio_station_spec = rva_hex!("set_player_radio_station_spec")
            .or_else(|| rva_hex!("fn_set_player_radio_station_spec"))
            .unwrap_or(0);
        t.fn_get_ped_min_health_floor = rva_hex!("get_ped_min_health_floor")
            .or_else(|| rva_hex!("fn_get_ped_min_health_floor"))
            .unwrap_or(0);
        t.fn_has_ped_injured_health_threshold = rva_hex!("has_ped_injured_health_threshold")
            .or_else(|| rva_hex!("fn_has_ped_injured_health_threshold"))
            .unwrap_or(0);
        t.fn_clamp_ped_new_health = rva_hex!("clamp_ped_new_health")
            .or_else(|| rva_hex!("fn_clamp_ped_new_health"))
            .unwrap_or(0);
        t.fn_can_ped_be_incapacitated = rva_hex!("can_ped_be_incapacitated")
            .or_else(|| rva_hex!("fn_can_ped_be_incapacitated"))
            .unwrap_or(0);
        t.fn_ped_zone_player_dmg_block = rva_hex!("ped_zone_player_dmg_block")
            .or_else(|| rva_hex!("fn_ped_zone_player_dmg_block"))
            .unwrap_or(0);
        t.fn_can_attacker_damage_victim = rva_hex!("can_attacker_damage_victim")
            .or_else(|| rva_hex!("fn_can_attacker_damage_victim"))
            .unwrap_or(0);
        t.fn_veh_mod_comp_set_kit_hash = rva_hex!("veh_mod_comp_set_kit_hash")
            .or_else(|| rva_hex!("fn_veh_mod_comp_set_kit_hash"))
            .unwrap_or(0);
        t.fn_veh_mod_comp_set_preset_hash = rva_hex!("veh_mod_comp_set_preset_hash")
            .or_else(|| rva_hex!("fn_veh_mod_comp_set_preset_hash"))
            .unwrap_or(0);
        t.fn_veh_mod_kit_collect_items = rva_hex!("veh_mod_kit_collect_items")
            .or_else(|| rva_hex!("fn_veh_mod_kit_collect_items"))
            .unwrap_or(0);
        t.fn_get_player_ignore_pool_entry = rva_hex!("get_player_ignore_pool_entry")
            .or_else(|| rva_hex!("fn_get_player_ignore_pool_entry"))
            .unwrap_or(0);
        // Stage 2 (`v4.0.0` `#1294`): 1:1 Story Co-Op, PD angular velocity, and `GH #32` Nine1Nine!
        t.g_script_handler_mgr = rva_hex!("g_script_handler_mgr").unwrap_or(0);
        t.g_script_entity_ext_id = rva_hex!("g_script_entity_ext_id").unwrap_or(0);
        t.g_script_entity_ext_pool = rva_hex!("g_script_entity_ext_pool").unwrap_or(0);
        t.g_secondary_cutscene_handle = rva_hex!("g_secondary_cutscene_handle").unwrap_or(0);
        t.g_block_non_temp_global_flag = rva_hex!("g_block_non_temp_global_flag").unwrap_or(0);
        t.fn_entity_get_script_handler = rva_hex!("entity_get_script_handler")
            .or_else(|| rva_hex!("fn_entity_get_script_handler"))
            .unwrap_or(0);
        t.fn_get_protagonist_ped_by_stats_key = rva_hex!("get_protagonist_ped_by_stats_key")
            .or_else(|| rva_hex!("fn_get_protagonist_ped_by_stats_key"))
            .unwrap_or(0);
        t.fn_get_protag_entry_for_ped = rva_hex!("get_protag_entry_for_ped")
            .or_else(|| rva_hex!("fn_get_protag_entry_for_ped"))
            .unwrap_or(0);
        t.fn_get_active_cutscene_anim_scene = rva_hex!("get_active_cutscene_anim_scene")
            .or_else(|| rva_hex!("fn_get_active_cutscene_anim_scene"))
            .unwrap_or(0);
        t.fn_resolve_anim_scene_by_id = rva_hex!("resolve_anim_scene_by_id")
            .or_else(|| rva_hex!("fn_resolve_anim_scene_by_id"))
            .unwrap_or(0);
        t.fn_anim_scene_get_playback_list_hash = rva_hex!("anim_scene_get_playback_list_hash")
            .or_else(|| rva_hex!("fn_anim_scene_get_playback_list_hash"))
            .unwrap_or(0);
        t.fn_init_anim_scene_handle = rva_hex!("init_anim_scene_handle")
            .or_else(|| rva_hex!("fn_init_anim_scene_handle"))
            .unwrap_or(0);
        t.fn_create_anim_scene_raw = rva_hex!("create_anim_scene_raw")
            .or_else(|| rva_hex!("fn_create_anim_scene_raw"))
            .unwrap_or(0);
        t.fn_load_anim_scene = rva_hex!("load_anim_scene")
            .or_else(|| rva_hex!("fn_load_anim_scene"))
            .unwrap_or(0);
        t.fn_is_anim_scene_loaded = rva_hex!("is_anim_scene_loaded")
            .or_else(|| rva_hex!("fn_is_anim_scene_loaded"))
            .unwrap_or(0);
        t.fn_start_anim_scene = rva_hex!("start_anim_scene")
            .or_else(|| rva_hex!("fn_start_anim_scene"))
            .unwrap_or(0);
        t.fn_stop_anim_scene = rva_hex!("stop_anim_scene")
            .or_else(|| rva_hex!("fn_stop_anim_scene"))
            .unwrap_or(0);
        t.fn_delete_anim_scene = rva_hex!("delete_anim_scene")
            .or_else(|| rva_hex!("fn_delete_anim_scene"))
            .unwrap_or(0);
        t.fn_is_anim_scene_running = rva_hex!("is_anim_scene_running")
            .or_else(|| rva_hex!("fn_is_anim_scene_running"))
            .unwrap_or(0);
        t.fn_is_anim_scene_finished = rva_hex!("is_anim_scene_finished")
            .or_else(|| rva_hex!("fn_is_anim_scene_finished"))
            .unwrap_or(0);
        t.fn_set_anim_scene_rate = rva_hex!("set_anim_scene_rate")
            .or_else(|| rva_hex!("fn_set_anim_scene_rate"))
            .unwrap_or(0);
        t.fn_set_anim_scene_origin_mat = rva_hex!("set_anim_scene_origin_mat")
            .or_else(|| rva_hex!("fn_set_anim_scene_origin_mat"))
            .unwrap_or(0);
        t.fn_phys_comp_set_ang_vel = rva_hex!("phys_comp_set_ang_vel")
            .or_else(|| rva_hex!("fn_phys_comp_set_ang_vel"))
            .unwrap_or(0);
        t.fn_phys_comp_set_vel_and_ang_vel = rva_hex!("phys_comp_set_vel_and_ang_vel")
            .or_else(|| rva_hex!("fn_phys_comp_set_vel_and_ang_vel"))
            .unwrap_or(0);
        t.fn_phys_comp_get_ang_vel = rva_hex!("phys_comp_get_ang_vel")
            .or_else(|| rva_hex!("fn_phys_comp_get_ang_vel"))
            .unwrap_or(0);
        t.fn_get_ped_event_comp = rva_hex!("get_ped_event_comp")
            .or_else(|| rva_hex!("fn_get_ped_event_comp"))
            .unwrap_or(0);
        t.fn_ped_event_comp_set_block_non_temp = rva_hex!("ped_event_comp_set_block_non_temp")
            .or_else(|| rva_hex!("fn_ped_event_comp_set_block_non_temp"))
            .unwrap_or(0);
        t.fn_ped_event_comp_set_block_override = rva_hex!("ped_event_comp_set_block_override")
            .or_else(|| rva_hex!("fn_ped_event_comp_set_block_override"))
            .unwrap_or(0);
        t.fn_ped_is_blocking_non_temp_events = rva_hex!("ped_is_blocking_non_temp_events")
            .or_else(|| rva_hex!("fn_ped_is_blocking_non_temp_events"))
            .unwrap_or(0);
        t.fn_ped_set_blocking_non_temp_full = rva_hex!("ped_set_blocking_non_temp_full")
            .or_else(|| rva_hex!("fn_ped_set_blocking_non_temp_full"))
            .unwrap_or(0);
        // Stage 2 `#1310` (`GH #86` + `GH #83`)
        t.cam_dominant_director_ptr = rva_hex!("cam_dominant_director_ptr").unwrap_or(0);
        t.cam_active_director_count = rva_hex!("cam_active_director_count").unwrap_or(0);
        t.cam_dominant_camera_ptr = rva_hex!("cam_dominant_camera_ptr").unwrap_or(0);
        t.cam_flag_cutscene_or_cin = rva_hex!("cam_flag_cutscene_or_cin").unwrap_or(0);
        t.cam_flag_script_dir_rendering = rva_hex!("cam_flag_script_dir_rendering").unwrap_or(0);
        t.cam_flag_native_or_script_fp = rva_hex!("cam_flag_native_or_script_fp").unwrap_or(0);
        t.cam_flag_fp_shooter_aim_scope = rva_hex!("cam_flag_fp_shooter_aim_scope").unwrap_or(0);
        t.cam_flag_tp_follow_dominant = rva_hex!("cam_flag_tp_follow_dominant").unwrap_or(0);
        t.cam_flag_view_mode_fp = rva_hex!("cam_flag_view_mode_fp").unwrap_or(0);
        t.cam_anim_scene_dir = rva_hex!("cam_anim_scene_dir").unwrap_or(0);
        t.g_protag_mgr = rva_hex!("g_protag_mgr").unwrap_or(0);
        t.cam_orbit_pos_vt = rva_hex!("cam_orbit_pos_vt").unwrap_or(0);
        t.cam_dir_fp_scope_off = rva_hex!("cam_dir_fp_scope_off").unwrap_or(0);
        t.pi_lockon_targeting_off = rva_hex!("pi_lockon_targeting_off").unwrap_or(0);
        t.fn_cam_orbit_pos_update = rva_hex!("cam_orbit_pos_update")
            .or_else(|| rva_hex!("fn_cam_orbit_pos_update"))
            .unwrap_or(0);
        t.fn_stat_sync_set_int = rva_hex!("stat_sync_set_int")
            .or_else(|| rva_hex!("fn_stat_sync_set_int"))
            .unwrap_or(0);
        t.fn_stat_sync_set_float = rva_hex!("stat_sync_set_float")
            .or_else(|| rva_hex!("fn_stat_sync_set_float"))
            .unwrap_or(0);
        t.fn_stat_sync_set_u32 = rva_hex!("stat_sync_set_u32")
            .or_else(|| rva_hex!("fn_stat_sync_set_u32"))
            .unwrap_or(0);
        t.fn_stat_sync_write_raw = rva_hex!("stat_sync_write_raw")
            .or_else(|| rva_hex!("fn_stat_sync_write_raw"))
            .unwrap_or(0);
        t.fn_stats_mgr_drain = rva_hex!("stats_mgr_drain")
            .or_else(|| rva_hex!("fn_stats_mgr_drain"))
            .unwrap_or(0);
        t.fn_stats_fire_fitness_event94 = rva_hex!("stats_fire_fitness_event94")
            .or_else(|| rva_hex!("fn_stats_fire_fitness_event94"))
            .unwrap_or(0);
        t.fn_stats_fire_workout_event95 = rva_hex!("stats_fire_workout_event95")
            .or_else(|| rva_hex!("fn_stats_fire_workout_event95"))
            .unwrap_or(0);
        // Schema v64 (`v4.1.0` `#1351`)
        t.g_active_explosions_lock = rva_hex!("g_active_explosions_lock").unwrap_or(0);
        t.g_active_explosions = rva_hex!("g_active_explosions").unwrap_or(0);
        t.g_mission_flag = rva_hex!("g_mission_flag").unwrap_or(0);
        t.g_scripted_interaction_cooldowns = rva_hex!("g_scripted_interaction_cooldowns").unwrap_or(0);
        t.g_scripted_interaction_cooldowns_count =
            rva_hex!("g_scripted_interaction_cooldowns_count").unwrap_or(0);
        t.g_interaction_cooldown_clock = rva_hex!("g_interaction_cooldown_clock").unwrap_or(0);
        t.g_script_char_physique = rva_hex!("g_script_char_physique").unwrap_or(0);
        t.g_script_domain_mgr_array = rva_hex!("g_script_domain_mgr_array").unwrap_or(0);
        t.g_disable_shocking_events = rva_hex!("g_disable_shocking_events").unwrap_or(0);
        t.g_suppress_shocking_events_next_frame =
            rva_hex!("g_suppress_shocking_events_next_frame").unwrap_or(0);
        t.g_suppress_agitation_events_next_frame =
            rva_hex!("g_suppress_agitation_events_next_frame").unwrap_or(0);
        t.g_shocking_event_range_mult = rva_hex!("g_shocking_event_range_mult").unwrap_or(0);
        t.fn_is_ped_shooting = rva_hex!("is_ped_shooting").unwrap_or(0);
        t.fn_is_ped_aiming = rva_hex!("is_ped_aiming").unwrap_or(0);
        t.fn_is_ped_reloading = rva_hex!("is_ped_reloading").unwrap_or(0);
        t.fn_is_ped_in_melee_combat = rva_hex!("is_ped_in_melee_combat").unwrap_or(0);
        t.fn_get_selected_ped_weapon = rva_hex!("get_selected_ped_weapon").unwrap_or(0);
        t.fn_get_current_ped_weapon_entity = rva_hex!("get_current_ped_weapon_entity").unwrap_or(0);
        t.fn_task_force_shoot_at_coord_while_aiming =
            rva_hex!("task_force_shoot_at_coord_while_aiming").unwrap_or(0);
        t.fn_add_explosion_basic = rva_hex!("add_explosion_basic").unwrap_or(0);
        t.fn_add_owned_explosion = rva_hex!("add_owned_explosion").unwrap_or(0);
        t.fn_veh_is_siren_on = rva_hex!("veh_is_siren_on").unwrap_or(0);
        t.fn_veh_set_emergency_siren_state = rva_hex!("veh_set_emergency_siren_state").unwrap_or(0);
        t.fn_veh_start_horn_direct = rva_hex!("veh_start_horn_direct").unwrap_or(0);
        t.fn_veh_stop_horn_direct = rva_hex!("veh_stop_horn_direct").unwrap_or(0);
        t.fn_veh_set_lights_direct = rva_hex!("veh_set_lights_direct").unwrap_or(0);
        t.fn_veh_set_fullbeam_direct = rva_hex!("veh_set_fullbeam_direct").unwrap_or(0);
        t.fn_veh_get_roof_state_by_id = rva_hex!("veh_get_roof_state_by_id").unwrap_or(0);
        t.fn_veh_lower_roof_by_id = rva_hex!("veh_lower_roof_by_id").unwrap_or(0);
        t.fn_veh_raise_roof_by_id = rva_hex!("veh_raise_roof_by_id").unwrap_or(0);
        t.fn_veh_is_tyre_burst = rva_hex!("veh_is_tyre_burst").unwrap_or(0);
        t.fn_veh_set_tyre_burst = rva_hex!("veh_set_tyre_burst").unwrap_or(0);
        t.fn_veh_set_tyre_fixed = rva_hex!("veh_set_tyre_fixed").unwrap_or(0);
        t.fn_veh_get_radio_emitter = rva_hex!("veh_get_radio_emitter").unwrap_or(0);
        t.fn_radio_build_tune_request = rva_hex!("radio_build_tune_request").unwrap_or(0);
        t.fn_veh_radio_emitter_tune = rva_hex!("veh_radio_emitter_tune").unwrap_or(0);
        t.fn_task_enter_vehicle = rva_hex!("task_enter_vehicle").unwrap_or(0);
        t.fn_task_leave_vehicle = rva_hex!("task_leave_vehicle").unwrap_or(0);
        t.fn_task_leave_any_vehicle = rva_hex!("task_leave_any_vehicle").unwrap_or(0);
        t.fn_blip_add_for_coords = rva_hex!("blip_add_for_coords").unwrap_or(0);
        t.fn_blip_create_resource_direct = rva_hex!("blip_create_resource_direct").unwrap_or(0);
        t.fn_blip_destroy_resource_direct = rva_hex!("blip_destroy_resource_direct").unwrap_or(0);
        t.fn_blip_resolve_ptr = rva_hex!("blip_resolve_ptr").unwrap_or(0);
        t.fn_blip_set_objective_direct = rva_hex!("blip_set_objective_direct").unwrap_or(0);
        t.fn_set_blip_coords = rva_hex!("set_blip_coords").unwrap_or(0);
        t.fn_set_blip_sprite = rva_hex!("set_blip_sprite").unwrap_or(0);
        t.fn_blip_add_modifier = rva_hex!("blip_add_modifier").unwrap_or(0);
        t.fn_remove_blip = rva_hex!("remove_blip").unwrap_or(0);
        t.fn_set_objective_blip_active = rva_hex!("set_objective_blip_active").unwrap_or(0);
        t.fn_hair_color_presets_lookup = rva_hex!("hair_color_presets_lookup").unwrap_or(0);
        t.fn_metaped_item_query_hash_array_tag =
            rva_hex!("metaped_item_query_hash_array_tag").unwrap_or(0);
        t.fn_metaped_item_query_single_hash_tag =
            rva_hex!("metaped_item_query_single_hash_tag").unwrap_or(0);
        t.fn_resolve_metaped_draw_comp = rva_hex!("resolve_metaped_draw_comp").unwrap_or(0);
        t.fn_hair_color_preset_stream_req = rva_hex!("hair_color_preset_stream_req").unwrap_or(0);
        t.fn_apply_hair_color_to_draw_comp = rva_hex!("apply_hair_color_to_draw_comp").unwrap_or(0);
        t.fn_cooldown_mgr_clear_all = rva_hex!("cooldown_mgr_clear_all").unwrap_or(0);
        t.fn_veh_color_comp_set_combo_idx = rva_hex!("veh_color_comp_set_combo_idx").unwrap_or(0);
        t.fn_veh_audio_get_engine_name_hash = rva_hex!("veh_audio_get_engine_name_hash").unwrap_or(0);
        t.fn_inv_get_id_from_vehicle = rva_hex!("inv_get_id_from_vehicle").unwrap_or(0);
        t.fn_inv_get_linked_inv = rva_hex!("inv_get_linked_inv").unwrap_or(0);
        t.fn_inv_item_meta_is_protected_tool = rva_hex!("inv_item_meta_is_protected_tool").unwrap_or(0);
        t.fn_remove_all_shocking_events = rva_hex!("remove_all_shocking_events").unwrap_or(0);
        t.fn_absolve_ped_from_witnesses = rva_hex!("absolve_ped_from_witnesses").unwrap_or(0);
        t.veh_paint_cat_wheel = rva_hex!("veh_paint_cat_wheel").unwrap_or(0) as u32;
        t.veh_paint_cat_wheel_rim2 = rva_hex!("veh_paint_cat_wheel_rim2").unwrap_or(0) as u32;
        t.veh_paint_cat_wheel_rim3 = rva_hex!("veh_paint_cat_wheel_rim3").unwrap_or(0) as u32;
        t.veh_base_palette_store_ptr = rva_hex!("veh_base_palette_store_ptr").unwrap_or(0);
        t.veh_spec_palette_store_ptr = rva_hex!("veh_spec_palette_store_ptr").unwrap_or(0);
        t.veh_metallic_spec_palette_store_ptr =
            rva_hex!("veh_metallic_spec_palette_store_ptr").unwrap_or(0);
        t.fn_veh_mod_comp_flush_color_state = rva_hex!("veh_mod_comp_flush_color_state")
            .or_else(|| rva_hex!("fn_veh_mod_comp_flush_color_state"))
            .unwrap_or(0);
        t.fn_inv_lookup_slot_chain = rva_hex!("inv_lookup_slot_chain").unwrap_or(0);
        t.fn_veh_mod_item_init_bit0_query = rva_hex!("veh_mod_item_init_bit0_query").unwrap_or(0);
        t.fn_veh_mod_item_resolve_attr = rva_hex!("veh_mod_item_resolve_attr").unwrap_or(0);
        t.g_proj_detonable_count = rva_hex!("g_proj_detonable_count").unwrap_or(0);
        t.fn_proj_safezone_update = rva_hex!("proj_safezone_update").unwrap_or(0);
        t.fn_proj_has_detonable = rva_hex!("proj_has_detonable").unwrap_or(0);
        t.g_input_action_map = rva_hex!("g_input_action_map").unwrap_or(0);
        t.fn_lookup_input_action_id = rva_hex!("lookup_input_action_id").unwrap_or(0);
        t.fn_ui_exec_draw_list = rva_hex!("ui_exec_draw_list")
            .or_else(|| rva_hex!("fn_ui_exec_draw_list"))
            .unwrap_or(0);
        t.fn_ui_filter_system = rva_hex!("ui_filter_system")
            .or_else(|| rva_hex!("fn_ui_filter_system"))
            .unwrap_or(0);
        t.fn_cooldown_mgr_clear_1 = rva_hex!("cooldown_mgr_clear_1").unwrap_or(0);
        t.fn_cooldown_mgr_clear_2 = rva_hex!("cooldown_mgr_clear_2").unwrap_or(0);
        t.fn_cooldown_mgr_clear_3 = rva_hex!("cooldown_mgr_clear_3").unwrap_or(0);
        t.fn_cooldown_mgr_clear_4 = rva_hex!("cooldown_mgr_clear_4").unwrap_or(0);
        t.g_cooldown_mgr_counter = rva_hex!("g_cooldown_mgr_counter").unwrap_or(0);
        t.fn_get_veh_lockon_comp = rva_hex!("get_veh_lockon_comp").unwrap_or(0);
        t.g_crime_report_tunables = rva_hex!("g_crime_report_tunables").unwrap_or(0);
        t.fn_get_entity_from_ph_handle = rva_hex!("get_entity_from_ph_handle")
            .or_else(|| rva_hex!("fn_get_entity_from_ph_handle"))
            .unwrap_or(0);
        t.g_ui_feed_mgr = rva_hex!("g_ui_feed_mgr").unwrap_or(0);
        t.g_ui_feed_mgr_alias = rva_hex!("g_ui_feed_mgr_alias").unwrap_or(0);
        t.fn_get_uifeed_mgr = rva_hex!("get_uifeed_mgr")
            .or_else(|| rva_hex!("fn_get_uifeed_mgr"))
            .unwrap_or(0);
        t.fn_uifeed_msg_base_init = rva_hex!("uifeed_msg_base_init")
            .or_else(|| rva_hex!("fn_uifeed_msg_base_init"))
            .unwrap_or(0);
        t.fn_uifeed_subtitle_ctor = rva_hex!("uifeed_subtitle_ctor")
            .or_else(|| rva_hex!("fn_uifeed_subtitle_ctor"))
            .unwrap_or(0);
        t.fn_uifeed_post_objective = rva_hex!("uifeed_post_objective")
            .or_else(|| rva_hex!("fn_uifeed_post_objective"))
            .unwrap_or(0);
        t.fn_uifeed_post_subtitle = rva_hex!("uifeed_post_subtitle")
            .or_else(|| rva_hex!("fn_uifeed_post_subtitle"))
            .unwrap_or(0);
        t.fn_uifeed_clear_channel = rva_hex!("uifeed_clear_channel")
            .or_else(|| rva_hex!("fn_uifeed_clear_channel"))
            .unwrap_or(0);
        t.vtbl_uifeed_obj_a = rva_hex!("vtbl_uifeed_obj_a").unwrap_or(0);
        t.vtbl_uifeed_obj_b = rva_hex!("vtbl_uifeed_obj_b").unwrap_or(0);
        t.vtbl_uifeed_sub = rva_hex!("vtbl_uifeed_sub").unwrap_or(0);
        t.g_blip_mgr = rva_hex!("g_blip_mgr").unwrap_or(0);
        t.fn_get_blip_mgr = rva_hex!("get_blip_mgr")
            .or_else(|| rva_hex!("fn_get_blip_mgr"))
            .unwrap_or(0);
        t.fn_blip_create_inner = rva_hex!("blip_create_inner")
            .or_else(|| rva_hex!("fn_blip_create_inner"))
            .unwrap_or(0);
        t.fn_blip_destroy_by_handle = rva_hex!("blip_destroy_by_handle")
            .or_else(|| rva_hex!("fn_blip_destroy_by_handle"))
            .unwrap_or(0);
        t.fn_blip_set_name = rva_hex!("blip_set_name")
            .or_else(|| rva_hex!("fn_blip_set_name"))
            .unwrap_or(0);
        t.fn_blip_name_holder_ctor = rva_hex!("blip_name_holder_ctor")
            .or_else(|| rva_hex!("fn_blip_name_holder_ctor"))
            .unwrap_or(0);
        t.fn_blip_set_name_inner = rva_hex!("blip_set_name_inner")
            .or_else(|| rva_hex!("fn_blip_set_name_inner"))
            .unwrap_or(0);
        t.fn_blip_name_holder_dtor = rva_hex!("blip_name_holder_dtor")
            .or_else(|| rva_hex!("fn_blip_name_holder_dtor"))
            .unwrap_or(0);
        t.fn_blip_set_radius = rva_hex!("blip_set_radius")
            .or_else(|| rva_hex!("fn_blip_set_radius"))
            .unwrap_or(0);
        t.vtbl_blip_loc_point = rva_hex!("vtbl_blip_loc_point").unwrap_or(0);
        t.vtbl_blip_loc_radius = rva_hex!("vtbl_blip_loc_radius").unwrap_or(0);
        t.g_blip_style_store_data = rva_hex!("g_blip_style_store_data").unwrap_or(0);
        t.g_blip_style_store_count = rva_hex!("g_blip_style_store_count").unwrap_or(0);
        t.g_blip_default_entity_style = rva_hex!("g_blip_default_entity_style").unwrap_or(0);
        t.fn_blip_style_bsearch = rva_hex!("blip_style_bsearch")
            .or_else(|| rva_hex!("fn_blip_style_bsearch"))
            .unwrap_or(0);
        t.g_mission_objective_mgr = rva_hex!("g_mission_objective_mgr").unwrap_or(0);
        t.fn_objective_set_text = rva_hex!("objective_set_text")
            .or_else(|| rva_hex!("fn_objective_set_text"))
            .unwrap_or(0);
        t.fn_objective_show = rva_hex!("objective_show")
            .or_else(|| rva_hex!("fn_objective_show"))
            .unwrap_or(0);
        t.fn_objective_clear = rva_hex!("objective_clear")
            .or_else(|| rva_hex!("fn_objective_clear"))
            .unwrap_or(0);
        t.g_subtitle_ui_mgr = rva_hex!("g_subtitle_ui_mgr").unwrap_or(0);
        t.fn_subtitle_post_plain = rva_hex!("subtitle_post_plain")
            .or_else(|| rva_hex!("fn_subtitle_post_plain"))
            .unwrap_or(0);
        t.fn_subtitle_remove_handle = rva_hex!("subtitle_remove_handle")
            .or_else(|| rva_hex!("fn_subtitle_remove_handle"))
            .unwrap_or(0);
        t.fn_interior_proxy_set_required_state = rva_hex!("interior_proxy_set_required_state")
            .or_else(|| rva_hex!("fn_interior_proxy_set_required_state"))
            .unwrap_or(0);
        t.fn_resolve_object_handle = rva_hex!("resolve_object_handle")
            .or_else(|| rva_hex!("fn_resolve_object_handle"))
            .unwrap_or(0);
        t.fn_entity_dmg_info_init = rva_hex!("entity_dmg_info_init")
            .or_else(|| rva_hex!("fn_entity_dmg_info_init"))
            .unwrap_or(0);
        t.fn_entity_apply_damage = rva_hex!("entity_apply_damage")
            .or_else(|| rva_hex!("fn_entity_apply_damage"))
            .unwrap_or(0);
        t.fn_entity_dmg_info_dtor = rva_hex!("entity_dmg_info_dtor")
            .or_else(|| rva_hex!("fn_entity_dmg_info_dtor"))
            .unwrap_or(0);
        t.g_dmg_default_param = rva_hex!("g_dmg_default_param").unwrap_or(0);
        t.g_cam_fade_alpha = rva_hex!("g_cam_fade_alpha").unwrap_or(0);
        t.g_cam_fade_flags = rva_hex!("g_cam_fade_flags").unwrap_or(0);
        t.g_cam_fade_priority = rva_hex!("g_cam_fade_priority").unwrap_or(0);
        t.fn_cam_request_fade = rva_hex!("cam_request_fade")
            .or_else(|| rva_hex!("fn_cam_request_fade"))
            .unwrap_or(0);
        t.fn_is_screen_faded_out = rva_hex!("is_screen_faded_out")
            .or_else(|| rva_hex!("fn_is_screen_faded_out"))
            .unwrap_or(0);
        t.fn_is_screen_fading = rva_hex!("is_screen_fading")
            .or_else(|| rva_hex!("fn_is_screen_fading"))
            .unwrap_or(0);
        t.fn_is_screen_fading_in = rva_hex!("is_screen_fading_in")
            .or_else(|| rva_hex!("fn_is_screen_fading_in"))
            .unwrap_or(0);
        t.fn_is_screen_fading_out = rva_hex!("is_screen_fading_out")
            .or_else(|| rva_hex!("fn_is_screen_fading_out"))
            .unwrap_or(0);
        t.g_random_event_flag = rva_hex!("g_random_event_flag").unwrap_or(0);
        t.rva_set_mission_flag_call_site = rva_hex!("rva_set_mission_flag_call_site")
            .or_else(|| rva_hex!("set_mission_flag_call_site"))
            .unwrap_or(0);
        t.fn_set_mission_flag_inner = rva_hex!("set_mission_flag_inner")
            .or_else(|| rva_hex!("fn_set_mission_flag_inner"))
            .unwrap_or(0);
        t.fn_get_ped_task_summary_comp = rva_hex!("get_ped_task_summary_comp")
            .or_else(|| rva_hex!("fn_get_ped_task_summary_comp"))
            .unwrap_or(0);
        t.fn_task_summary_find_task = rva_hex!("task_summary_find_task")
            .or_else(|| rva_hex!("fn_task_summary_find_task"))
            .unwrap_or(0);
        t.g_is_changing_player_ped = rva_hex!("g_is_changing_player_ped").unwrap_or(0);
        t.g_anim_scene_spinlock_arr = rva_hex!("g_anim_scene_spinlock_arr").unwrap_or(0);
        t.fn_spinlock_acquire = rva_hex!("spinlock_acquire")
            .or_else(|| rva_hex!("fn_spinlock_acquire"))
            .unwrap_or(0);
        t.fn_spinlock_release = rva_hex!("spinlock_release")
            .or_else(|| rva_hex!("fn_spinlock_release"))
            .unwrap_or(0);
        t.g_loading_screen_ctx = rva_hex!("g_loading_screen_ctx").unwrap_or(0);
        t.g_loading_screen_active = rva_hex!("g_loading_screen_active").unwrap_or(0);
        t.g_cam_letterbox_req_count = rva_hex!("g_cam_letterbox_req_count").unwrap_or(0);
        t.g_cam_letterbox_blend = rva_hex!("g_cam_letterbox_blend").unwrap_or(0);
        t.g_cam_letterbox_hud_blend = rva_hex!("g_cam_letterbox_hud_blend").unwrap_or(0);
        t.g_ui_hud_letterbox_mgr = rva_hex!("g_ui_hud_letterbox_mgr").unwrap_or(0);
        t.g_cam_script_director = rva_hex!("g_cam_script_director").unwrap_or(0);
        t.fn_cam_script_dir_stop_now = rva_hex!("cam_script_dir_stop_now")
            .or_else(|| rva_hex!("fn_cam_script_dir_stop_now"))
            .unwrap_or(0);
        t.fn_cam_script_dir_destroy_all = rva_hex!("cam_script_dir_destroy_all")
            .or_else(|| rva_hex!("fn_cam_script_dir_destroy_all"))
            .unwrap_or(0);
        t.g_game_mode_mgr = rva_hex!("g_game_mode_mgr").unwrap_or(0);
        t.fn_mark_game_mode_for_exit = rva_hex!("mark_game_mode_for_exit")
            .or_else(|| rva_hex!("fn_mark_game_mode_for_exit"))
            .unwrap_or(0);
        t.fn_launch_game_mode = rva_hex!("launch_game_mode")
            .or_else(|| rva_hex!("fn_launch_game_mode"))
            .unwrap_or(0);

        let mut vmc = disk_text.map(parse_veh_mod_categories).unwrap_or_default();
        if vmc.is_empty() && use_embedded_extras {
            vmc = decode_embedded_veh_mod_categories();
        }
        t.veh_mod_categories = vmc;

        let mut bveh = disk_text.map(parse_builtin_vehicles).unwrap_or_default();
        if bveh.is_empty() && use_embedded_extras {
            bveh = decode_embedded_builtin_vehicles();
        }
        t.builtin_vehicles = bveh;
        t
    }

    /// Resolves a human-readable vehicle mod category label from `veh_mod_categories` by hash.
    pub fn veh_mod_category_label(&self, cat_hash: u32) -> Option<&str> {
        if cat_hash == 0 {
            return None;
        }
        self.veh_mod_categories
            .iter()
            .find(|(_, h)| *h == cat_hash)
            .map(|(label, _)| label.as_str())
    }

    /// Resolves a vehicle mod category hash from `veh_mod_categories` by case-insensitive label.
    pub fn veh_mod_category_hash(&self, label: &str) -> u32 {
        self.veh_mod_categories
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(label))
            .map_or(0, |(_, h)| *h)
    }

    /// Looks up any named RVA by compile-time/runtime FNV-1a 64-bit hash (zero key strings in RAM/binary!).
    pub fn lookup_by_name(&self, key: &str) -> Option<u64> {
        let k = key.trim();
        if k.is_empty() {
            return None;
        }
        let h = fnv1a_64(k);
        if let Some(&v) = self.raw_rvas.get(&h)
            && v != 0
        {
            return Some(v);
        }
        const K_LOCAL_PLAYER_PED: u64 = fnv1a_64("local_player_ped");
        const K_CURRENT_VEHICLE: u64 = fnv1a_64("current_vehicle");
        const K_CAM_MAT_BASE: u64 = fnv1a_64("cam_mat_base");
        const K_PED_POOL: u64 = fnv1a_64("ped_pool");
        const K_VEHICLE_POOL: u64 = fnv1a_64("vehicle_pool");
        const K_OBJECT_POOL: u64 = fnv1a_64("object_pool");
        const K_NET_PLAYER_POOL: u64 = fnv1a_64("net_player_pool");
        const K_WEATHER_STRUCT: u64 = fnv1a_64("weather_struct");
        const K_WORLD_GRAVITY_SCALE: u64 = fnv1a_64("world_gravity_scale");
        const K_CLOCK_DATETIME: u64 = fnv1a_64("clock_datetime");
        const K_CLOCK_PAUSE_FLAG: u64 = fnv1a_64("clock_pause_flag");
        const K_CLOCK_MS_PER_MINUTE: u64 = fnv1a_64("clock_ms_per_minute");
        const K_MAIN_TICK_CALLSITE: u64 = fnv1a_64("main_tick_callsite");
        const K_PED_POS_PACKED: u64 = fnv1a_64("ped_pos_packed");
        const K_PED_FORWARD_VEC: u64 = fnv1a_64("ped_forward_vec");
        const K_PED_RIGHT_VEC: u64 = fnv1a_64("ped_right_vec");
        const K_PED_UP_VEC: u64 = fnv1a_64("ped_up_vec");
        const K_PED_ENTITY_ID: u64 = fnv1a_64("ped_entity_id");
        const K_MAX_WANTED_LEVEL: u64 = fnv1a_64("max_wanted_level");
        const K_SET_WANTED_LEVEL: u64 = fnv1a_64("set_wanted_level");
        const K_GET_TEXT_BY_HASH: u64 = fnv1a_64("get_text_by_hash");
        let v = match h {
            K_LOCAL_PLAYER_PED => self.local_player_ped,
            K_CURRENT_VEHICLE => self.current_vehicle,
            K_CAM_MAT_BASE => self.cam_mat_base,
            K_PED_POOL => self.ped_pool,
            K_VEHICLE_POOL => self.vehicle_pool,
            K_OBJECT_POOL => self.object_pool,
            K_NET_PLAYER_POOL => self.net_player_pool,
            K_WEATHER_STRUCT => self.weather_struct,
            K_WORLD_GRAVITY_SCALE => self.world_gravity_scale,
            K_CLOCK_DATETIME => self.clock_datetime,
            K_CLOCK_PAUSE_FLAG => self.clock_pause_flag,
            K_CLOCK_MS_PER_MINUTE => self.clock_ms_per_minute,
            K_MAIN_TICK_CALLSITE => self.main_tick_callsite,
            K_PED_POS_PACKED => self.ped_pos_packed,
            K_PED_FORWARD_VEC => self.ped_forward_vec,
            K_PED_RIGHT_VEC => self.ped_right_vec,
            K_PED_UP_VEC => self.ped_up_vec,
            K_PED_ENTITY_ID => self.ped_entity_id,
            K_MAX_WANTED_LEVEL => self.max_wanted_level,
            K_SET_WANTED_LEVEL => self.fn_set_wanted_level,
            K_GET_TEXT_BY_HASH => self.fn_get_text_by_hash,
            _ => 0,
        };
        (v != 0).then_some(v)
    }

    pub fn populated_count(&self) -> usize {
        [
            self.local_player_ped,
            self.current_vehicle,
            self.ped_pool,
            self.vehicle_pool,
            self.object_pool,
            self.net_player_pool,
            self.weather_struct,
            self.clock_datetime,
            self.clock_pause_flag,
            self.clock_ms_per_minute,
            self.cheat_table,
            self.cheat_flags_base,
            self.model_info_bitset,
            self.model_info_array,
            self.model_info_buckets,
            self.ped_density_mult_1,
            self.veh_density_mult_1,
            self.waypoint_active,
            self.waypoint_pos,
            self.gps_waypoint_active,
            self.gps_waypoint_pos,
            self.item_info_table,
            self.weapon_info_table,
            self.item_info_base,
            self.inv_item_db,
            self.loadout_table_ptr,
            self.loadout_table_count,
            self.inv_add_item_req_vtable,
            self.main_tick_callsite,
            self.main_tick_orig_target,
            self.cam_update_callsite,
            self.cam_update_orig_target,
            self.skin_mtx_callsite,
            self.skin_mtx_orig_target,
            self.skin_mtx_lod_callsite_1,
            self.skin_mtx_lod_callsite_2,
            self.skin_mtx_lod_orig_target,
            self.skin_mtx_mp_callsite_1,
            self.skin_mtx_mp_callsite_2,
            self.skin_mtx_mp_callsite_3,
            self.skin_mtx_mp_callsite_4,
            self.skin_mtx_mp_callsite_5,
            self.skin_mtx_mp_orig_target,
            self.skin_mtx_ped_callsite,
            self.skin_mtx_ped_orig_target,
            self.fn_get_model_id_from_hash64,
            self.fn_spawn_cheat_vehicle,
            self.fn_replenish_and_repair,
            self.fn_ped_replenish_silent,
            self.fn_ped_replenish_armor,
            self.fn_vehicle_repair_silent,
            self.fn_set_entity_damage_proof,
            self.fn_get_player_info,
            self.fn_phys_freeze,
            self.fn_phys_unfreeze,
            self.fn_update_entity_world,
            self.fn_ped_teleport,
            self.fn_set_entity_velocity,
            self.fn_get_ped_ragdoll_comp,
            self.fn_get_veh_shader_effect,
            self.fn_get_wanted_comp_ex,
            self.fn_wanted_clear_recognition,
            self.fn_get_active_wanted_incident,
            self.fn_get_ped_net_player,
            self.fn_get_entity_from_handle,
            self.fn_commit_veh_color,
            self.fn_force_weather,
            self.fn_cycle_weather,
            self.fn_set_wanted_level,
            self.fn_clock_set_time,
            self.fn_clock_set_ms_per_minute,
            self.fn_show_cheat_feed,
            self.fn_par_register_structure,
            self.fn_set_entity_alpha,
            self.fn_reset_entity_alpha,
            self.fn_get_ped_config_flags_comp,
            self.fn_get_ped_damage_comp,
            self.fn_get_net_player,
            self.fn_set_police_ignore_player,
            self.fn_set_everyone_ignore_player,
            self.fn_set_everyone_ignore_ped,
            self.fn_set_everyone_ignore_wanted,
            self.fn_set_police_ignore_ped,
            self.fn_set_police_ignore_wanted,
            self.fn_create_object,
            self.fn_create_object_no_offset,
            self.fn_object_params_init,
            self.fn_create_object_direct,
            self.fn_get_object_from_handle,
            self.fn_destroy_entity,
            self.fn_request_model_by_id,
            self.fn_has_model_loaded,
            self.fn_release_model_request,
            self.fn_add_explosion,
            self.fn_expl_substruct_ctor,
            self.fn_get_item_info,
            self.fn_get_weapon_info,
            self.fn_get_ped_inventory,
            self.fn_get_ped_inv_alt,
            self.fn_get_ped_ammo_comp,
            self.fn_get_ped_weapon_mgr,
            self.fn_get_current_weapon,
            self.fn_get_weapon_obj_comp,
            self.fn_give_weapon_to_ped,
            self.fn_give_weapon_inner,
            self.fn_inv_add_weapon,
            self.fn_inv_add_weapon_ammo,
            self.fn_inv_add_item_direct_slot,
            self.fn_inv_add_item_by_hash,
            self.fn_inv_add_item_direct,
            self.fn_has_ped_got_weapon,
            self.fn_equip_ped_weapon,
            self.fn_set_weapon_infinite_ammo,
            self.fn_set_ped_inf_ammo,
            self.fn_set_ped_inf_clip,
            self.fn_set_ammo_in_clip,
            self.fn_refill_weapon_clip,
            self.world_gravity_scale,
            self.fn_set_world_gravity,
            self.fn_remove_all_ped_weapons,
            self.fn_get_ped_seat_warp_comp,
            self.fn_warp_ped_into_vehicle,
            self.fn_veh_door_open,
            self.fn_veh_door_shut,
            self.fn_veh_door_break,
            self.fn_get_veh_dirt_comp,
            self.fn_set_veh_dirt_level,
            self.fn_get_veh_variation_comp,
            self.fn_veh_set_mod_kit,
            self.fn_veh_apply_variation,
            self.fn_veh_set_neon_flags,
            self.fn_get_veh_engine_comp,
            self.fn_inv_get_currency_balance,
            self.fn_get_weapon_component,
            self.fn_set_weapon_comp_flag,
            self.fn_get_ped_variation_comp,
            self.cam_mat_base,
            self.fn_ped_params_ctor,
            self.fn_create_ped_direct,
            self.fn_set_ped_random_variation,
            self.fn_add_ped_to_world,
            self.fn_get_ped_metabolism_comp,
            self.fn_get_ped_stamina_comp,
            self.fn_ped_replenish_stamina,
            self.fn_ped_stamina_set,
            self.fn_get_ped_cores_comp,
            self.fn_replenish_core_full,
            self.fn_ped_replenish_special_cores,
            self.fn_get_ped_special_comp,
            self.fn_ped_refill_special_bar,
            self.fn_ped_clean_damage,
            self.fn_clear_bounty_global,
            self.fn_get_veh_fuel_comp,
            self.fn_veh_refill_fuel_tank,
            self.fn_veh_set_all_fuel_tanks,
            self.fn_veh_set_lights_ex,
            self.fn_veh_set_siren,
            self.fn_veh_set_light_mult,
            self.fn_veh_clear_override_max_speed,
            self.fn_veh_light_build,
            self.fn_veh_set_light_mode,
            self.fn_get_veh_extra_comp,
            self.fn_inv_remove_weapon_item,
            self.fn_inv_remove_item_by_guid,
            self.fn_set_weapon_ammo_type_idx,
            self.fn_get_script_handle_for_entity,
            self.fn_get_ped_task_comp,
            self.fn_clear_ped_tasks,
            self.fn_task_combat_ped,
            self.fn_task_follow_to_offset,
            self.fn_task_hands_up,
            self.fn_task_guard_pos,
            self.fn_set_ped_rel_group_hash,
            self.fn_set_ped_rel_group_default,
            self.fn_add_ped_to_player_group,
            self.fn_get_veh_wheel_comp,
            self.fn_veh_set_tyres_can_burst,
            self.fn_veh_set_reduce_grip,
            self.fn_veh_set_grip_mult,
            self.fn_task_vehicle_chase,
            self.fn_task_vehicle_drive_wander,
            self.fn_task_vehicle_drive_to_coord,
            self.fn_task_use_nearest_scenario_to_pos,
            self.fn_veh_set_shader_wetness,
            self.fn_veh_set_livery_byte,
            self.fn_veh_get_livery_byte,
            self.fn_veh_set_toggle_mod_bit,
            self.fn_veh_set_fuel_rate,
            self.max_wanted_level,
            self.cam_fov_deg,
            self.fn_veh_set_neon_channels,
            self.fn_veh_set_primary_rgb_native,
            self.fn_veh_clear_toggle_mod_bit,
            self.fn_veh_clear_extra_bit2,
            self.fn_veh_set_mod_kit_handle,
            self.fn_veh_set_gravity_enabled,
            self.fn_veh_set_gravity_float,
            self.fn_veh_set_engine_flag_handle,
            self.fn_veh_set_engine_bit_224,
            self.fn_veh_set_engine_bit_228,
            self.fn_veh_set_engine_bit_220,
            self.fn_veh_set_lock_flag,
            self.fn_veh_set_door_control,
            self.fn_veh_set_shader_tint_param,
            self.fn_veh_set_smoke_floats,
            self.fn_wep_set_soot,
            self.fn_wep_set_dirt,
            self.fn_wep_set_rust,
            self.fn_wep_set_never_degrade_native,
            self.fn_weather_set_intensity,
            self.fn_weather_set_override_u32,
            self.fn_world_set_wind_or_scale,
            self.fn_gfx_set_nightvision_fx,
            self.fn_gfx_set_thermal_fx,
            self.weapon_comp_info_table,
            self.meta_ped_outfit_store,
            self.fn_set_new_waypoint,
            self.fn_set_waypoint_off,
            self.fn_wep_get_attach_comp,
            self.fn_wep_comp_list_add,
            self.fn_wep_comp_list_remove,
            self.fn_wep_comp_apply,
            self.fn_get_ped_metaped_comp,
            self.fn_lookup_metaped_outfit,
            self.fn_pick_random_metaped_outfit,
            self.fn_stream_and_apply_metaped_outfit,
            self.fn_apply_metaped_outfit_direct,
            self.fn_veh_get_audio_comp,
            self.fn_veh_get_audio_comp_alt,
            self.fn_veh_set_audio_flag_669,
            self.fn_veh_set_audio_mode_630,
            self.fn_veh_set_audio_flags_118,
            self.ped_density_mult_4,
            self.ped_density_mult_5,
            self.ped_density_mult_6,
            self.body_morph_table,
            self.body_morph_count,
            self.body_morph_axis_ids,
            self.expr_slot_idx_global,
            self.fn_change_player_ped,
            self.fn_ped_set_mission_owner,
            self.fn_ped_refresh_post_swap,
            self.fn_post_swap_flag,
            self.fn_get_post_swap_mgr,
            self.fn_post_swap_mgr_commit,
            self.fn_override_lodscale_this_frame,
            self.fn_set_ped_metaped_expr,
            self.fn_apply_ped_metaped_exprs,
            self.fn_ped_set_scale_metab,
            self.fn_get_ped_expr_slot,
            self.fn_get_ped_anim_owner,
            self.fn_skel_bone_id_to_idx,
            self.fn_get_world_height_at_xy,
            self.waypoint_pin_active,
            self.waypoint_pin_pos,
            self.waypoint_blip_ptr,
            self.gps_route_slot0,
            self.gps_route_slot1,
            self.blip_pool,
            self.player_interaction_mgr,
            u64::from(self.nm_relax_task_hash),
            u64::from(self.strip_base_outfit_hash),
            u64::from(self.strip_underwear_outfit_hash),
            u64::from(self.default_outfit_hash),
            u64::from(self.hands_up_clip_dict_hash),
            self.fn_get_ped_metaped_data,
            self.fn_is_base_body_cat,
            self.fn_metaped_remove_categories,
            self.fn_set_ped_stance,
            self.fn_give_ped_nm_message,
            self.fn_set_ped_can_ragdoll,
            self.fn_set_enable_handcuffs,
            self.fn_set_enable_bound_ankles,
            self.fn_task_duck,
            self.fn_task_cower,
            self.fn_get_protag_mgr,
            self.fn_activate_protag_interactions,
            self.fn_refresh_protag_interactions,
            self.fn_set_ped_into_vehicle_direct,
            self.fn_ped_detach_from_vehicle,
            self.fn_get_veh_seat_mgr,
            self.fn_request_clip_dict_by_hash,
            self.fn_is_clip_dict_loaded,
            self.fn_release_clip_dict_by_hash,
            self.water_manager,
            self.water_height_offset,
            u64::from(self.rel_group_zombie),
            self.zombie_ped_hash_1,
            self.zombie_ped_hash_2,
            self.zombie_ped_hash_3,
            self.fn_set_water_sea_state,
            self.fn_set_water_height_offset,
            self.fn_is_player_free_aiming,
            self.fn_get_entity_player_is_free_aiming_at,
            self.fn_get_player_target_entity,
            self.fn_get_player_comp,
            self.fn_get_ped_weapons,
            self.fn_activate_physics,
            self.fn_set_ped_combat_attributes,
            self.fn_set_ped_combat_movement,
            self.fn_apply_ped_damage_pack,
            self.fn_vfx_ped_lookup_1,
            self.fn_vfx_ped_lookup_2,
            self.fn_vfx_ped_damage_events,
            self.fn_set_ped_ai_flee_flags,
            self.protag_model_hash_0,
            self.protag_model_hash_1,
            u64::from(self.metaped_default_var_hash),
            u64::from(self.hands_up_anim_dict_male),
            u64::from(self.hands_up_anim_dict_female),
            u64::from(self.hands_up_anim_clip),
            self.fn_get_player_swap_mgr,
            self.fn_change_player_ped_mgr,
            self.fn_ped_factory_create_ped,
            self.fn_get_model_info_by_id,
            self.fn_is_model_loaded_by_id,
            self.fn_get_metaped_type,
            self.fn_check_ped_has_metaped,
            self.fn_metaped_lookup_item,
            self.fn_metaped_validate_item_var,
            self.fn_build_metaped_item_handle_12b,
            self.fn_metaped_set_handle_lod_mask,
            self.fn_request_metaped_handle_stream,
            self.fn_is_metaped_handle_loaded,
            self.fn_apply_metaped_item_direct,
            self.fn_remove_shop_item_by_cat,
            self.fn_task_play_anim,
            self.fn_clear_ped_secondary_task,
            self.fn_clear_ped_tasks_immediately,
            self.fn_clear_ped_tasks_both,
            self.fn_replenish_ped_health,
            self.fn_wake_physics,
            self.g_stats_interface,
            self.stat_write_guard_flag,
            self.veh_class_byte,
            self.fn_stat_id_is_valid,
            self.fn_stat_id_is_set,
            self.fn_stat_id_get_int,
            self.fn_stat_id_get_float,
            self.fn_stat_id_get_bool,
            self.fn_stat_id_get_u64,
            self.fn_stat_id_set_int,
            self.fn_stat_id_set_float,
            self.fn_stat_id_set_bool,
            self.fn_stat_id_inc_int,
            self.fn_stat_id_inc_float,
            self.fn_stat_id_set_u32_ext,
            self.fn_stat_map_lookup,
            self.fn_set_ped_height_cm,
            self.fn_set_ped_height_ft_in,
            self.fn_ped_set_metab_3a4,
            self.fn_ped_get_metab_3a4,
            self.fn_ped_reset_metab_374,
            self.fn_get_ped_attribute_comp,
            self.fn_get_veh_variation_comp_fast,
            self.fn_veh_apply_variation_handle,
            self.fn_veh_set_extra_bit1,
            self.fn_is_ped_dead,
            self.g_veh_shop_item_store,
            u64::from(self.veh_paint_cat_primary),
            u64::from(self.veh_paint_cat_secondary),
            u64::from(self.veh_paint_cat_tertiary),
            u64::from(self.veh_paint_cat_trim),
            self.fn_veh_add_mod_item_native,
            self.fn_veh_remove_mod_item_native,
            self.fn_veh_get_paint_item_rgb_native,
            self.fn_veh_get_items_for_category,
            self.fn_veh_get_available_categories,
            self.fn_game_heap_free,
            self.fn_veh_set_color_combo,
            self.fn_veh_get_color_combo_count,
            self.g_script_store,
            self.g_script_store_mod_id,
            self.g_script_store_gen,
            self.g_script_store_slots,
            self.g_script_store_slot_stride,
            self.g_script_store_alloc_bitset,
            self.g_script_store_entries,
            self.g_script_store_entry_count,
            self.g_script_store_buckets,
            self.g_script_store_bucket_count,
            self.g_scr_threads,
            self.g_mission_mgr,
            self.g_ui_script_event_mgr,
            u64::from(self.ui_event_channel_progress),
            u64::from(self.ui_event_type_item_select),
            u64::from(self.script_hash_main),
            self.veh_model_info_flags0,
            self.veh_model_info_flags3,
            self.veh_model_info_flags4,
            self.veh_siren_flags,
            self.scr_thread_program_ptr,
            self.scr_thread_script_hash,
            self.scr_thread_state,
            self.scr_thread_id,
            self.scr_prog_ep_count,
            self.scr_prog_ep_array,
            self.fn_str_request_set,
            self.fn_str_request_release,
            self.fn_stream_has_object_loaded,
            self.fn_start_script_by_hash,
            self.fn_game_heap_alloc_16,
            self.fn_scr_gc_register_buf,
            self.fn_scr_gc_unregister_buf,
            self.fn_scr_gc_scope_enter,
            self.fn_scr_gc_scope_exit,
            self.fn_release_script_by_hash,
            self.fn_terminate_script_thread,
            self.fn_get_active_mission_hash,
            self.fn_dispatch_ui_script_event,
            self.cheat_vehicle_handle,
            self.par_player_tunables_desc,
            self.par_cam_debug_director_desc,
            self.model_info_stride,
            self.model_info_bucket_count,
            self.ped_density_mult_2,
            self.ped_density_mult_3,
            self.veh_density_mult_2,
            self.inv_catalog_db,
            self.inv_catalog_price_db,
            u64::from(self.add_item_reason),
            u64::from(self.give_loadout_reason),
            u64::from(self.weapon_add_reason),
            u64::from(self.default_slot_hash),
            u64::from(self.weapon_category_hash),
            u64::from(self.weapon_category_hash2),
            u64::from(self.currency_cash_hash),
            u64::from(self.cash_wallet_slot),
            u64::from(self.cash_bank_slot),
            u64::from(self.cash_pocket_slot),
            self.inv_system_mgr,
            u64::from(self.remove_weapon_reason),
            u64::from(self.wep_degradation_comp_hash),
            u64::from(self.wep_flashlight_comp_hash),
            self.wep_comp_pool,
            self.wep_deg_vtable,
            u64::from(self.rel_group_player),
            u64::from(self.rel_group_companion),
            u64::from(self.rel_group_hates_player),
            u64::from(self.rel_group_cop),
            self.cam_director_ptr,
            self.cam_manager_ptr,
            self.cam_render_frames,
            self.weather_intensity_global,
            self.wind_scale_global,
            self.thermal_fx_flag,
            self.nightvision_fx_flag,
            self.entity_draw_handler,
            self.entity_type,
            self.entity_ph_inst,
            self.ped_right_vec,
            self.ped_forward_vec,
            self.ped_up_vec,
            self.ped_pos_packed,
            self.ped_entity_id,
            self.entity_flags,
            self.pool_storage,
            self.pool_elem_size,
            self.pool_max_count,
            self.pool_active_count,
            self.pool_flags,
            self.clock_hour,
            self.clock_minute,
            self.clock_second,
            self.weather_prev_type,
            self.weather_next_type,
            self.weather_interp,
            self.weather_force_lock,
            self.weather_cycle_idx,
            self.weather_types_ptr_off,
            self.wanted_level_off,
            self.wanted_recog_level_off,
            self.wanted_recognized_flag_off,
            self.wanted_witness_count_off,
            self.wanted_incident_recog_off,
            self.veh_shader_rgb,
            self.veh_shader_rgb2,
            self.veh_shader_neon_rgb,
            self.veh_mod_comp_off,
            self.player_info_flags,
            self.player_info_reset_flags,
            self.model_info_type_byte,
            self.model_info_veh_type,
            self.ped_config_flags_base,
            self.ped_config_flags_override,
            self.ped_damage_mult_off,
            self.ped_veh_damage_mult_off,
            self.wep_mgr_active_slot,
            self.wep_mgr_array,
            self.wep_mgr_count,
            self.wep_clip_ammo,
            self.wep_max_clip,
            self.wep_inf_ammo_byte,
            self.item_info_hash,
            self.item_info_wep_ptr,
            self.fn_get_damage_proof_comp,
            self.fn_get_or_create_damage_proof_comp,
            self.fn_set_damage_proof_comp_flag,
            self.fn_get_phys_sync_comp,
            self.fn_commit_phys_sync,
            self.fn_cheat_wanted_up,
            self.fn_cheat_wanted_down,
            self.fn_cheat_cycle_weather,
            self.fn_resolve_wep_from_slot,
            self.fn_resolve_slot_weapon_obj,
            self.fn_get_weapon_ammo_info,
            self.fn_get_ped_held_weapon_obj,
            self.fn_inv_create_batch_tx,
            self.fn_loadout_weapon_add_to_tx,
            self.fn_inv_submit_batch_tx,
            self.fn_get_text_by_hash,
            self.fn_inv_remove_category,
            self.fn_set_veh_engine_flag,
            self.fn_wep_get_owner_ped,
            self.fn_veh_lock_comp,
            self.weather_cycle_len,
            self.weather_cycle_table,
            self.fn_clock_add_time,
            self.fn_clock_advance_to,
            self.fn_get_wanted_component,
            self.fn_par_build_structure,
            self.fn_ui_game_feed_post,
            self.g_disable_veh_keyless,
            self.g_rel_temp_mgr,
            u64::from(self.metaped_expr_ns_prefix),
            u64::from(self.ui_event_channel_pause),
            u64::from(self.ui_event_item_selected),
            u64::from(self.ui_event_skip_stage),
            u64::from(self.ui_event_restart_stage),
            u64::from(self.ui_event_restart_mission),
            u64::from(self.ui_event_quit_mission),
            u64::from(self.rel_temp_char_key_p0),
            u64::from(self.rel_temp_char_key_p1),
            u64::from(self.rel_thresh_t1),
            u64::from(self.rel_thresh_t2),
            u64::from(self.rel_thresh_t3),
            self.veh_ign_flags_off,
            self.veh_ign_cb_a_off,
            self.veh_ign_cb_b_off,
            self.veh_ign_cb_fn_off,
            self.veh_seat_mgr_lock_off,
            self.veh_door_lock_flags_off,
            self.ped_cap_flags_off,
            self.rel_score_off,
            self.rel_max_cap_off,
            self.rel_min_floor_off,
            self.rel_frosty_off,
            self.rel_frozen_off,
            self.rel_tier_off,
            self.temp_entry_char_key_off,
            self.temp_entry_score_off,
            self.temp_entry_lock_off,
            self.fn_set_disable_veh_keyless_global,
            self.fn_get_veh_door_lock_comp,
            self.fn_get_ped_cap_comp,
            self.fn_set_relationship_score,
            self.fn_set_relationship_tier,
            self.fn_set_relationship_frosty,
            self.fn_set_relationship_frozen,
            self.fn_get_relationship_tier,
            self.fn_get_relationship_score,
            self.fn_set_relationship_max_cap,
            self.fn_set_relationship_min_floor,
            self.fn_get_rel_threshold,
            self.fn_get_local_temp_entry,
            self.fn_find_temp_entry_by_key,
            self.fn_set_temperament_score,
            self.fn_set_temperament_lock,
            self.fn_get_temperament_score,
            self.fn_get_temperament_tier,
            self.fn_get_temperament_lock,
            self.fn_get_temp_tier_from_score,
            self.fn_temp_tier_to_hud,
            u64::from(self.veh_tracker_cat_hash),
            self.veh_tracker_flags_off,
            self.veh_tracker_timer_off,
            self.fn_get_veh_mod_by_cat,
            self.fn_get_veh_tracker_comp,
            self.fn_set_entity_collision,
            self.time_scale_max_mode,
            self.fw_timer_time_scale,
            u64::from(self.metaped_cat_haircolor),
            self.wep_item_info_off,
            self.wep_holder_info_off,
            self.wep_info_tbs_min_off,
            self.wep_info_tbs_max_off,
            self.wep_info_tbs_cache_off,
            self.wep_info_spinup_off,
            self.mp_item_parent_hash_off,
            self.mp_item_var_count_off,
            self.mp_item_var_ptr_off,
            self.mp_item_var_stride,
            self.fn_veh_wash_native,
            self.fn_veh_set_headlights_native,
            self.fn_veh_set_highbeams_native,
            self.fn_add_explosion_native,
            self.fn_start_script_fire_handle,
            self.fn_start_script_fire_timed,
            self.fn_stop_entity_fire,
            self.fn_is_entity_on_fire,
            self.fn_start_entity_fire,
            self.fn_stop_entity_fire_handle,
            self.fn_get_veh_light_list,
            self.fn_veh_light_is_working,
            self.fn_worldprobe_raycast_sync,
            self.fn_wep_refill_instant_native,
            self.fn_metaped_lookup_variation,
            self.fn_attach_entity_to_entity,
            self.fn_attach_to_physical_direct,
            self.fn_detach_entity,
            self.rainbo_veh_callsite_1,
            self.rainbo_veh_callsite_2,
            self.rainbo_veh_callsite_3,
            self.rainbo_veh_callsite_4,
            self.rainbo_veh_orig_target,
            self.rainbo_ped_street_callsite,
            self.rainbo_ped_driver_callsite,
            self.rainbo_ped_pass_callsite,
            self.rainbo_ped_scen_callsite,
            self.rainbo_ped_orig_target,
            self.veh_create_model_id_off,
            self.veh_create_pop_type_off,
            self.veh_create_reason_off,
            self.ped_create_model_id_off,
            self.map_target_mode,
            self.map_target_pos,
            self.map_focus_pos,
            self.map_focus_priority,
            self.gps_route_slots_base,
            self.primary_map_blip_ptr,
            u64::from(self.stat_prefix_protag_a),
            u64::from(self.stat_prefix_protag_b),
            u64::from(self.stat_prefix_sp_global),
            u64::from(self.stat_base_current_level),
            u64::from(self.stat_base_level_ups),
            u64::from(self.stat_base_level_downs),
            u64::from(self.stat_base_attr_points),
            u64::from(self.stat_base_attr_rank),
            u64::from(self.stat_perm_muscle),
            u64::from(self.stat_perm_body_weight),
            u64::from(self.stat_perm_cardio),
            u64::from(self.stat_perm_focus),
            u64::from(self.stat_perm_health_max),
            u64::from(self.stat_perm_stamina_max),
            u64::from(self.stat_perm_focus_max),
            u64::from(self.stat_perm_special_max),
            u64::from(self.inv_slot_duffel_bag),
            u64::from(self.inv_slot_none_sentinel),
            u64::from(self.inv_tag_duffel_bag),
            u64::from(self.metaped_cat_duffel_bag),
            u64::from(self.item_hash_backpack),
            u64::from(self.item_hash_duffel_bag),
            u64::from(self.item_hash_stash_bag),
            u64::from(self.item_hash_explosives_bag),
            u64::from(self.item_hash_tote_bag),
            u64::from(self.item_hash_briefcase),
            u64::from(self.item_hash_cooler),
            u64::from(self.item_hash_crate),
            u64::from(self.item_hash_wallet),
            u64::from(self.fow_map_primary),
            u64::from(self.clipset_protag_a_move),
            u64::from(self.clipset_protag_b_move),
            u64::from(self.clipset_npc_male_move),
            u64::from(self.clipset_npc_female_move),
            u64::from(self.brawling_style_protag_a),
            u64::from(self.brawling_style_protag_b),
            u64::from(self.brawling_style_ai),
            u64::from(self.weapon_unarmed_human),
            u64::from(self.metaped_var_blacklist),
            u64::from(self.speech_params_force),
            u64::from(self.speech_params_standard),
            u64::from(self.speech_hash_greet),
            u64::from(self.speech_hash_greet_friendly),
            u64::from(self.speech_hash_taunt),
            u64::from(self.speech_hash_curse),
            u64::from(self.speech_hash_cheer),
            u64::from(self.speech_hash_thanks),
            u64::from(self.speech_hash_shocked),
            u64::from(self.speech_hash_insult),
            u64::from(self.speech_hash_bye),
            u64::from(self.speech_hash_animal),
            u64::from(self.animal_speech_comp_hash),
            u64::from(self.animal_vocal_bark),
            u64::from(self.animal_vocal_growl),
            u64::from(self.animal_vocal_roar),
            u64::from(self.animal_vocal_hiss),
            u64::from(self.animal_vocal_attack),
            u64::from(self.animal_vocal_call),
            u64::from(self.animal_vocal_warning),
            u64::from(self.animal_vocal_squawk),
            u64::from(self.animal_vocal_purr),
            u64::from(self.animal_vocal_scream),
            u64::from(self.animal_vocal_snort),
            u64::from(self.animal_vocal_idle),
            u64::from(self.animal_vocal_pain),
            self.fn_get_blip_coords,
            self.fn_does_blip_exist,
            self.fn_get_primary_blip_handle,
            self.fn_get_blip_from_entity,
            self.fn_get_uiapp_mgr,
            self.fn_is_uiapp_running_by_hash,
            self.fn_is_uiapp_active_core,
            self.fn_close_uiapp_by_hash,
            self.fn_close_uiapp_direct,
            self.fn_launch_uiapp_with_entry,
            self.fn_launch_uiapp_direct,
            self.fn_mission_mgr_clear,
            self.fn_get_ped_default_unarmed_weapon,
            self.fn_get_ped_audio_entity,
            self.fn_get_ped_speech_audio_entity,
            self.fn_audio_play_pain,
            self.fn_audio_play_ped_speech_hash,
            self.fn_audio_stop_ped_speech_hash,
            self.fn_audio_play_pain_id,
            self.fn_audio_is_ambient_speech_playing,
            self.fn_audio_set_ped_flag,
            self.fn_audio_set_ambient_voice_hash,
            self.fn_audio_set_mood_or_animal_hash,
            self.fn_audio_play_sound_hash_on_ped,
            self.fn_audio_play_speech_at_pos,
            self.fn_get_fitness_current_level,
            self.fn_ped_set_metabolism_full,
            self.fn_ped_set_metabolism_94,
            self.fn_ped_set_metabolism_3a8,
            self.fn_ped_set_metabolism_388_38c,
            self.fn_inv_add_equip_item,
            self.fn_inv_can_carry_item,
            self.fn_inv_resolve_duffel_slot,
            self.fn_inv_equip_slot_direct,
            self.fn_inv_get_item_equip_slot,
            self.fn_inv_lookup_catalog_item,
            self.fn_set_minimap_fow_enabled,
            self.fn_fow_set_layer_enabled,
            self.fn_fow_get_layer_enabled,
            self.fn_reset_minimap_fow,
            self.fn_get_fow_mgr,
            self.fn_request_clip_set_by_hash,
            self.fn_rerequest_clip_set_by_hash,
            self.fn_has_clip_set_loaded_by_hash,
            self.fn_get_ped_motion_comp,
            self.fn_set_ped_movement_clipset_direct,
            self.fn_reset_ped_movement_clipset_owner,
            self.fn_reset_ped_movement_clipset_full,
            self.fn_clear_ped_motion_clipset_slot,
            self.fn_set_ped_clipset_blend,
            self.fn_is_clipset_valid_for_ped,
            self.fn_is_ped_protag_male,
            self.fn_is_ped_protag_female,
            self.fn_metaped_get_variations,
            self.fn_speech_req_init,
            self.fn_speech_req_set_params,
            self.fn_speech_play_ped_direct,
            self.fn_speech_req_dtor_inner,
            self.fn_speech_req_heap_free,
            self.fn_get_component_by_hash,
            self.fn_play_animal_vocalization,
            self.fn_play_pain_native,
            self.fn_get_ped_pain_comp,
            self.fn_pain_params_init,
            self.fn_play_pain_direct,
            self.fn_pain_params_free,
            u64::from(self.uiapp_hash_progress),
            u64::from(self.uiapp_entry_progress_main),
            u64::from(self.uiapp_entry_from_pause),
            u64::from(self.metaped_cat_backpack),
            u64::from(self.metaped_bag_backpack_m),
            u64::from(self.metaped_bag_backpack_f),
            u64::from(self.metaped_bag_duffels[0]),
            u64::from(self.metaped_bag_duffels[1]),
            u64::from(self.metaped_bag_duffels[2]),
            u64::from(self.metaped_bag_duffels[3]),
            u64::from(self.metaped_bag_duffels[4]),
            u64::from(self.metaped_bag_duffels[5]),
            u64::from(self.metaped_bag_duffels[6]),
            u64::from(self.metaped_bag_duffels[7]),
            self.map_marker_active_id,
            self.map_marker_pos,
            self.map_pin_alt_active,
            self.map_pin_alt_pos,
            self.g_speech_queue_count,
            self.fow_mgr_hide_flag_off,
            self.fow_mgr_hide_render_off,
            self.fow_layer_enabled_off,
            self.fow_layer_revealed_all_off,
            self.motion_clipset_owner_off,
            self.motion_active_clipset_off,
            self.motion_blend_clipset_off,
            self.fn_launch_uiapp_by_hash_ret,
            self.fn_fow_is_layer_revealed_all,
            u64::from(self.metaped_cat_bags_3d),
            u64::from(self.metaped_cat_fannypack),
            u64::from(self.metaped_bag_duffels_f[0]),
            u64::from(self.metaped_bag_duffels_f[1]),
            u64::from(self.metaped_bag_duffels_f[2]),
            u64::from(self.metaped_bag_duffels_f[3]),
            u64::from(self.metaped_bag_duffels_f[4]),
            u64::from(self.metaped_bag_duffels_f[5]),
            u64::from(self.metaped_bag_duffels_f[6]),
            u64::from(self.metaped_bag_duffels_f[7]),
            self.g_loco_manager,
            self.loco_motion_type_table_groups,
            self.loco_motion_type_table_ptr,
            u64::from(self.loco_mt_stairs),
            u64::from(self.loco_mt_style_a),
            u64::from(self.loco_mt_style_b),
            u64::from(self.loco_mt_style_c),
            u64::from(self.loco_mt_style_d),
            self.inv_item_def_off,
            self.inv_def_hash_off,
            self.loco_ctrl_off,
            self.loco_arch_hash_off,
            self.loco_arch_ptr_off,
            self.fn_get_ped_loco_comp,
            self.fn_set_ped_movement_style,
            self.fn_reset_ped_movement_style,
            self.fn_get_ped_movement_style,
            self.fn_loco_set_motion_style,
            self.fn_loco_reset_motion_style,
            self.fn_loco_has_motion_type,
            self.fn_loco_find_motion_type,
            self.fn_loco_get_active_archetype,
            self.fn_loco_refresh_archetype,
            self.fn_loco_invalidate,
            self.g_is_game_paused,
            self.inv_invalid_tx_id,
            u64::from(self.uiapp_cat_missions_ch1),
            u64::from(self.uiapp_cat_missions_card),
            u64::from(self.uiapp_deeplink_flags),
            self.ped_vtable_get_speech_off,
            self.audio_ent_vtable_get_comp_mgr_off,
            self.model_info_animal_audio_hash_off,
            self.pause_safe_tick_callsite,
            self.pause_safe_tick_orig_target,
            self.fn_task_put_ped_into_melee,
            self.fn_get_ped_speech_entity_direct,
            self.fn_get_component_by_hash_alt,
            self.fn_get_game_dat_mgr,
            self.fn_game_dat_lookup_class,
            self.fn_inv_lookup_item_db,
            self.fn_is_game_paused,
            u64::from(self.metaped_cat_back_gear),
            u64::from(self.metaped_bag_body_backpack_f),
            u64::from(self.metaped_bag_body_backpack_f_tank),
            u64::from(self.metaped_bag_body_backpack_m),
            u64::from(self.metaped_bag_body_loot[0]),
            u64::from(self.metaped_bag_body_loot[1]),
            u64::from(self.metaped_bag_body_loot[2]),
            u64::from(self.metaped_bag_body_loot[3]),
            u64::from(self.metaped_bag_body_loot[4]),
            u64::from(self.animal_vocal_ctx_default),
            u64::from(self.animal_vocal_engine_call),
            u64::from(self.script_hash_standalone_0arg),
            u64::from(self.script_hash_photomode),
            u64::from(self.script_hash_gym),
            u64::from(self.script_hash_arcade),
            self.health_comp_cur_off,
            self.health_comp_max_off,
            self.fn_get_ped_health_comp,
            self.fn_health_comp_set_health,
            self.fn_health_comp_is_dead,
            self.fn_get_ped_speech_ent_direct,
            self.fn_speech_play_sound_hash,
            u64::from(self.metaped_cat_bodyuppers),
            u64::from(self.metaped_cat_bodylowers),
            u64::from(self.metaped_cat_bodynipples),
            u64::from(self.metaped_cat_bodygenitals),
            u64::from(self.metaped_cat_body_lower_f_detail),
            u64::from(self.metaped_body_upper_root_m),
            u64::from(self.metaped_body_upper_root_f),
            u64::from(self.metaped_body_upper_protag_m),
            u64::from(self.metaped_body_upper_protag_f),
            u64::from(self.metaped_body_lower_root_m),
            u64::from(self.metaped_body_lower_root_f),
            u64::from(self.metaped_body_lower_bare_m),
            u64::from(self.metaped_body_lower_bare_f),
            u64::from(self.metaped_body_lower_protag_m),
            u64::from(self.metaped_body_lower_protag_f),
            u64::from(self.metaped_body_nipples_f),
            u64::from(self.metaped_body_nipples_f_base),
            self.g_map_marker_mgr,
            self.max_wanted_points,
            self.wanted_max_points_cap,
            self.entity_model_info_off,
            self.model_info_hash64_off,
            self.model_info_filed_hash_off,
            self.outfit_record_lod_off,
            self.outfit_record_token_off,
            self.veh_entry_state_off,
            self.veh_door_lock_bitset_off,
            self.veh_door_lock_override_off,
            self.veh_door_lock_flags61_off,
            self.veh_door_lock_flags62_off,
            self.veh_door_lock_flags63_off,
            self.veh_seat_mgr_flags10_off,
            self.veh_seat_mgr_flags14_off,
            self.veh_seat_mgr_block_entry_off,
            self.veh_seat_mgr_excl_driver_off,
            self.veh_var_comp_flags_off,
            self.veh_tracker_arr_count_off,
            self.veh_tracker_arr_ptr_off,
            self.veh_tracker_entry_stride,
            self.veh_tracker_entry_flags_off,
            self.map_marker_groups_count_off,
            self.map_marker_groups_ptr_off,
            self.map_marker_group_stride,
            self.map_marker_bucket_stride,
            self.map_marker_entries_off,
            self.map_marker_entry_stride,
            self.map_marker_count_off,
            self.map_marker_max_entries,
            self.ped_factory_callsite_1,
            self.ped_factory_callsite_2,
            self.ped_factory_orig_target,
            self.dress_ped_callsite_1,
            self.dress_ped_callsite_2,
            self.dress_ped_callsite_3,
            self.dress_ped_callsite_4,
            self.dress_ped_callsite_5,
            self.dress_ped_callsite_6,
            self.dress_ped_orig_target,
            self.session_reset_callsite_1,
            self.session_reset_callsite_2,
            self.session_reset_orig_target,
            self.fn_get_model_look_appearance,
            self.fn_is_model_and_look_loaded,
            self.fn_request_model_and_look_async,
            self.fn_is_stream_req_loaded,
            self.fn_resolve_stream_req_look,
            self.fn_pin_outfit_record,
            self.fn_stream_req_dtor,
            self.fn_stream_look_for_model,
            self.fn_lookup_outfit_record,
            self.fn_dress_existing_ped,
            self.fn_session_reset,
            self.fn_composer_alloc,
            self.fn_composer_clear,
            self.fn_composer_add_look,
            self.fn_composer_read_entry,
            self.fn_composer_release,
            self.fn_veh_set_doors_locked_direct,
            self.fn_veh_door_lock_set_state,
            self.fn_veh_clear_exclusive_drivers,
            self.fn_set_max_wanted_level,
            self.fn_wanted_points_for_level,
            self.fn_wanted_level_for_points,
            u64::from(self.ui_event_channel_feed),
            u64::from(self.ui_event_confirm_yes),
            u64::from(self.stat_base_highest_medal),
            u64::from(self.uiapp_cat_missions_ch2),
            u64::from(self.uiapp_cat_missions_ch3),
            u64::from(self.uiapp_cat_missions_ch4),
            u64::from(self.uiapp_cat_missions_ch5),
            u64::from(self.mission_gate_prolo),
            u64::from(self.mission_gate_chase),
            u64::from(self.mission_gate_ch2),
            u64::from(self.mission_gate_ch3),
            u64::from(self.mission_gate_ch4),
            u64::from(self.mission_gate_ch5),
            self.fn_launch_uiapp_queued,
            self.fn_launch_uiapp_with_deeplink_ret,
            self.fn_launch_uiapp_with_deeplink_bool,
            self.fn_close_pause_menu,
            self.fn_stat_id_is_unlocked_mission,
            self.fn_get_mission_replay_flags,
            self.fn_ui_events_is_pending,
            self.fn_mission_is_flag_set,
            self.g_scr_type_map_cap,
            self.g_scr_type_map_ptr,
            u64::from(self.scr_prog_hash_imp01),
            u64::from(self.scr_prog_hash_imp03),
            u64::from(self.scr_type_id_mission_replay),
            u64::from(self.scr_pc_story_tick_steady),
            u64::from(self.scr_pc_resolve_mission_guid),
            u64::from(self.scr_pc_start_replay_movenext),
            self.scr_thread_tick_cb_handle,
            self.scr_prog_types_ptr,
            self.scr_prog_imports_cnt,
            self.scr_prog_imports_ptr,
            self.fn_scr_vm_switch_thread,
            self.fn_scr_vm_restore_thread,
            self.fn_scr_gc_handle_resolve,
            self.fn_scr_vm_invoke_method,
            self.fn_scr_thread_find_by_id,
            self.veh_mod_comp_plate_text_off,
            self.veh_mod_comp_plate_dirty_off,
            self.veh_vis_comp_owner_off,
            self.fn_get_veh_visual_comp,
            self.fn_get_veh_mod_comp,
            self.fn_get_veh_plate_data,
            self.fn_veh_plate_set_string,
            self.fn_veh_plate_rebuild,
            self.fn_veh_plate_sync_all_cse,
            self.fn_veh_plate_get_text,
            self.fn_veh_plate_attr_query_init,
            self.fn_veh_mod_comp_find_attr,
            self.fn_veh_mod_comp_remove_item,
            self.fn_veh_randomize_plate_direct,
            self.water_manager_ptr,
            self.water_level_vfx,
            self.model_info_veh_class,
            self.wep_data_group_off,
            self.wep_data_type_off,
            self.wep_data_flags_off,
            u64::from(self.wep_group_pistol),
            u64::from(self.wep_group_revolver),
            u64::from(self.wep_group_stungun),
            u64::from(self.wep_group_smg),
            u64::from(self.wep_group_rifle),
            u64::from(self.wep_group_sniper),
            u64::from(self.wep_group_mg),
            u64::from(self.wep_group_repeater),
            u64::from(self.wep_group_shotgun),
            u64::from(self.wep_group_heavy),
            u64::from(self.wep_group_launcher),
            u64::from(self.wep_group_thrown),
            u64::from(self.wep_group_bow),
            u64::from(self.wep_group_melee),
            u64::from(self.wep_group_unarmed),
            self.fn_set_ped_can_be_knocked_off_vehicle,
            self.veh_cam_autocenter_base,
            self.veh_cam_autocenter_air,
            self.fn_veh_params_ctor,
            self.fn_veh_params_dtor,
            u64::from(self.cash_safe_slot),
            u64::from(self.cash_holding_slot),
            u64::from(self.cash_atm_alt_slot),
            self.inv_empty_guid,
            self.fn_inv_lookup_slot_def,
            self.fn_inv_find_slots_for_item,
            self.fn_inv_get_root_guid,
            self.fn_inv_add_req_ctor,
            self.fn_inv_submit_single_req,
            self.fn_inv_add_req_dtor,
            self.fn_destroy_vehicle_now,
            self.fn_destroy_ped_deferred,
            self.fn_delete_vehicle_helper,
            self.wind_base_speed,
            self.wind_base_dir_deg,
            self.wind_gust_force,
            self.wind_speed_override,
            self.wind_speed_override_active,
            self.wind_dir_override_vec4,
            self.wind_dir_override_active,
            self.tc_keyframe_buf_a,
            self.tc_keyframe_buf_b,
            self.sky_rayleigh_rgb_off,
            self.sky_mie_scat_rgb_off,
            self.sky_tint1_rgb_off,
            self.sky_tint2_rgb_off,
            self.sky_tint3_rgb_off,
            self.sky_night1_rgb_off,
            self.sky_night2_rgb_off,
            self.sky_moon_rgb_off,
            self.sky_tc_apply_callsite,
            self.sky_tc_apply_orig_target,
            self.rainbo_ped_ambient_callsite_5,
            self.rainbo_ped_ambient_callsite_6,
            self.rainbo_ped_inline_callsite,
            self.rainbo_ped_inline_orig_target,
            self.fn_set_wind_speed,
            self.fn_ped_get_scale_metab,
            self.fn_ped_set_scale_override,
            self.fn_ped_clear_scale_override,
            self.fn_cam_set_world_heading_and_pitch,
            self.fn_cam_has_orbit,
            self.fn_cam_get_orbit,
            self.fn_cam_orbit_set_angles,
            self.fn_ped_get_skeleton,
            self.fn_skel_get_bone_obj_mtx,
            self.fn_protag_set_attr_rank,
            self.fn_ped_set_attr_rank,
            self.fn_ped_get_attr_obj,
            self.fn_get_player_info_comp,
            self.fn_set_damage_proof_reset_flag,
            self.fn_set_entity_invincible_reset,
            self.fn_get_ped_slot25_comp,
            self.fn_get_cam_view_mode_safe,
            self.fn_set_cam_view_mode,
            self.fn_get_first_person_cam,
            self.fn_get_cam_fp_settings,
            self.fn_is_fp_view_mode,
            self.dp_comp_reset_flags_off,
            self.cam_dir_fp_allowed_off,
            self.cam_dir_fp_avail_off,
            self.cam_dir_fp_active_off,
            self.cam_vm_cur_off,
            self.cam_vm_prev_off,
            self.cam_vm_tp_dist_off,
            self.cam_fp_settings_block_off,
            self.fn_task_go_straight_to_coord,
            self.fn_task_go_straight_to_coord_real,
            self.fn_task_go_to_coord_while_aiming_at_coord,
            self.fn_task_go_to_coord_simple,
            self.fn_task_jump,
            self.fn_task_vehicle_aim_at_coord,
            self.fn_task_vehicle_shoot_at_coord,
            self.fn_set_ped_desired_move_blend,
            self.fn_shoot_bullet_between_coords,
            self.fn_veh_get_ped_seat_idx,
            self.fn_veh_get_max_seats,
            self.fn_veh_get_ped_in_seat,
            self.veh_seat_mgr_driver_seat_off,
            self.veh_seat_mgr_max_seat_off,
            self.g_player_info_tunables,
            self.fn_set_ped_stance_012,
            self.fn_loco_set_stand,
            self.fn_loco_set_crouch,
            self.fn_loco_set_prone,
            self.fn_can_ped_go_prone,
            self.fn_loco_set_stance_all,
            self.fn_can_ped_enter_stance,
            self.fn_get_door_comp,
            self.fn_door_set_flag_layer,
            self.fn_door_set_open_ratio,
            self.fn_door_comp_set_open_ratio,
            self.fn_door_comp_swing_away,
            self.fn_door_comp_get_open_ratio,
            self.fn_get_closest_door_entity,
            self.g_door_reg_cap,
            self.g_door_reg_count,
            self.g_door_reg_ptr,
            self.fn_door_reg_set_locked,
            self.fn_get_veh_mod_kit_hash,
            self.fn_apply_veh_mod_item_by_hash,
            self.fn_veh_mod_comp_apply_item,
            self.fn_remove_veh_mod_item_by_hash,
            self.fn_get_veh_kit_preset_items,
            self.fn_get_veh_kit_preset_items_inner,
            self.fn_has_veh_mod_tag,
            self.fn_get_veh_installed_mods,
            self.fn_get_veh_installed_mod_cats,
            self.fn_get_veh_extra_comp_inline,
            self.g_dismember_mgr,
            self.fn_apply_ped_dismemberment,
            self.fn_dismember_req_init,
            self.fn_dismember_req_add_limb,
            self.fn_get_ped_dismember_mask,
            self.fn_set_ped_dismember_mask,
            self.fn_can_ped_be_dismembered,
            self.fn_get_ped_damage_comp_by_id,
            self.fn_get_ped_weapon_comp,
            self.fn_get_game_time_ms,
            self.g_game_time_ms,
            self.fn_get_ms_since_death,
            self.g_dismember_thresh_limb,
            self.g_dismember_thresh_limb_init,
            self.g_dismember_thresh_head,
            self.g_dismember_thresh_head_init,
            self.g_dismember_disabled,
            u64::from(self.metaped_cat_body_detail_extra),
            self.g_metaped_item_catalog_count,
            self.g_metaped_item_catalogs,
            u64::from(self.metaped_body_detail_m_0),
            u64::from(self.metaped_body_detail_m_1),
            u64::from(self.metaped_body_detail_f_0),
            u64::from(self.metaped_body_detail_f_1),
            u64::from(self.metaped_body_lower_f_detail_base),
            u64::from(self.metaped_body_genitals_m_base),
            self.fn_metaped_lookup_item_inner,
            self.fn_metaped_is_protected_cat,
            self.fn_metaped_get_anatomy_cats,
            self.fn_set_ped_using_action_mode_comp,
            self.fn_is_ped_using_action_mode,
            self.fn_clear_player_action_mode_timers,
            self.fn_loco_inc_world_situation,
            self.fn_loco_dec_world_situation,
            self.fn_loco_refresh_archetype_full,
            self.fn_loco_lookup_archetype,
            self.fn_loco_lookup_arch_group,
            self.fn_ped_get_loco_archetype,
            self.wep_comp_action_flags_off,
            self.wep_comp_action_end_time_off,
            self.loco_ctrl_upper_arch_off,
            self.loco_ctrl_world_sit_ref_off,
            self.loco_ctrl_dirty_default_off,
            self.loco_mgr_arch_tbl_off,
            self.loco_mgr_arch_group_tbl_off,
            self.model_info_loco_group_off,
            self.loco_arch_name_off,
            self.loco_arch_fallback_name_off,
            self.loco_arch_default_mt_off,
            self.loco_arch_fallback_ptr_off,
            self.loco_arch_gamemode_off,
            self.loco_arch_upper_ptr_off,
            self.g_loco_motion_type_ptrs,
            self.g_loco_motion_array,
            self.fn_get_player_info_ecs,
            self.fn_set_player_action_mode_timer,
            self.fn_add_player_action_mode_charge,
            self.fn_get_ped_timer_comp,
            self.fn_set_ped_timer,
            self.fn_is_using_action_mode_condition,
            self.fn_get_phys_vel_comp,
            self.fn_get_phys_velocity_inner,
            self.loco_eval_ctx_callsite,
            self.loco_eval_ctx_orig_target,
            self.pi_action_ctrl_off,
            self.action_ctrl_charge_off,
            self.pi_targeting_off,
            self.targeting_aim_input_off,
            self.targeting_lockon_ent_off,
            self.targeting_free_aim_off,
            self.phys_vel_vec_off,
            self.loco_arch_lut_off,
            self.loco_arch_default_mt_ptr_off,
            self.loco_mt_motion_start_off,
            self.loco_mt_motion_count_off,
            self.loco_mt_motion_idx_off,
            self.loco_motion_clipset_off,
            self.loco_motion_min_gait_off,
            self.loco_motion_max_gait_off,
            self.fn_get_veh_perf_mod_comp,
            self.fn_ped_apply_scale_metab_inner,
            self.fn_get_entity_render_comp,
            self.fn_get_ped_combat_slot2a,
            self.fn_temp_apply_delta_with_hud,
            self.g_scr_threads_count,
            self.g_mission_replay_mgr,
            self.g_cutscene_mgr_handle,
            self.g_primary_blip_route_slot,
            self.entity_pop_type_flags_off,
            self.blip_world_pos_off,
            self.blip_display_state_off,
            self.blip_style_ptr_off,
            self.blip_style_gps_flags_off,
            self.blip_attached_ent_handle_off,
            self.veh_lights_headlights_off,
            self.veh_lights_highbeams_off,
            self.veh_lights_forced_off,
            self.veh_lights_brake_flags_off,
            self.veh_audio_horn_float_off,
            self.veh_audio_siren_mode_off,
            self.veh_door_count_off,
            self.veh_door_array_ptr_off,
            self.veh_door_entry_stride,
            self.veh_door_entry_sub_ptr_off,
            self.veh_door_sub_open_ratio_off,
            self.veh_door_sub_flags_off,
            self.veh_door_entry_flags_off,
            self.veh_door_entry_id_off,
            self.veh_mod_comp_kit_hash_off,
            self.veh_mod_comp_installed_count_off,
            self.veh_mod_comp_installed_arr_off,
            self.veh_mod_item_hash_off,
            self.ped_wardrobe_container_off,
            self.ped_wardrobe_item_count_off,
            self.ped_wardrobe_chunk_ptrs_off,
            self.ped_wardrobe_slot_stride,
            self.ped_wardrobe_item_hash_off,
            self.ped_wardrobe_cat_hash_off,
            self.ped_loco_cur_stance_off,
            self.ped_ragdoll_state_flags_off,
            self.ped_status_flags_off,
            self.health_comp_dead_flag_off,
            self.targeting_comp_ptr_off,
            self.targeting_aimed_entity_off,
            self.fn_is_any_cutscene_active,
            self.fn_is_cutscene_active,
            self.fn_veh_ctrl_get_steering,
            self.fn_veh_ctrl_get_throttle,
            self.fn_veh_ctrl_get_brake,
            self.fn_veh_ctrl_get_handbrake,
            self.fn_veh_ctrl_set_channel,
            self.fn_veh_ctrl_set_handbrake,
            self.fn_veh_ctrl_set_brake,
            self.fn_get_veh_lights_comp,
            self.fn_veh_lights_apply_state,
            self.fn_veh_set_brake_lights,
            self.fn_get_veh_audio_comp,
            self.fn_veh_is_horn_active,
            self.fn_get_veh_door_comp,
            self.fn_veh_door_find,
            self.fn_get_ped_loco_state,
            self.fn_task_aim_gun_at_coord,
            self.fn_task_shoot_at_coord,
            self.fn_get_ped_ragdoll_state,
            self.fn_set_ped_can_ragdoll_direct,
            self.fn_set_ped_ragdoll_direct,
            self.fn_ragdoll_ctrl_clear,
            self.fn_get_ped_flags_comp,
            self.inv_manager,
            self.fn_inv_get_max_capacity,
            self.fn_publish_phone_bank_balances,
            self.g_waypoint_mgr,
            self.g_interior_proxy_pool,
            self.fn_is_waypoint_active,
            self.fn_get_waypoint_coords,
            self.fn_set_explosive_ammo_cheat_inner,
            self.fn_set_fire_ammo_cheat_inner,
            self.fn_set_player_shot_inacc_inner,
            self.fn_set_ped_accuracy_direct,
            self.fn_is_ped_male_direct,
            self.fn_veh_set_min_petrol_level_frac,
            self.fn_set_portable_carry_enabled_inner,
            self.fn_set_all_carrying_flags_inner,
            self.fn_get_entity_carry_comp,
            self.fn_get_interior_from_entity_inner,
            self.fn_pin_interior_in_memory_inner,
            self.fn_retain_entity_in_interior_inner,
            self.fn_req_script_hash_async_inner,
            self.fn_has_script_hash_loaded_inner,
            self.fn_start_new_script_hash_inner,
            self.fn_savegame_inv_v2_post_load,
            self.fn_savegame_inv_v1_post_load,
            self.g_metaped_composer_lock,
            u64::from(self.metaped_body_nipples_npc_root),
            u64::from(self.metaped_body_genitals_npc_m),
            self.fn_metaped_lock_acquire,
            self.fn_metaped_lock_release,
            self.fn_metaped_composer_alloc,
            self.fn_metaped_composer_release,
            self.fn_metaped_composer_clear,
            self.fn_metaped_composer_lookup,
            self.fn_metaped_composer_add_item,
            self.fn_metaped_composer_finalize,
            self.fn_metaped_lookup_item_tag_92f4,
            self.fn_metaped_whitelist_add,
            self.fn_metaped_whitelist_remove,
            self.fn_get_entity_damage_comp,
            self.fn_get_animal_tuning_comp,
            self.fn_get_animal_tuning,
            self.fn_task_combat_animal,
            self.fn_task_combat_animal_charge,
            self.fn_task_combat_animal_warn,
            self.fn_get_ped_player_comp,
            self.fn_task_melee_state6_decide,
            self.fn_task_melee_pre_fsm,
            self.fn_task_melee_state0,
            self.g_fallen_snow_mgr,
            self.g_fallen_snow_level,
            self.g_minimap,
            self.g_radar_zoom_scale,
            self.g_radar_zoom_mult_flag,
            self.ped_density_persist_1,
            self.ped_density_persist_2,
            self.ped_density_persist_3,
            self.veh_traffic_density_frame,
            self.veh_traffic_density_persist,
            self.veh_traffic_density_cap,
            self.veh_random_density,
            self.veh_parked_density_frame,
            self.veh_parked_density_persist,
            self.veh_parked_density_cap,
            self.fn_postfx_frame_finalize,
            self.fn_postfx_dof_reset,
            self.fn_set_bigmap_mode,
            self.fn_set_radar_zoom_range,
            self.fn_veh_toggle_nitrous,
            self.fn_metaped_get_base_skin_tone,
            self.fn_metaped_lookup_outfit_meta,
            self.fn_metaped_composer_add_hash_tag,
            self.fn_metaped_composer_add_int_tag,
            self.fn_veh_set_pop_type,
            self.g_snow_mask_tex,
            self.g_snow_coverage_cb,
            self.g_fallen_snow_season0,
            self.g_fallen_snow_season2,
            self.g_weather_snow_override,
            self.g_tex_none_white,
            self.g_metaped_composer_pool_cap,
            self.fn_minimap_push_enhance_radar,
            self.fn_minimap_pop_enhance_radar,
            self.fn_fallen_snow_set_mode,
            self.fn_fallen_snow_create_buf,
            self.scr_vm_ioffset_load_site,
            self.scr_vm_method_call_site,
            self.fn_weather_set_now,
            self.fn_get_veh_transmission_comp,
            self.fn_veh_set_max_min_gear,
            self.fn_veh_has_broken_frag_bits,
            self.fn_veh_num_broken_off_parts,
            self.fn_veh_perm_deformation,
            self.g_rain_override_vec,
            self.fn_set_rain,
            self.fn_postfx_vignette_upload,
            self.fn_get_player_control,
            self.fn_ccontrol_enable_action,
            self.fn_ccontrol_disable_action,
            self.fn_place_entity_on_ground,
            self.fn_set_vehicle_on_ground,
            self.fn_set_veh_owned_by_player,
            self.fn_stat_write_fitness_lvl,
            self.fn_stat_write_attr_int,
            self.fn_veh_set_lod_multiplier,
            self.fn_veh_request_high_detail_model,
            self.fn_entity_set_visible,
            self.stat_write_guard_flag2,
            self.fn_get_entity_velocity_inner,
            self.fn_set_ped_weapon_selection_enabled,
            self.fn_veh_comp_set_forced_lod,
            self.fn_get_veh_composite_holder,
            self.fn_hide_ped_equipped_weapons,
            self.g_unlock_mgr,
            self.g_data_binding_mgr,
            self.g_veh_physics_wake_tag,
            u64::from(self.slotid_banks),
            u64::from(self.item_bank_frozen),
            u64::from(self.item_bank_checking),
            u64::from(self.item_bank_savings),
            self.inv_char_root_slot_idx,
            u64::from(self.protag_stats_key_p0),
            u64::from(self.protag_stats_key_p1),
            u64::from(self.stat_base_workout_lvl),
            self.fn_get_ped_inv_comp,
            self.fn_rebind_ped_inv_comp,
            self.fn_inv_get_char_inv_id,
            self.fn_inv_lookup_by_id,
            self.fn_inv_equip_item_with_guid,
            self.fn_get_ped_wep_guid_at_attach,
            self.fn_get_wep_guid_equipped_in_inv,
            self.fn_wep_inv_sync_wheel_cache,
            self.fn_unlock_mgr_lookup_ptr,
            self.fn_unlock_mgr_ensure_entry,
            self.fn_unlock_mgr_write_flags_byte,
            self.fn_unlock_mgr_set_flags,
            self.fn_unlock_mgr_mark_persist,
            self.fn_get_or_create_ped_fitness_comp,
            self.fn_get_ped_fitness_comp,
            self.fn_build_ped_fitness_data,
            self.fn_find_protag_handle_entry,
            self.fn_remove_ped_weapons_of_type,
            self.fn_remove_all_ped_weapons_of_category,
            self.fn_hide_ped_weapon_for_cutscene,
            self.fn_set_allow_weapon_for_ped,
            self.fn_veh_wheel_set_suspension_raise,
            self.fn_veh_wheel_comp_reset,
            self.fn_get_veh_physics_comp,
            self.fn_veh_physics_wake,
            self.fn_veh_mod_comp_set_window_tint_byte,
            self.fn_veh_flush_visual_colors,
            self.fn_veh_rebuild_color_state,
            self.fn_veh_apply_color_state_to_shader,
            self.fn_player_spatial_worker_inner,
            self.fn_ped_zone_restriction_check,
            self.fn_proj_can_detonate,
            self.fn_proj_owner_check,
            self.fn_proj_detonate_blocked,
            self.fn_proj_weapon_is_detonable,
            self.fn_back_wep_strap_equip,
            self.fn_back_wep_strap_update,
            self.fn_back_wep_strap_apply,
            self.fn_metaped_remove_item_by_hash,
            self.fn_veh_dirt_rebuild_wear_from_mods,
            self.fn_get_veh_damage_comp,
            u64::from(self.stat_prefix_workout),
            self.fn_veh_set_siren_native,
            self.fn_veh_set_muted_sirens,
            self.fn_veh_set_siren_no_driver,
            self.fn_get_ped_targeting_comp,
            self.fn_veh_wheel_rebuild_raycast,
            self.fn_veh_mod_comp_set_window_tint_shade,
            self.fn_veh_populate_color_state,
            self.fn_can_ped_equip_in_interior,
            self.fn_postfx_vignette_build,
            self.g_window_tint_table,
            self.g_meta_pool_base,
            self.fn_inv_init_player_handler,
            self.fn_set_entity_ownership,
            self.fn_player_targeting_clear_functor,
            self.fn_player_targeting_set_functor,
            self.fn_player_zone_restrict_update,
            self.fn_player_zone_restrict_accum,
            self.fn_player_targeting_nofire_zone_update,
            self.g_lens_flare_en_a,
            self.g_lens_flare_en_b,
            self.g_lens_flare_intensity,
            self.fn_is_ped_using_phone,
            self.fn_get_world_min_height_at_xy,
            self.fn_ccontrol_disable_action_hard,
            self.fn_is_ped_firing_blocked,
            self.fn_can_ped_fire_weapon,
            self.fn_set_ped_health_cannot_die,
            self.fn_set_ped_health_threshold,
            self.fn_get_entity_protected_comp,
            self.veh_mod_preset_store,
            self.veh_mod_kit_store,
            self.fn_is_pos_in_damage_restrict_zone,
            self.fn_spatial_vol_test_bit,
            self.fn_get_player_radio_station_hash,
            self.fn_set_player_radio_station_spec,
            self.fn_get_ped_min_health_floor,
            self.fn_has_ped_injured_health_threshold,
            self.fn_clamp_ped_new_health,
            self.fn_can_ped_be_incapacitated,
            self.fn_ped_zone_player_dmg_block,
            self.fn_can_attacker_damage_victim,
            self.fn_veh_mod_comp_set_kit_hash,
            self.fn_veh_mod_comp_set_preset_hash,
            self.fn_veh_mod_kit_collect_items,
            self.fn_get_player_ignore_pool_entry,
            self.g_script_handler_mgr,
            self.g_script_entity_ext_id,
            self.g_script_entity_ext_pool,
            self.g_secondary_cutscene_handle,
            self.g_block_non_temp_global_flag,
            self.fn_entity_get_script_handler,
            self.fn_get_protagonist_ped_by_stats_key,
            self.fn_get_protag_entry_for_ped,
            self.fn_get_active_cutscene_anim_scene,
            self.fn_resolve_anim_scene_by_id,
            self.fn_anim_scene_get_playback_list_hash,
            self.fn_init_anim_scene_handle,
            self.fn_create_anim_scene_raw,
            self.fn_load_anim_scene,
            self.fn_is_anim_scene_loaded,
            self.fn_start_anim_scene,
            self.fn_stop_anim_scene,
            self.fn_delete_anim_scene,
            self.fn_is_anim_scene_running,
            self.fn_is_anim_scene_finished,
            self.fn_set_anim_scene_rate,
            self.fn_set_anim_scene_origin_mat,
            self.fn_phys_comp_set_ang_vel,
            self.fn_phys_comp_set_vel_and_ang_vel,
            self.fn_phys_comp_get_ang_vel,
            self.fn_get_ped_event_comp,
            self.fn_ped_event_comp_set_block_non_temp,
            self.fn_ped_event_comp_set_block_override,
            self.fn_ped_is_blocking_non_temp_events,
            self.fn_ped_set_blocking_non_temp_full,
            self.cam_dominant_director_ptr,
            self.cam_active_director_count,
            self.cam_dominant_camera_ptr,
            self.cam_flag_cutscene_or_cin,
            self.cam_flag_script_dir_rendering,
            self.cam_flag_native_or_script_fp,
            self.cam_flag_fp_shooter_aim_scope,
            self.cam_flag_tp_follow_dominant,
            self.cam_flag_view_mode_fp,
            self.cam_anim_scene_dir,
            self.g_protag_mgr,
            self.cam_orbit_pos_vt,
            self.cam_dir_fp_scope_off,
            self.pi_lockon_targeting_off,
            self.fn_cam_orbit_pos_update,
            self.fn_stat_sync_set_int,
            self.fn_stat_sync_set_float,
            self.fn_stat_sync_set_u32,
            self.fn_stat_sync_write_raw,
            self.fn_stats_mgr_drain,
            self.fn_stats_fire_fitness_event94,
            self.fn_stats_fire_workout_event95,
            self.g_active_explosions_lock,
            self.g_active_explosions,
            self.g_mission_flag,
            self.g_scripted_interaction_cooldowns,
            self.g_scripted_interaction_cooldowns_count,
            self.g_interaction_cooldown_clock,
            self.g_script_char_physique,
            self.g_script_domain_mgr_array,
            self.g_disable_shocking_events,
            self.g_suppress_shocking_events_next_frame,
            self.g_suppress_agitation_events_next_frame,
            self.g_shocking_event_range_mult,
            self.fn_is_ped_shooting,
            self.fn_is_ped_aiming,
            self.fn_is_ped_reloading,
            self.fn_is_ped_in_melee_combat,
            self.fn_get_selected_ped_weapon,
            self.fn_get_current_ped_weapon_entity,
            self.fn_task_force_shoot_at_coord_while_aiming,
            self.fn_add_explosion_basic,
            self.fn_add_owned_explosion,
            self.fn_veh_is_siren_on,
            self.fn_veh_set_emergency_siren_state,
            self.fn_veh_start_horn_direct,
            self.fn_veh_stop_horn_direct,
            self.fn_veh_set_lights_direct,
            self.fn_veh_set_fullbeam_direct,
            self.fn_veh_get_roof_state_by_id,
            self.fn_veh_lower_roof_by_id,
            self.fn_veh_raise_roof_by_id,
            self.fn_veh_is_tyre_burst,
            self.fn_veh_set_tyre_burst,
            self.fn_veh_set_tyre_fixed,
            self.fn_veh_get_radio_emitter,
            self.fn_radio_build_tune_request,
            self.fn_veh_radio_emitter_tune,
            self.fn_task_enter_vehicle,
            self.fn_task_leave_vehicle,
            self.fn_task_leave_any_vehicle,
            self.fn_blip_add_for_coords,
            self.fn_blip_create_resource_direct,
            self.fn_blip_destroy_resource_direct,
            self.fn_blip_resolve_ptr,
            self.fn_blip_set_objective_direct,
            self.fn_set_blip_coords,
            self.fn_set_blip_sprite,
            self.fn_blip_add_modifier,
            self.fn_remove_blip,
            self.fn_set_objective_blip_active,
            self.fn_hair_color_presets_lookup,
            self.fn_metaped_item_query_hash_array_tag,
            self.fn_metaped_item_query_single_hash_tag,
            self.fn_resolve_metaped_draw_comp,
            self.fn_hair_color_preset_stream_req,
            self.fn_apply_hair_color_to_draw_comp,
            self.fn_cooldown_mgr_clear_all,
            self.fn_veh_color_comp_set_combo_idx,
            self.fn_veh_audio_get_engine_name_hash,
            self.fn_inv_get_id_from_vehicle,
            self.fn_inv_get_linked_inv,
            self.fn_inv_item_meta_is_protected_tool,
            self.fn_remove_all_shocking_events,
            self.fn_absolve_ped_from_witnesses,
            u64::from(self.veh_paint_cat_wheel),
            u64::from(self.veh_paint_cat_wheel_rim2),
            u64::from(self.veh_paint_cat_wheel_rim3),
            self.veh_base_palette_store_ptr,
            self.veh_spec_palette_store_ptr,
            self.veh_metallic_spec_palette_store_ptr,
            self.fn_veh_mod_comp_flush_color_state,
            self.fn_inv_lookup_slot_chain,
            self.fn_veh_mod_item_init_bit0_query,
            self.fn_veh_mod_item_resolve_attr,
            self.g_proj_detonable_count,
            self.fn_proj_safezone_update,
            self.fn_proj_has_detonable,
            self.g_input_action_map,
            self.fn_lookup_input_action_id,
            self.fn_ui_exec_draw_list,
            self.fn_ui_filter_system,
            self.fn_cooldown_mgr_clear_1,
            self.fn_cooldown_mgr_clear_2,
            self.fn_cooldown_mgr_clear_3,
            self.fn_cooldown_mgr_clear_4,
            self.g_cooldown_mgr_counter,
            self.fn_get_veh_lockon_comp,
            self.g_crime_report_tunables,
            self.fn_get_entity_from_ph_handle,
            self.g_ui_feed_mgr,
            self.g_ui_feed_mgr_alias,
            self.fn_get_uifeed_mgr,
            self.fn_uifeed_msg_base_init,
            self.fn_uifeed_subtitle_ctor,
            self.fn_uifeed_post_objective,
            self.fn_uifeed_post_subtitle,
            self.fn_uifeed_clear_channel,
            self.vtbl_uifeed_obj_a,
            self.vtbl_uifeed_obj_b,
            self.vtbl_uifeed_sub,
            self.g_blip_mgr,
            self.fn_get_blip_mgr,
            self.fn_blip_create_inner,
            self.fn_blip_destroy_by_handle,
            self.fn_blip_set_name,
            self.fn_blip_name_holder_ctor,
            self.fn_blip_set_name_inner,
            self.fn_blip_name_holder_dtor,
            self.fn_blip_set_radius,
            self.vtbl_blip_loc_point,
            self.vtbl_blip_loc_radius,
            self.g_blip_style_store_data,
            self.g_blip_style_store_count,
            self.g_blip_default_entity_style,
            self.fn_blip_style_bsearch,
            self.g_mission_objective_mgr,
            self.fn_objective_set_text,
            self.fn_objective_show,
            self.fn_objective_clear,
            self.g_subtitle_ui_mgr,
            self.fn_subtitle_post_plain,
            self.fn_subtitle_remove_handle,
            self.fn_interior_proxy_set_required_state,
            self.fn_resolve_object_handle,
            self.fn_entity_dmg_info_init,
            self.fn_entity_apply_damage,
            self.fn_entity_dmg_info_dtor,
            self.g_dmg_default_param,
            self.g_cam_fade_alpha,
            self.g_cam_fade_flags,
            self.g_cam_fade_priority,
            self.fn_cam_request_fade,
            self.fn_is_screen_faded_out,
            self.fn_is_screen_fading,
            self.fn_is_screen_fading_in,
            self.fn_is_screen_fading_out,
            self.g_random_event_flag,
            self.rva_set_mission_flag_call_site,
            self.fn_set_mission_flag_inner,
            self.fn_get_ped_task_summary_comp,
            self.fn_task_summary_find_task,
            self.g_is_changing_player_ped,
            self.g_anim_scene_spinlock_arr,
            self.fn_spinlock_acquire,
            self.fn_spinlock_release,
            self.g_loading_screen_ctx,
            self.g_loading_screen_active,
            self.g_cam_letterbox_req_count,
            self.g_cam_letterbox_blend,
            self.g_cam_letterbox_hud_blend,
            self.g_ui_hud_letterbox_mgr,
            self.g_cam_script_director,
            self.fn_cam_script_dir_stop_now,
            self.fn_cam_script_dir_destroy_all,
            self.g_game_mode_mgr,
            self.fn_mark_game_mode_for_exit,
            self.fn_launch_game_mode,
        ]
        .into_iter()
        .filter(|&v| v != 0)
        .count()
    }
}

/// Returns `true` when the live vehicle pool has at least `min_free` free slots available
/// (or when pool telemetry RVAs are unavailable). Prevents overflowing `g_VehiclePool` on spawns.
pub fn vehicle_pool_has_headroom(base: u64, rvas: &RvaTable, min_free: u32) -> bool {
    if base == 0 || !rvas.loaded || rvas.vehicle_pool == 0 {
        return true;
    }
    let Some(pool) = safe_read::<u64>((base + rvas.vehicle_pool) as usize) else {
        return true;
    };
    if pool <= 0x10000 {
        return true;
    }
    let max_c = safe_read::<u32>((pool + rvas.pool_max_count) as usize).unwrap_or(0);
    let act_c = safe_read::<u32>((pool + rvas.pool_active_count) as usize).unwrap_or(0);
    if max_c == 0 {
        return true;
    }
    max_c.saturating_sub(act_c) >= min_free
}

fn parse_all_json_hex_pairs(text: &str) -> std::collections::HashMap<u64, u64> {
    let mut map = std::collections::HashMap::with_capacity(512);
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }
        let key_start = i + 1;
        i += 1;
        while i < bytes.len() && bytes[i] != b'"' {
            if bytes[i] == b'\\' {
                i += 1;
            }
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key = &text[key_start..i];
        i += 1;
        // Skip whitespace after key
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'{' || bytes[i] == b'[' {
            continue;
        }
        let tok_slice = if bytes[i] == b'"' {
            let vs = i + 1;
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let s = &text[vs..i];
            i += 1;
            s.trim()
        } else {
            let vs = i;
            while i < bytes.len()
                && !matches!(bytes[i], b',' | b'}' | b']' | b'\n' | b'\r' | b' ' | b'\t')
            {
                i += 1;
            }
            text[vs..i].trim()
        };
        let parsed = if let Some(hex) = tok_slice
            .strip_prefix("0x")
            .or_else(|| tok_slice.strip_prefix("0X"))
        {
            u64::from_str_radix(hex, 16).ok()
        } else {
            tok_slice.parse::<u64>().ok()
        };
        if let Some(val) = parsed
            && val != 0
            && !key.is_empty()
            && key != "schema_version"
        {
            map.entry(fnv1a_64(key)).or_insert(val);
        }
    }
    map
}

fn parse_json_hex(text: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let pos = text.find(&needle)?;
    let rest = &text[pos + needle.len()..];
    let colon = rest.find(':')?;
    let val_str = rest[colon + 1..].trim_start();
    let tok = if let Some(s) = val_str.strip_prefix('"') {
        let end = s.find('"')?;
        s[..end].trim()
    } else {
        val_str
            .split(|c: char| c == ',' || c == '}' || c == '\n' || c == '\r')
            .next()?
            .trim()
    };
    if let Some(hex) = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        tok.parse::<u64>().ok()
    }
}

fn parse_veh_mod_categories(text: &str) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let Some(start) = text.find("\"veh_mod_categories\"") else {
        return out;
    };
    let rest = &text[start..];
    let Some(open) = rest.find('{') else {
        return out;
    };
    let Some(close) = rest[open..].find('}') else {
        return out;
    };
    let slice = &rest[open + 1..open + close];
    for line in slice.split(',') {
        let Some(colon) = line.find(':') else {
            continue;
        };
        let key_part = line[..colon].trim();
        let val_part = line[colon + 1..].trim();
        let Some(k) = key_part
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
        else {
            continue;
        };
        let v_str = val_part
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(val_part);
        let parsed = if let Some(hex) = v_str.strip_prefix("0x").or_else(|| v_str.strip_prefix("0X"))
        {
            u32::from_str_radix(hex.trim(), 16).ok()
        } else {
            v_str.trim().parse::<u32>().ok()
        };
        if let Some(h) = parsed
            && h != 0
            && !k.is_empty()
        {
            out.push((k.to_owned(), h));
        }
    }
    out
}

fn parse_builtin_vehicles(text: &str) -> Vec<CheatVehicleEntry> {
    let mut out = Vec::new();
    let Some(arr_start) = text.find("\"builtin_cheat_vehicles\"") else {
        return out;
    };
    let rest = &text[arr_start..];
    let Some(open) = rest.find('[') else { return out };
    let Some(close) = rest[open..].find(']') else { return out };
    let slice = &rest[open + 1..open + close];
    for entry in slice.split('{').skip(1) {
        let Some(body) = entry.split('}').next() else { continue };
        let raw_name = extract_json_str(body, "name").unwrap_or_else(|| "Vehicle".into());
        let category = extract_json_str(body, "category").unwrap_or_else(|| "Built-In Cheats".into());
        if let Some(hash64) = parse_json_hex(body, "hash64") {
            let db_name = crate::names::lookup_vehicle(hash64);
            let name = if raw_name.contains("[0x") || raw_name.eq_ignore_ascii_case("vehicle") {
                db_name.clone().unwrap_or(raw_name)
            } else {
                raw_name
            };
            let has_display_name = !name.contains("[0x") && !name.eq_ignore_ascii_case("vehicle");
            let model_name = db_name.unwrap_or_default();
            out.push(CheatVehicleEntry {
                name,
                model_name,
                category,
                has_display_name,
                hash64,
            });
        }
    }
    out
}

fn extract_json_str(body: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let pos = body.find(&needle)?;
    let rest = &body[pos + needle.len()..];
    let colon = rest.find(':')?;
    let s = rest[colon + 1..].trim_start().strip_prefix('"')?;
    let end = s.find('"')?;
    Some(s[..end].to_owned())
}

// ---------------------------------------------------------------------------
// Persistent `menyooStuff/Favourites.ini`
// ---------------------------------------------------------------------------

const PAGE_CACHE_SLOTS: usize = 1024;

const REGION_MRU_SLOTS: usize = 16;

static SAFE_MEM_EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Advances the global safe-memory page validity cache epoch (invalidates cached `VirtualQuery`
/// entries cleanly across all threads; called periodically and on hook uninstall/skin swap).
#[inline]
pub fn bump_safe_mem_epoch() {
    SAFE_MEM_EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// `GH #106` / `GH #128`: Loaded title image range `[lo, hi)`. On sparse-VA runners the title PE
/// itself is mapped as `MEM_PRIVATE`/`MEM_MAPPED` rather than `MEM_IMAGE`, so tracking its image
/// span keeps title globals/tables non-volatile (`0` `VirtualQuery` syscalls after warm-up).
static SAFE_MEM_IMAGE_LO: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

static SAFE_MEM_IMAGE_HI: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `GH #106` + `GH #128`: current title main-tick sequence & explicit volatile transition counter.
/// Expiring non-image pages every single frame (`60–140 Hz`) caused thousands of kernel
/// `VirtualQuery` (VAD-lock) syscalls/sec during driving (`Engine Power` / `Tire Grip`) and open
/// menus. Instead, large committed heaps refresh every ~3 s (`180` ticks), small sparse tiles
/// (`<= 256 KiB`) refresh every ~0.5 s (`30` ticks), and any character/cutscene/transition event
/// bumps `SAFE_MEM_VOLATILE_GEN` immediately.
const SAFE_MEM_SPARSE_TILE_MAX_BYTES: usize = 256 * 1024;

const SAFE_MEM_SPARSE_TTL_TICKS: u64 = 30;

const SAFE_MEM_HEAP_TTL_TICKS: u64 = 180;

static SAFE_MEM_TICK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

static SAFE_MEM_VOLATILE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

static SAFE_MEM_VQ_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Called once per title main tick to advance tiered volatile page-cache TTLs without flushing
/// every frame (`GH #128`).
#[inline]
pub fn note_safe_mem_tick(tick: u64) {
    SAFE_MEM_TICK.store(tick, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Clone, Copy)]
struct PageCacheEntry {
    lo: usize,
    hi: usize,
    epoch: u64,
    writable: bool,
    /// `true` for non-image heap / pool / sparse-VA regions (subject to `vgen` + `expires_tick`).
    volatile: bool,
    vgen: u64,
    expires_tick: u64,
}

impl PageCacheEntry {
    const EMPTY: Self = Self {
        lo: 0,
        hi: 0,
        epoch: 0,
        writable: false,
        volatile: false,
        vgen: 0,
        expires_tick: 0,
    };

    #[inline]
    fn covers(
        &self,
        cur: usize,
        need_write: bool,
        epoch: u64,
        tick_now: u64,
        vgen_now: u64,
    ) -> bool {
        self.epoch == epoch
            && cur >= self.lo
            && cur < self.hi
            && (!need_write || self.writable)
            && (!self.volatile
                || (self.vgen == vgen_now && (tick_now == 0 || tick_now < self.expires_tick)))
    }
}

struct PageValidityState {
    mru: [PageCacheEntry; REGION_MRU_SLOTS],
    mru_next: usize,
    pages: Box<[PageCacheEntry; PAGE_CACHE_SLOTS]>,
}

thread_local! {
    static PAGE_VALIDITY_CACHE: std::cell::RefCell<PageValidityState> =
        std::cell::RefCell::new(PageValidityState {
            mru: [PageCacheEntry::EMPTY; REGION_MRU_SLOTS],
            mru_next: 0,
            pages: Box::new([PageCacheEntry::EMPTY; PAGE_CACHE_SLOTS]),
        });
}

#[inline]
fn page_cache_index(addr: usize) -> usize {
    ((addr >> 16) ^ (addr >> 26)) & (PAGE_CACHE_SLOTS - 1)
}

/// Checks `[cur..]` using a 2-tier thread-local validity cache — a 1,024-entry direct-mapped
/// 64 KiB table plus a 16-entry whole-region MRU ring covering multi-megabyte pools/images —
/// before issuing a kernel `VirtualQuery` syscall. Returns `Some((lo, hi))` of the validated
/// committed region covering `cur`, or `None` if inaccessible / non-committed / read-only when
/// `need_write == true`. Never caches negative/inaccessible pages!
#[inline]
fn query_page_cached(cur: usize, need_write: bool) -> Option<(usize, usize)> {
    if cur < 0x10000 {
        return None;
    }
    let epoch = SAFE_MEM_EPOCH.load(std::sync::atomic::Ordering::Relaxed);
    let tick_now = SAFE_MEM_TICK.load(std::sync::atomic::Ordering::Relaxed);
    let vgen_now = SAFE_MEM_VOLATILE_GEN.load(std::sync::atomic::Ordering::Relaxed);
    let idx = page_cache_index(cur);
    let hit = PAGE_VALIDITY_CACHE.with(|c| {
        let st = c.borrow();
        let e = st.pages[idx];
        if e.covers(cur, need_write, epoch, tick_now, vgen_now) {
            return Some((e.lo, e.hi));
        }
        for re in &st.mru {
            if re.covers(cur, need_write, epoch, tick_now, vgen_now) {
                return Some((re.lo, re.hi));
            }
        }
        None
    });
    if hit.is_some() {
        return hit;
    }

    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    SAFE_MEM_VQ_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // SAFETY: `VirtualQuery` only inspects VM page metadata without dereferencing `cur`.
    let n = unsafe {
        VirtualQuery(
            cur as *const _,
            &mut mbi,
            size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    if n == 0 || mbi.State != MEM_COMMIT || mbi.RegionSize == 0 {
        return None;
    }
    let prot = mbi.Protect;
    if prot & (PAGE_NOACCESS | PAGE_GUARD) != 0 {
        return None;
    }
    let is_writable = prot
        & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)
        != 0;
    let is_readable = is_writable || (prot & (PAGE_READONLY | PAGE_EXECUTE_READ) != 0);
    if !is_readable {
        return None;
    }
    let lo = mbi.BaseAddress as usize;
    let hi = lo.saturating_add(mbi.RegionSize);
    if hi <= cur {
        return None;
    }
    // Module images and the registered loaded title PE never decommit while attached; heap/pool/
    // sparse-VA memory uses tiered TTLs + instant transition invalidation (`GH #106` + `GH #128`).
    let img_lo = SAFE_MEM_IMAGE_LO.load(std::sync::atomic::Ordering::Acquire);
    let img_hi = SAFE_MEM_IMAGE_HI.load(std::sync::atomic::Ordering::Acquire);
    let in_title_image = img_hi > img_lo && lo >= img_lo && hi <= img_hi;
    let volatile = mbi.Type != MEM_IMAGE && !in_title_image;
    let ttl = if mbi.RegionSize <= SAFE_MEM_SPARSE_TILE_MAX_BYTES {
        SAFE_MEM_SPARSE_TTL_TICKS
    } else {
        SAFE_MEM_HEAP_TTL_TICKS
    };
    let expires_tick = if !volatile || tick_now == 0 {
        u64::MAX
    } else {
        tick_now.saturating_add(ttl)
    };
    let entry = PageCacheEntry {
        lo,
        hi,
        epoch,
        writable: is_writable,
        volatile,
        vgen: vgen_now,
        expires_tick,
    };
    PAGE_VALIDITY_CACHE.with(|c| {
        let mut st = c.borrow_mut();
        st.pages[idx] = entry;
        if let Some(slot) = st.mru.iter_mut().find(|re| re.lo == lo && re.hi == hi) {
            *slot = entry;
        } else {
            let slot_idx = st.mru_next;
            st.mru[slot_idx] = entry;
            st.mru_next = (slot_idx + 1) & (REGION_MRU_SLOTS - 1);
        }
    });
    if need_write && !is_writable {
        return None;
    }
    Some((lo, hi))
}

fn is_readable_range(addr: usize, len: usize) -> bool {
    if addr < 0x10000 || len == 0 {
        return false;
    }
    let Some(end) = addr.checked_add(len) else {
        return false;
    };
    let mut cur = addr;
    while cur < end {
        let Some((_lo, reg_end)) = query_page_cached(cur, false) else {
            return false;
        };
        if reg_end <= cur {
            return false;
        }
        cur = reg_end;
    }
    true
}

pub fn is_writable_range(addr: usize, len: usize) -> bool {
    if addr < 0x10000 || len == 0 {
        return false;
    }
    let Some(end) = addr.checked_add(len) else {
        return false;
    };
    let mut cur = addr;
    while cur < end {
        let Some((_lo, reg_end)) = query_page_cached(cur, true) else {
            return false;
        };
        if reg_end <= cur {
            return false;
        }
        cur = reg_end;
    }
    true
}

pub fn safe_read<T: Copy>(addr: usize) -> Option<T> {
    if !is_readable_range(addr, size_of::<T>()) {
        return None;
    }
    // SAFETY: verified committed + readable across `[addr, addr + size_of::<T>())`.
    Some(unsafe { std::ptr::read_unaligned(addr as *const T) })
}

pub fn safe_write<T: Copy>(addr: usize, val: T) -> bool {
    if !is_writable_range(addr, size_of::<T>()) {
        return false;
    }
    // SAFETY: verified committed + writable across `[addr, addr + size_of::<T>())`.
    unsafe { std::ptr::write_unaligned(addr as *mut T, val) };
    true
}

/// Page-validated raw byte read (`VirtualQuery` across the entire slice; never faults on bad addresses).
pub fn safe_read_bytes(addr: usize, dst: &mut [u8]) -> bool {
    if dst.is_empty() || !is_readable_range(addr, dst.len()) {
        return false;
    }
    // SAFETY: `[addr, addr + dst.len())` verified committed & readable.
    unsafe { std::ptr::copy_nonoverlapping(addr as *const u8, dst.as_mut_ptr(), dst.len()) };
    true
}

/// Unpacks an engine 16-byte sector-packed world position (`entity + 0x70`):
/// `[f32 local_x, f32 local_y, f32 world_z, i16 sector_x, i16 sector_y]` ->
/// `[local_x + sector_x * 32.0, local_y + sector_y * 32.0, world_z]`.
pub fn unpack_sector_pos(raw: [u32; 4]) -> [f32; 3] {
    let lx = f32::from_bits(raw[0]);
    let ly = f32::from_bits(raw[1]);
    let z = f32::from_bits(raw[2]);
    let sec_x = (raw[3] & 0xFFFF) as u16 as i16;
    let sec_y = ((raw[3] >> 16) & 0xFFFF) as u16 as i16;
    [lx + f32::from(sec_x) * 32.0, ly + f32::from(sec_y) * 32.0, z]
}

/// Packs `[world_x, world_y, world_z]` into the exact 16-byte 32m sector format
/// (truncating sector indices toward zero to match the engine's native sector packing).
pub fn pack_sector_pos(world: [f32; 3]) -> [u32; 4] {
    let sec_x = (world[0] / 32.0).trunc().clamp(-32000.0, 32000.0) as i16;
    let sec_y = (world[1] / 32.0).trunc().clamp(-32000.0, 32000.0) as i16;
    let lx = world[0] - f32::from(sec_x) * 32.0;
    let ly = world[1] - f32::from(sec_y) * 32.0;
    let packed_sec = u32::from(sec_x as u16) | (u32::from(sec_y as u16) << 16);
    [lx.to_bits(), ly.to_bits(), world[2].to_bits(), packed_sec]
}

/// Safely writes hour/minute/second directly into `g_Clock::ms_dateTime` (fallback if hook off).
pub fn direct_set_clock_time(
    base: u64,
    rvas: &RvaTable,
    hour: i32,
    minute: i32,
    second: i32,
) -> Result<(), &'static str> {
    if base == 0 {
        return Err("Offline preview mode");
    }
    if !rvas.loaded || rvas.clock_datetime == 0 {
        return Err("clock_datetime RVA missing in rvas.json");
    }
    let cb = base + rvas.clock_datetime;
    let ok1 = safe_write::<i32>((cb + rvas.clock_hour) as usize, hour.rem_euclid(24));
    let ok2 = safe_write::<i32>((cb + rvas.clock_minute) as usize, minute.rem_euclid(60));
    let ok3 = safe_write::<i32>((cb + rvas.clock_second) as usize, second.rem_euclid(60));
    if ok1 && ok2 && ok3 {
        Ok(())
    } else {
        Err("Clock memory not writable")
    }
}

/// Safely pauses or resumes the world clock via `clock_pause_flag` (bit 0).
/// Dirty-checks the current byte first so unchanged ticks skip redundant write `VirtualQuery` calls.
pub fn direct_set_clock_paused(
    base: u64,
    rvas: &RvaTable,
    paused: bool,
) -> Result<(), &'static str> {
    if base == 0 {
        return Err("Offline preview mode");
    }
    if !rvas.loaded || rvas.clock_pause_flag == 0 {
        return Err("clock_pause_flag RVA missing in rvas.json");
    }
    let addr = (base + rvas.clock_pause_flag) as usize;
    let cur = safe_read::<u8>(addr).unwrap_or(0);
    let next = if paused { cur | 1 } else { cur & !1 };
    if next == cur {
        return Ok(());
    }
    if safe_write::<u8>(addr, next) {
        Ok(())
    } else {
        Err("Clock pause flag not writable")
    }
}

/// Detaches the tracked last spawned cheat vehicle handle (`|= 0x1FFFF`) so spawning
/// another vehicle will NOT despawn your previously spawned car!
pub fn detach_last_spawned_vehicle(base: u64, rvas: &RvaTable) -> Result<(), &'static str> {
    if base == 0 {
        return Err("Offline preview mode");
    }
    if !rvas.loaded || rvas.cheat_vehicle_handle == 0 {
        return Err("cheat_vehicle_handle RVA missing in rvas.json");
    }
    let addr = (base + rvas.cheat_vehicle_handle) as usize;
    let cur = safe_read::<u32>(addr).ok_or("Vehicle handle unreadable")?;
    if safe_write::<u32>(addr, cur | 0x1_FFFF) {
        Ok(())
    } else {
        Err("Vehicle handle not writable")
    }
}

/// Safely writes a weather type override directly into `g_Weather` (`CWeather`).
pub fn direct_set_weather(
    base: u64,
    rvas: &RvaTable,
    weather_id: i32,
    lock: bool,
) -> Result<(), &'static str> {
    if base == 0 {
        return Err("Offline preview mode (launch game for engine weather)");
    }
    if !rvas.loaded || rvas.weather_struct == 0 {
        return Err("weather_struct RVA missing in rvas.json");
    }
    let wb = base + rvas.weather_struct;
    let ok1 = safe_write::<i32>((wb + rvas.weather_prev_type) as usize, weather_id);
    let ok2 = safe_write::<i32>((wb + rvas.weather_next_type) as usize, weather_id);
    let ok3 = safe_write::<f32>((wb + rvas.weather_interp) as usize, 0.0);
    let ok4 = safe_write::<u8>((wb + rvas.weather_force_lock) as usize, u8::from(lock));
    if ok1 && ok2 && ok3 && ok4 {
        Ok(())
    } else {
        Err("Weather struct memory not writable")
    }
}

#[inline]
fn decode_basis_and_pos(
    right: [f32; 3],
    fwd: [f32; 3],
    up: [f32; 3],
    raw_pos: [u32; 4],
) -> Option<([f32; 3], [f32; 3], [f32; 3], [f32; 3])> {
    let pos = unpack_sector_pos(raw_pos);
    if !pos.iter().all(|v| v.is_finite() && v.abs() < 100_000.0)
        || !fwd.iter().all(|v| v.is_finite() && v.abs() <= 2.0)
        || !right.iter().all(|v| v.is_finite() && v.abs() <= 2.0)
    {
        return None;
    }
    Some((right, fwd, up, pos))
}

#[inline]
fn read_entity_basis_and_pos_with_reader(
    reader: &mut FastSafeReader,
    entity: u64,
    rvas: &RvaTable,
) -> Option<([f32; 3], [f32; 3], [f32; 3], [f32; 3])> {
    if entity < 0x10000 {
        return None;
    }
    let right = reader.read::<[f32; 3]>((entity + rvas.ped_right_vec) as usize)?;
    let fwd = reader.read::<[f32; 3]>((entity + rvas.ped_forward_vec) as usize)?;
    let up = reader.read::<[f32; 3]>((entity + rvas.ped_up_vec) as usize)?;
    let raw_pos = reader.read::<[u32; 4]>((entity + rvas.ped_pos_packed) as usize)?;
    decode_basis_and_pos(right, fwd, up, raw_pos)
}

/// Safely reads an entity's `Mat34V` `[right, forward, up, world_pos]` in ONE contiguous
/// `VirtualQuery` block when offsets lie within 128 bytes (4x fewer syscalls in hot pool loops!).
pub fn read_entity_basis_and_pos(
    entity: u64,
    rvas: &RvaTable,
) -> Option<([f32; 3], [f32; 3], [f32; 3], [f32; 3])> {
    if entity < 0x10000 {
        return None;
    }
    let min_off = rvas
        .ped_right_vec
        .min(rvas.ped_forward_vec)
        .min(rvas.ped_up_vec)
        .min(rvas.ped_pos_packed);
    let max_end = (rvas.ped_right_vec + 12)
        .max(rvas.ped_forward_vec + 12)
        .max(rvas.ped_up_vec + 12)
        .max(rvas.ped_pos_packed + 16);
    let span = max_end.saturating_sub(min_off) as usize;
    if span > 0 && span <= 128 {
        let mut buf = [0u8; 128];
        if !safe_read_bytes((entity + min_off) as usize, &mut buf[..span]) {
            return None;
        }
        let read_f32x3 = |off: u64| -> [f32; 3] {
            let i = (off - min_off) as usize;
            [
                f32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]),
                f32::from_le_bytes([buf[i + 4], buf[i + 5], buf[i + 6], buf[i + 7]]),
                f32::from_le_bytes([buf[i + 8], buf[i + 9], buf[i + 10], buf[i + 11]]),
            ]
        };
        let pi = (rvas.ped_pos_packed - min_off) as usize;
        let raw_pos = [
            u32::from_le_bytes([buf[pi], buf[pi + 1], buf[pi + 2], buf[pi + 3]]),
            u32::from_le_bytes([buf[pi + 4], buf[pi + 5], buf[pi + 6], buf[pi + 7]]),
            u32::from_le_bytes([buf[pi + 8], buf[pi + 9], buf[pi + 10], buf[pi + 11]]),
            u32::from_le_bytes([buf[pi + 12], buf[pi + 13], buf[pi + 14], buf[pi + 15]]),
        ];
        return decode_basis_and_pos(
            read_f32x3(rvas.ped_right_vec),
            read_f32x3(rvas.ped_forward_vec),
            read_f32x3(rvas.ped_up_vec),
            raw_pos,
        );
    }
    let mut reader = FastSafeReader::new();
    read_entity_basis_and_pos_with_reader(&mut reader, entity, rvas)
}

/// Safely updates all live pedestrian population density multiplier globals (`0.0..=3.0`).
/// Uses a zero-alloc `FastSafeReader` dirty-check so unchanged globals skip write syscalls!
pub fn direct_set_ped_density(base: u64, rvas: &RvaTable, mult: f32) -> Result<(), &'static str> {
    if base == 0 {
        return Err("Offline preview mode");
    }
    if !rvas.loaded {
        return Err("rvas.json not loaded");
    }
    let v = mult.clamp(0.0, 3.0);
    let mut reader = FastSafeReader::new();
    let mut ok = 0usize;
    for rva in [
        rvas.ped_density_persist_1,
        rvas.ped_density_persist_2,
        rvas.ped_density_persist_3,
        rvas.ped_density_mult_1,
        rvas.ped_density_mult_2,
        rvas.ped_density_mult_3,
        rvas.ped_density_mult_4,
        rvas.ped_density_mult_5,
        rvas.ped_density_mult_6,
    ] {
        if rva == 0 {
            continue;
        }
        let addr = (base + rva) as usize;
        if let Some(cur) = reader.read::<f32>(addr)
            && cur.is_finite()
            && (cur - v).abs() <= 1e-4
        {
            ok += 1;
            continue;
        }
        if safe_write::<f32>(addr, v) {
            ok += 1;
        }
    }
    if ok > 0 {
        Ok(())
    } else {
        Err("Ped density globals missing or not writable")
    }
}

/// Safely updates all live vehicle / traffic & parked density multiplier globals (`0.0..=3.0`)
/// AND raises the engine's `vminss` caps (`veh_traffic_density_cap` / `veh_parked_density_cap` =
/// `mult.max(1.0)`) so values `> 1.0x` are never silently clamped back to `1.0x`!
pub fn direct_set_veh_density(base: u64, rvas: &RvaTable, mult: f32) -> Result<(), &'static str> {
    if base == 0 {
        return Err("Offline preview mode");
    }
    if !rvas.loaded {
        return Err("rvas.json not loaded");
    }
    let v = mult.clamp(0.0, 3.0);
    let cap_v = v.max(1.0);
    let mut reader = FastSafeReader::new();
    let mut ok = 0usize;
    let has_v50 = rvas.veh_traffic_density_persist != 0
        || rvas.veh_traffic_density_frame != 0
        || rvas.veh_parked_density_persist != 0
        || rvas.veh_parked_density_frame != 0;
    let write_f32_dirty = |reader: &mut FastSafeReader, rva: u64, val: f32| -> bool {
        if rva == 0 {
            return false;
        }
        let addr = (base + rva) as usize;
        if let Some(cur) = reader.read::<f32>(addr)
            && cur.is_finite()
            && (cur - val).abs() <= 1e-4
        {
            return true;
        }
        safe_write::<f32>(addr, val)
    };
    if has_v50 {
        for rva in [
            rvas.veh_traffic_density_frame,
            rvas.veh_traffic_density_persist,
            rvas.veh_random_density,
            rvas.veh_parked_density_frame,
            rvas.veh_parked_density_persist,
        ] {
            if write_f32_dirty(&mut reader, rva, v) {
                ok += 1;
            }
        }
        for cap_rva in [rvas.veh_traffic_density_cap, rvas.veh_parked_density_cap] {
            if write_f32_dirty(&mut reader, cap_rva, cap_v) {
                ok += 1;
            }
        }
    } else {
        for rva in [rvas.veh_density_mult_1, rvas.veh_density_mult_2] {
            if write_f32_dirty(&mut reader, rva, v) {
                ok += 1;
            }
        }
    }
    if ok > 0 {
        Ok(())
    } else {
        Err("Vehicle density globals missing or not writable")
    }
}

/// One live body-morph preset entry from `body_morph_table` (`stride = 0x48`).
#[derive(Clone, Debug)]
pub struct BodyMorphPreset {
    pub preset_hash: u32,
    /// `(expr_id32, values)` across unisex + male + female lists (channel 0=unisex, 1=male, 2=female).
    pub morphs: Vec<(u8, u32, Vec<f32>)>,
}

/// Scans all body-morph presets from `body_morph_table` / `body_morph_count` (100% read-only).
pub fn read_body_morph_presets(base: u64, rvas: &RvaTable) -> Vec<BodyMorphPreset> {
    let mut out = Vec::new();
    if base == 0 || rvas.body_morph_table == 0 || rvas.body_morph_count == 0 {
        return out;
    }
    let tbl = safe_read::<u64>((base + rvas.body_morph_table) as usize).unwrap_or(0);
    let cnt = safe_read::<u16>((base + rvas.body_morph_count) as usize).unwrap_or(0);
    if tbl < 0x10000 || cnt == 0 {
        return out;
    }
    for g in 0..u64::from(cnt.min(64)) {
        let entry = tbl + g * 0x48;
        let preset_hash = safe_read::<u32>(entry as usize).unwrap_or(0);
        let mut morphs = Vec::new();
        for (ch, arr_off) in [0x08u64, 0x18, 0x28].into_iter().enumerate() {
            let acnt = safe_read::<u32>((entry + arr_off + 4) as usize).unwrap_or(0);
            let aptr = safe_read::<u64>((entry + arr_off + 8) as usize).unwrap_or(0);
            if aptr > 0x10000 && acnt > 0 && acnt < 128 {
                for k in 0..u64::from(acnt) {
                    let item = aptr + k * 0x18;
                    let id = safe_read::<u32>(item as usize).unwrap_or(0);
                    let vcnt = safe_read::<u32>((item + 0x0c) as usize).unwrap_or(0);
                    let vptr = safe_read::<u64>((item + 0x10) as usize).unwrap_or(0);
                    let mut vals = Vec::new();
                    if vptr > 0x10000 && vcnt > 0 && vcnt < 32 {
                        for vi in 0..u64::from(vcnt) {
                            if let Some(fv) = safe_read::<f32>((vptr + vi * 4) as usize) {
                                vals.push(fv);
                            }
                        }
                    }
                    if id != 0 {
                        morphs.push((ch as u8, id, vals));
                    }
                }
            }
        }
        out.push(BodyMorphPreset { preset_hash, morphs });
    }
    out
}

/// Runtime-discovered body physique morph groups partitioned cleanly from `body_morph_table`:
/// - `fat_ids`: signed body-weight / fat axes (`-1.5` skinny .. `0.0` normal .. `+2.0` super fat).
/// - `belly_ids`: positive-only torso/belly volume axes (`0.0` flat .. `+2.0` max belly).
/// - `muscle_ids`: brawniness / muscle definition axes (`-0.5` lean .. `0.0` normal .. `+2.0` hulk).
/// - `all_ids`: every unique body morph ID discovered in channel 0.
#[derive(Clone, Debug, Default)]
pub struct BodyMorphAxes {
    pub fat_ids: Vec<u32>,
    pub belly_ids: Vec<u32>,
    pub muscle_ids: Vec<u32>,
    pub all_ids: Vec<u32>,
    pub presets: Vec<BodyMorphPreset>,
}

/// Cleanly partitions external `names::body_morphs()` catalog entries into exact Muscle (12),
/// Belly (1), and Fat (11) expression axes with zero hardcoded hashes (preventing belly weight
/// from ever being misclassified into `muscle_ids`).
pub(crate) fn partition_body_morph_axes_from_catalog(
    morphs: &[crate::names::BodyMorphEntry],
) -> BodyMorphAxes {
    let mut axes = BodyMorphAxes::default();
    for m in morphs {
        if m.expr_hash == 0 {
            continue;
        }
        if !axes.all_ids.contains(&m.expr_hash) {
            axes.all_ids.push(m.expr_hash);
        }
        let low = m.name.to_ascii_lowercase();
        if low.contains("belly") || low.contains("stomach") {
            if !axes.belly_ids.contains(&m.expr_hash) {
                axes.belly_ids.push(m.expr_hash);
            }
        } else if (m.min + 0.5).abs() < 0.05 {
            if !axes.muscle_ids.contains(&m.expr_hash) {
                axes.muscle_ids.push(m.expr_hash);
            }
        } else if (m.min + 1.0).abs() < 0.05
            && !low.contains("breasts")
            && !low.contains("cleavage")
            && !low.contains("buttocks size")
        {
            if !axes.fat_ids.contains(&m.expr_hash) {
                axes.fat_ids.push(m.expr_hash);
            }
        }
    }
    axes
}

/// Dynamically partitions `names::body_morphs()` + `body_morph_table` presets into exact Fat,
/// Belly, and Muscle morph groups with zero hardcoded hashes.
pub fn classify_body_morph_axes(base: u64, rvas: &RvaTable) -> BodyMorphAxes {
    let presets = read_body_morph_presets(base, rvas);
    let catalog_morphs = crate::names::body_morphs();
    let mut axes = partition_body_morph_axes_from_catalog(&catalog_morphs);
    let have_catalog = !axes.muscle_ids.is_empty() && !axes.fat_ids.is_empty();

    if !presets.is_empty() {
        // Track (id, min_val, max_val, max_vals_len) across all live presets.
        let mut stats: Vec<(u32, f32, f32, usize)> = Vec::new();
        for pr in &presets {
            for (ch, id, vals) in &pr.morphs {
                if *ch != 0 || *id == 0 {
                    continue;
                }
                let (mut mn, mut mx) = (f32::INFINITY, f32::NEG_INFINITY);
                for &v in vals {
                    if v < mn {
                        mn = v;
                    }
                    if v > mx {
                        mx = v;
                    }
                }
                if !mn.is_finite() {
                    mn = 0.0;
                    mx = 0.0;
                }
                if let Some(entry) = stats.iter_mut().find(|e| e.0 == *id) {
                    if mn < entry.1 {
                        entry.1 = mn;
                    }
                    if mx > entry.2 {
                        entry.2 = mx;
                    }
                    if vals.len() > entry.3 {
                        entry.3 = vals.len();
                    }
                } else {
                    stats.push((*id, mn, mx, vals.len()));
                }
            }
        }
        for (id, mn, mx, max_len) in stats {
            if !axes.all_ids.contains(&id) {
                axes.all_ids.push(id);
            }
            if !have_catalog {
                if max_len > 1 {
                    if !axes.belly_ids.contains(&id) {
                        axes.belly_ids.push(id);
                    }
                } else if mn <= -0.90 && mx >= 0.90 {
                    if !axes.fat_ids.contains(&id) {
                        axes.fat_ids.push(id);
                    }
                } else if mn >= -0.05 && mx >= 0.90 && !axes.muscle_ids.contains(&id) {
                    axes.muscle_ids.push(id);
                }
            }
        }
    }
    axes.presets = presets;
    axes
}

/// Converts `(hue_deg: 0..360, s: 0..1, v: 0..1)` to normalized `[r, g, b]` in `0.0..=1.0`.
pub fn hsv_to_rgb_f32(h: f32, s: f32, v: f32) -> [f32; 3] {
    let c = v * s;
    let h_mod = h.rem_euclid(360.0);
    let x = c * (1.0 - ((h_mod / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h_mod as i32) / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        (r + m).clamp(0.0, 1.0),
        (g + m).clamp(0.0, 1.0),
        (b + m).clamp(0.0, 1.0),
    ]
}

/// Maps verified `CVehicleModelInfo` `m_vehicleClass` (`0..=29`, 5-bit `eVehicleClass`) +
/// `m_vehicleType` tie-breaker cleanly into Menyoo Vehicle Spawner category buckets.
pub fn classify_vehicle_class(veh_class: Option<u8>, veh_type: u8) -> &'static str {
    if let Some(raw_cls) = veh_class {
        let cls = raw_cls & 0x1f;
        return match cls {
            0 => match veh_type {
                1 => "Planes",
                2 => "Off-Road",
                5 | 6 => "Helicopters",
                7 => "Motorcycles",
                8 => "Cycles",
                9..=11 => "Boats",
                12..=14 => "Trains",
                _ => "Compacts",
            },
            1 => "Sedans",
            2 => "SUVs",
            3 => "Coupes",
            4 => "Muscle",
            5 => "Sports Classics",
            6 => "Sports",
            7 => "Super",
            8 => "Motorcycles",
            9 | 22 => "Off-Road",
            10 | 28 => "Industrial",
            11 => "Utility",
            12 => "Vans",
            13 => "Cycles",
            14 => "Boats",
            15 => "Helicopters",
            16 => "Planes",
            17 => "Service",
            18 => "Emergency",
            19 => "Military",
            20 => "Commercial",
            21 => "Trains",
            26 => "Weaponized",
            27 => "Armored",
            _ => "Special Vehicles",
        };
    }
    match veh_type {
        0 => "Sedans",
        1 => "Planes",
        2 => "Off-Road",
        5 | 6 => "Helicopters",
        7 => "Motorcycles",
        8 => "Cycles",
        9..=11 => "Boats",
        12..=14 => "Trains",
        _ => "Special Vehicles",
    }
}

/// Fast page-cached `VirtualQuery` reader for bulk read-only table walks.
/// Uses a 4-slot L1 hot ring + sorted VM region cache (up to 1,024 committed readable regions)
/// with a SINGLE `VirtualQuery` per cold region — eliminating 8-slot cache thrashing and
/// collapsing 1,000,000+ kernel VAD-lock syscalls during model-table scans down to ~30!
pub struct FastSafeReader {
    hot: [(usize, usize); 4],
    next_hot: usize,
    regions: Vec<(usize, usize)>,
    /// `GH #106` + `GH #128`: epoch, volatile transition gen, and TTL deadline for cached regions.
    epoch: u64,
    vgen: u64,
    expires_tick: u64,
}

impl FastSafeReader {
    pub fn new() -> Self {
        let tick_now = SAFE_MEM_TICK.load(std::sync::atomic::Ordering::Relaxed);
        Self {
            hot: [(0, 0); 4],
            next_hot: 0,
            regions: Vec::new(),
            epoch: SAFE_MEM_EPOCH.load(std::sync::atomic::Ordering::Relaxed),
            vgen: SAFE_MEM_VOLATILE_GEN.load(std::sync::atomic::Ordering::Relaxed),
            expires_tick: if tick_now == 0 {
                u64::MAX
            } else {
                tick_now.saturating_add(SAFE_MEM_SPARSE_TTL_TICKS)
            },
        }
    }

    /// Drops cached regions on epoch/volatile transition bumps or sparse-tile TTL expiry so a
    /// long-lived reader never trusts decommitted pages AND never flushes every frame (`GH #128`).
    #[inline]
    fn refresh_if_tick_advanced(&mut self) {
        let epoch_now = SAFE_MEM_EPOCH.load(std::sync::atomic::Ordering::Relaxed);
        let vgen_now = SAFE_MEM_VOLATILE_GEN.load(std::sync::atomic::Ordering::Relaxed);
        let tick_now = SAFE_MEM_TICK.load(std::sync::atomic::Ordering::Relaxed);
        let expired = tick_now != 0 && tick_now >= self.expires_tick;
        if epoch_now != self.epoch || vgen_now != self.vgen || expired {
            self.epoch = epoch_now;
            self.vgen = vgen_now;
            self.expires_tick = if tick_now == 0 {
                u64::MAX
            } else {
                tick_now.saturating_add(SAFE_MEM_SPARSE_TTL_TICKS)
            };
            self.hot = [(0, 0); 4];
            self.next_hot = 0;
            self.regions.clear();
        }
    }

    #[inline]
    fn remember_region(&mut self, lo: usize, hi: usize) {
        self.hot[self.next_hot] = (lo, hi);
        self.next_hot = (self.next_hot + 1) & 3;
        if self.regions.len() < 1024 {
            let pos = self.regions.partition_point(|&(rlo, _)| rlo < lo);
            if self.regions.get(pos).copied() != Some((lo, hi)) {
                self.regions.insert(pos, (lo, hi));
            }
        }
    }

    #[inline]
    fn ensure_readable(&mut self, addr: usize, len: usize) -> bool {
        if addr < 0x10000 || len == 0 {
            return false;
        }
        let Some(end) = addr.checked_add(len) else {
            return false;
        };
        self.refresh_if_tick_advanced();
        for &(lo, hi) in &self.hot {
            if addr >= lo && end <= hi {
                return true;
            }
        }
        if !self.regions.is_empty() {
            let pos = self.regions.partition_point(|&(rlo, _)| rlo <= addr);
            if pos > 0 {
                let (lo, hi) = self.regions[pos - 1];
                if addr >= lo && end <= hi {
                    self.hot[self.next_hot] = (lo, hi);
                    self.next_hot = (self.next_hot + 1) & 3;
                    return true;
                }
            }
        }
        let Some((lo, hi)) = query_page_cached(addr, false) else {
            return false;
        };
        self.remember_region(lo, hi);
        if end <= hi {
            return true;
        }
        // Rare straddle across two adjacent committed regions: validate tail cleanly.
        is_readable_range(hi, end - hi)
    }

    #[inline]
    pub fn read<T: Copy>(&mut self, addr: usize) -> Option<T> {
        if !self.ensure_readable(addr, size_of::<T>()) {
            return None;
        }
        // SAFETY: `[addr, addr + size_of::<T>())` verified committed + readable.
        Some(unsafe { std::ptr::read_unaligned(addr as *const T) })
    }
}

/// Probes a `CVehicleModelInfo` struct safely (read-only) for an inline null-terminated
/// ASCII vehicle identifier (e.g. `SPORTS01`, `POLICE`, `JETSKI`), returning a nicely
/// title-cased display name if found.
fn try_read_inline_vehicle_name(reader: &mut FastSafeReader, mi: u64) -> Option<String> {
    let buf = reader.read::<[u8; 0x140]>((mi + 0x100) as usize)?;
    // Scan 4-byte-aligned slots inside `mi + 0x100..+0x230` for a clean ASCII vehicle name.
    for off in (0..0x120usize).step_by(4) {
        let first = buf[off];
        if !first.is_ascii_alphabetic() {
            continue;
        }
        let mut len = 0usize;
        let mut ok = true;
        let mut has_alpha = false;
        while off + len < buf.len() && len < 22 {
            let b = buf[off + len];
            if b == 0 {
                break;
            }
            if b.is_ascii_alphanumeric() || b == b'_' || b == b' ' || b == b'-' {
                if b.is_ascii_alphabetic() {
                    has_alpha = true;
                }
                len += 1;
            } else {
                ok = false;
                break;
            }
        }
        if ok && has_alpha && (3..=20).contains(&len) && off + len < buf.len() && buf[off + len] == 0
        {
            let raw = std::str::from_utf8(&buf[off..off + len]).ok()?.trim();
            if raw.len() >= 3 && !raw.eq_ignore_ascii_case("null") {
                return Some(title_case_vehicle_name(raw));
            }
        }
    }
    None
}

fn title_case_vehicle_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut cap_next = true;
    for ch in raw.chars() {
        if ch == '_' || ch == '-' {
            out.push(' ');
            cap_next = true;
        } else if ch == ' ' {
            out.push(' ');
            cap_next = true;
        } else if cap_next {
            out.push(ch.to_ascii_uppercase());
            cap_next = false;
        } else {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

/// Safely reads a null-terminated localized display name from guest memory (up to 64 bytes)
/// using a caller-supplied page-cached `FastSafeReader`, strips engine `~...~` color/control tags,
/// and filters out placeholders or printf format strings.
pub fn read_clean_cstr_name_fast(reader: &mut FastSafeReader, ptr: u64) -> Option<String> {
    if ptr < 0x10000 {
        return None;
    }
    let mut raw = [0u8; 64];
    let mut len = 0usize;
    if let Some(chunk) = reader.read::<[u8; 64]>(ptr as usize) {
        while len < chunk.len() && chunk[len] != 0 {
            raw[len] = chunk[len];
            len += 1;
        }
    } else {
        while len < raw.len() {
            let b = reader.read::<u8>((ptr as usize).wrapping_add(len))?;
            if b == 0 {
                break;
            }
            raw[len] = b;
            len += 1;
        }
    }
    clean_localized_cstr_bytes(&raw[..len])
}

fn clean_localized_cstr_bytes(raw: &[u8]) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let text = std::str::from_utf8(raw).ok()?;
    // Strip inline `~x~` / `~HUD_COLOUR_...~` formatting tags cleanly.
    let mut stripped = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        if ch == '~' {
            in_tag = !in_tag;
            continue;
        }
        if !in_tag {
            stripped.push(ch);
        }
    }
    let cleaned: String = stripped
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = cleaned.trim();
    if !(2..=40).contains(&trimmed.len()) {
        return None;
    }
    let mut alpha_count = 0usize;
    for ch in trimmed.chars() {
        if ch.is_control()
            || matches!(ch, '%' | '{' | '}' | '|' | '\\' | '<' | '>' | '[' | ']' | '$' | '^')
        {
            return None;
        }
        if ch.is_ascii_alphabetic() {
            alpha_count += 1;
        }
    }
    if alpha_count < 2 {
        return None;
    }
    let lo = trimmed.to_ascii_lowercase();
    if matches!(
        lo.as_str(),
        "null"
            | "none"
            | "invalid"
            | "default"
            | "blank"
            | "unknown"
            | "empty"
            | "n/a"
            | "error"
            | "yes"
            | "no"
            | "on"
            | "off"
            | "ok"
            | "carnotfound"
    ) {
        return None;
    }
    Some(trimmed.to_owned())
}

#[inline]
fn is_plausible_text_hash(h: u32) -> bool {
    if h < 0x0001_0000 || h == 0xFFFF_FFFF {
        return false;
    }
    // Skip common IEEE-754 positive/negative small floats (0.01 .. 1000.0) & ASCII tag patterns.
    let top = h & 0x7F80_0000;
    if (0x3B80_0000..=0x4480_0000).contains(&top) && (h & 0x0000_FFFF) == 0 {
        return false;
    }
    true
}

static LAST_NAME_SCAN_DIAG: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn append_name_scan_diag(part: &str) {
    if let Ok(mut s) = LAST_NAME_SCAN_DIAG.lock() {
        if !s.is_empty() {
            s.push_str(" | ");
        }
        s.push_str(part);
        if s.len() > 600 {
            let keep = s.len() - 600;
            s.drain(..keep);
        }
    }
}

/// Auto-calibrates which 4-byte-aligned field offsets within a repeating engine struct (such as
/// `CVehicleModelInfo`, `CInventoryItemCatalog`, or `CItemInfo`) store live `.gxt2` display-name
/// hashes, returning up to 2 offsets sorted by `(more_distinct_names_first)` along with hit counts.
fn calibrate_struct_text_offsets(
    reader: &mut FastSafeReader,
    ptrs: &[u64],
    byte_len: usize,
) -> Vec<(usize, usize, usize)> {
    if ptrs.is_empty() || byte_len < 4 || !super::hook::is_installed() {
        return Vec::new();
    }
    let sample_n = ptrs.len().min(16);
    let mut probe_hashes: Vec<u32> = Vec::with_capacity(sample_n * (byte_len / 4));
    let mut per_obj: Vec<Vec<(usize, u32)>> = Vec::with_capacity(sample_n);
    for &p in &ptrs[..sample_n] {
        let mut fields = Vec::new();
        for off in (0..byte_len).step_by(4) {
            if let Some(h) = reader.read::<u32>((p + off as u64) as usize)
                && is_plausible_text_hash(h)
            {
                fields.push((off, h));
                probe_hashes.push(h);
            }
        }
        per_obj.push(fields);
    }
    let resolved = super::hook::resolve_text_hashes_blocking(&probe_hashes);
    if resolved.is_empty() {
        return Vec::new();
    }
    let mut hits_by_off = std::collections::HashMap::<usize, (usize, std::collections::HashSet<String>)>::new();
    for fields in &per_obj {
        for &(off, h) in fields {
            if let Some(name) = resolved.get(&h) {
                let entry = hits_by_off.entry(off).or_default();
                entry.0 += 1;
                entry.1.insert(name.clone());
            }
        }
    }
    let mut ranked: Vec<(usize, usize, usize)> = hits_by_off
        .into_iter()
        .map(|(off, (hits, uniq))| (off, hits, uniq.len()))
        .filter(|&(_, hits, uniq)| hits >= 2 || (sample_n <= 4 && uniq >= 1))
        .collect();
    ranked.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(3);
    ranked
}

/// 100% safe, read-only, page-cached `VirtualQuery` walk of the live `g_ModelInfoHashTable`
/// to discover every registered vehicle in memory (`< 2 ms`), grouped by real `VehicleType`
/// and dynamically named via the title's live `.gxt2` localization table (`theText::GetByHash`)!
pub fn scan_live_vehicle_catalog(base: u64, rvas: &RvaTable) -> Vec<CheatVehicleEntry> {
    if base == 0
        || !rvas.loaded
        || rvas.model_info_bitset == 0
        || rvas.model_info_array == 0
        || rvas.model_info_stride == 0
        || rvas.model_info_buckets == 0
        || rvas.model_info_bucket_count == 0
    {
        return Vec::new();
    }

    let mut reader = FastSafeReader::new();
    let Some(bucket_count) = reader.read::<u32>((base + rvas.model_info_bucket_count) as usize)
    else {
        return Vec::new();
    };
    let Some(bitset_ptr) = reader.read::<u64>((base + rvas.model_info_bitset) as usize) else {
        return Vec::new();
    };
    let Some(array_ptr) = reader.read::<u64>((base + rvas.model_info_array) as usize) else {
        return Vec::new();
    };
    let Some(stride) = reader.read::<u32>((base + rvas.model_info_stride) as usize) else {
        return Vec::new();
    };
    if bucket_count == 0
        || bucket_count > 16_384
        || bitset_ptr < 0x10000
        || array_ptr < 0x10000
        || !(8..=128).contains(&stride)
    {
        return Vec::new();
    }

    let mut seen_hashes = std::collections::HashSet::<u64>::with_capacity(1024);
    let mut raw_vehs: Vec<(u64, u64, u8, Option<u8>)> = Vec::with_capacity(512);
    let buckets_base = base + rvas.model_info_buckets;
    let mut visited = 0usize;

    for b in 0..bucket_count as u64 {
        let b_addr = buckets_base + b * 0x58;
        let Some(cnt) = reader.read::<u32>((b_addr + 0x0c) as usize) else {
            continue;
        };
        if cnt == 0 || cnt > 65_536 {
            continue;
        }
        let Some(hashes_ptr) = reader.read::<u64>((b_addr + 0x10) as usize) else {
            continue;
        };
        let Some(ids_ptr) = reader.read::<u64>((b_addr + 0x20) as usize) else {
            continue;
        };
        if hashes_ptr < 0x10000 || ids_ptr < 0x10000 {
            continue;
        }

        for i in 0..cnt as u64 {
            visited += 1;
            if visited > 2_000_000 {
                break;
            }
            let Some(hash64) = reader.read::<u64>((hashes_ptr + i * 8) as usize) else {
                break;
            };
            if hash64 == 0 || !seen_hashes.insert(hash64) {
                continue;
            }
            let Some(raw_id) = reader.read::<u32>((ids_ptr + i * 4) as usize) else {
                break;
            };
            let idx = raw_id & 0x3F_FFFF;
            if idx == 0x3F_FFFF {
                continue;
            }
            let Some(bbyte) = reader.read::<u8>((bitset_ptr + u64::from(idx >> 3)) as usize) else {
                continue;
            };
            if (bbyte & (1u8 << (idx & 7))) == 0 {
                continue;
            }
            let Some(mi) =
                reader.read::<u64>((array_ptr + u64::from(idx) * u64::from(stride)) as usize)
            else {
                continue;
            };
            if mi < 0x10000 {
                continue;
            }
            let Some(type_byte) = reader.read::<u8>((mi + rvas.model_info_type_byte) as usize)
            else {
                continue;
            };
            // `MI_TYPE_VEHICLE == 5` (low 3 bits of `CBaseModelInfo + 0x99`).
            if (type_byte & 7) != 5 {
                continue;
            }
            let veh_type = reader
                .read::<u8>((mi + rvas.model_info_veh_type) as usize)
                .unwrap_or(0);
            let veh_class = if rvas.model_info_veh_class != 0 {
                reader.read::<u8>((mi + rvas.model_info_veh_class) as usize)
            } else {
                None
            };
            raw_vehs.push((mi, hash64, veh_type, veh_class));
            if raw_vehs.len() >= 4096 {
                break;
            }
        }
        if raw_vehs.len() >= 4096 || visited > 2_000_000 {
            break;
        }
    }

    // Dynamically resolve real vehicle Make + Model names via live `theText::GetByHash`!
    let mut text_map = std::collections::HashMap::<u32, String>::new();
    let mut cal_offs: Vec<(usize, usize, usize)> = Vec::new();
    if rvas.fn_get_text_by_hash != 0 && super::hook::is_installed() && !raw_vehs.is_empty() {
        let sample_ptrs: Vec<u64> = raw_vehs.iter().take(16).map(|&(mi, _, _, _)| mi).collect();
        cal_offs = calibrate_struct_text_offsets(&mut reader, &sample_ptrs, 0x380);
        let mut batch_hashes: Vec<u32> = Vec::with_capacity(raw_vehs.len() * 4);
        for &(mi, hash64, _, _) in &raw_vehs {
            let lo32 = hash64 as u32;
            let hi32 = (hash64 >> 32) as u32;
            if is_plausible_text_hash(lo32) {
                batch_hashes.push(lo32);
            }
            if is_plausible_text_hash(hi32) {
                batch_hashes.push(hi32);
            }
            for &(off, _, _) in &cal_offs {
                if let Some(h) = reader.read::<u32>((mi + off as u64) as usize)
                    && is_plausible_text_hash(h)
                {
                    batch_hashes.push(h);
                }
            }
        }
        text_map = super::hook::resolve_text_hashes_blocking(&batch_hashes);
    }

    let mut named_count = 0usize;
    let mut out = Vec::<CheatVehicleEntry>::with_capacity(raw_vehs.len());
    for (mi, hash64, veh_type, veh_class) in raw_vehs {
        let category = classify_vehicle_class(veh_class, veh_type).to_owned();
        let builtin_match = rvas
            .builtin_vehicles
            .iter()
            .find(|v| v.hash64 == hash64)
            .map(|v| v.name.clone());

        // Prefer calibrated `(model, make)` text hashes from `CVehicleModelInfo`, then hash64 halves!
        let mut resolved_parts: Vec<String> = Vec::new();
        for &(off, _, _) in &cal_offs {
            if let Some(h) = reader.read::<u32>((mi + off as u64) as usize)
                && let Some(s) = text_map.get(&h)
                && !resolved_parts.iter().any(|p| p.eq_ignore_ascii_case(s))
            {
                resolved_parts.push(s.clone());
            }
        }
        let live_name = if resolved_parts.len() >= 2 {
            // Put shorter/manufacturer name first (`Make Model`), keeping model name prominent.
            let model = &resolved_parts[0];
            let make = &resolved_parts[1];
            if model.to_ascii_lowercase().contains(&make.to_ascii_lowercase()) {
                Some(model.clone())
            } else if make.to_ascii_lowercase().contains(&model.to_ascii_lowercase()) {
                Some(make.clone())
            } else {
                Some(format!("{make} {model}"))
            }
        } else if let Some(single) = resolved_parts.into_iter().next() {
            Some(single)
        } else {
            text_map
                .get(&(hash64 as u32))
                .or_else(|| text_map.get(&((hash64 >> 32) as u32)))
                .cloned()
        };

        let db_name = crate::names::lookup_vehicle(hash64);
        let (name, has_display_name) = if let Some(real_name) = live_name {
            named_count += 1;
            (real_name, true)
        } else if let Some(db) = db_name.clone() {
            named_count += 1;
            (db, true)
        } else if let Some(inline) = try_read_inline_vehicle_name(&mut reader, mi) {
            named_count += 1;
            (inline, true)
        } else if let Some(bname) = builtin_match {
            let named = !bname.contains("[0x");
            if named {
                named_count += 1;
            }
            (bname, named)
        } else {
            let short = match veh_type {
                0 => "Car",
                1 => "Plane",
                2 => "Quad",
                5 => "Heli",
                6 => "Blimp",
                7 => "Bike",
                8 => "Cycle",
                9..=11 => "Boat",
                12..=14 => "Train",
                _ => "Vehicle",
            };
            (
                format!("{short} #{:03} [0x{:08X}]", out.len() + 1, (hash64 >> 32) as u32),
                false,
            )
        };
        let model_name = db_name
            .filter(|d| !d.eq_ignore_ascii_case(&name))
            .unwrap_or_default();
        out.push(CheatVehicleEntry {
            name,
            model_name,
            category,
            has_display_name,
            hash64,
        });
    }

    let offs_desc: Vec<String> = cal_offs
        .iter()
        .map(|&(o, h, u)| format!("+0x{o:x}({h}h/{u}u)"))
        .collect();
    append_name_scan_diag(&format!(
        "veh_named={named_count}/{} offs=[{}]",
        out.len(),
        offs_desc.join(",")
    ));

    out.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| b.has_display_name.cmp(&a.has_display_name))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.hash64.cmp(&b.hash64))
    });
    out
}

/// Pure helper validating a `CBlip` raw struct buffer using disassembly-verified offsets:
/// - `+0x20`: `[f32; 4]` world position `(x, y, z, w)`
/// - `+0xb0`: `u16` route/waypoint flags (`0x0400` = active GPS/waypoint route)
/// - `+0xc1`: `u8` `eBlipState` (`> 3` = active/valid blip)
/// - `+0x110`: `u64` attached `CEntity*` (`0` = unattached map pin / waypoint)
#[inline]
fn read_cblip_pos_and_flags_with_reader(
    reader: &mut FastSafeReader,
    blip_addr: usize,
) -> Option<([f32; 3], u16, bool)> {
    if blip_addr < 0x10000 {
        return None;
    }
    let state = reader.read::<u8>(blip_addr + 0xc1)?;
    if state <= 3 {
        return None;
    }
    let v = reader.read::<[f32; 4]>(blip_addr + 0x20)?;
    if !v[0].is_finite()
        || !v[1].is_finite()
        || !v[2].is_finite()
        || v[0].abs() >= 20_000.0
        || v[1].abs() >= 20_000.0
        || (v[0].abs() <= 1.0 && v[1].abs() <= 1.0)
    {
        return None;
    }
    let bflags = reader.read::<u16>(blip_addr + 0xb0).unwrap_or(0);
    let attached = reader.read::<u64>(blip_addr + 0x110).unwrap_or(0) > 0x10000;
    Some(([v[0], v[1], v[2]], bflags, attached))
}

fn read_pausemap_poi_marker_diag_with_reader(
    reader: &mut FastSafeReader,
    base: u64,
    rvas: &RvaTable,
    group_budget: Option<(&std::sync::atomic::AtomicU32, u32)>,
) -> Option<(u32, [f32; 3])> {
    if !rvas.loaded
        || rvas.g_map_marker_mgr == 0
        || rvas.map_marker_groups_count_off == 0
        || rvas.map_marker_groups_ptr_off == 0
        || rvas.map_marker_group_stride == 0
        || rvas.map_marker_bucket_stride == 0
        || rvas.map_marker_entry_stride < 20
        || rvas.map_marker_count_off == 0
        || rvas.map_marker_max_entries == 0
    {
        return None;
    }
    let mgr_addr = base.checked_add(rvas.g_map_marker_mgr)?;
    let mgr = reader.read::<u64>(mgr_addr as usize)?;
    if mgr <= 0x10000 {
        return None;
    }
    let group_count = reader.read::<u32>((mgr.checked_add(rvas.map_marker_groups_count_off)?) as usize)?;
    let groups_ptr = reader.read::<u64>((mgr.checked_add(rvas.map_marker_groups_ptr_off)?) as usize)?;
    if group_count == 0 || group_count > 256 || groups_ptr <= 0x10000 {
        return None;
    }
    let g_stride = rvas.map_marker_group_stride;
    let b_stride = rvas.map_marker_bucket_stride;
    let e_off = rvas.map_marker_entries_off;
    let e_stride = rvas.map_marker_entry_stride;
    let cnt_off = rvas.map_marker_count_off;
    let max_cnt = rvas.map_marker_max_entries.min(256) as i32;

    let (start_g, step_cnt) = if let Some((cursor, max_groups)) = group_budget {
        let s = cursor.load(std::sync::atomic::Ordering::Relaxed) % group_count;
        let n = max_groups.clamp(1, group_count);
        cursor.store(
            (s.wrapping_add(n)) % group_count,
            std::sync::atomic::Ordering::Relaxed,
        );
        (s, n)
    } else {
        (0u32, group_count)
    };

    let mut best: Option<(u32, [f32; 3])> = None;
    for step in 0..step_cnt {
        let g = u64::from((start_g + step) % group_count);
        let Some(group) = groups_ptr.checked_add(g.checked_mul(g_stride)?) else {
            break;
        };
        let Some(ctrl) = reader.read::<[u8; 16]>(group as usize) else {
            continue;
        };
        for j in 0..16u64 {
            if (ctrl[j as usize] & 0x80) != 0 {
                continue; // empty or deleted Swiss-table slot
            }
            let Some(bucket) = group
                .checked_add(16)
                .and_then(|p| p.checked_add(j.checked_mul(b_stride)?))
            else {
                continue;
            };
            let Some(count) = reader.read::<i32>((bucket.wrapping_add(cnt_off)) as usize) else {
                continue;
            };
            if count <= 0 || count > max_cnt {
                continue;
            }
            let idx = (count - 1) as u64;
            let Some(entry) = bucket
                .checked_add(e_off)
                .and_then(|p| p.checked_add(idx.checked_mul(e_stride)?))
            else {
                continue;
            };
            let Some(v) = reader.read::<[f32; 4]>(entry as usize) else {
                continue;
            };
            let Some(blip_id) = reader.read::<u32>((entry.wrapping_add(16)) as usize) else {
                continue;
            };
            if v[0].is_finite()
                && v[1].is_finite()
                && v[2].is_finite()
                && (v[0].abs() > 1.0 || v[1].abs() > 1.0)
                && v[0].abs() < 20_000.0
                && v[1].abs() < 20_000.0
                && best.is_none_or(|(prev_id, _)| blip_id >= prev_id)
            {
                best = Some((blip_id, [v[0], v[1], v[2]]));
            }
        }
    }
    best
}

pub fn read_active_waypoint(base: u64, rvas: &RvaTable) -> Option<([f32; 3], bool)> {
    let mut reader = FastSafeReader::new();
    read_active_waypoint_with_reader(&mut reader, base, rvas, true, None, true, None, false)
}

#[allow(clippy::too_many_arguments)]
fn read_active_waypoint_with_reader(
    reader: &mut FastSafeReader,
    base: u64,
    rvas: &RvaTable,
    scan_poi_table: bool,
    poi_budget: Option<(&std::sync::atomic::AtomicU32, u32)>,
    scan_blip_pool: bool,
    blip_budget: Option<(&std::sync::atomic::AtomicU32, u32)>,
    user_pins_only: bool,
) -> Option<([f32; 3], bool)> {
    if base == 0 || !rvas.loaded {
        return None;
    }
    let valid_xy = |v: [f32; 4]| -> bool {
        v[0].is_finite()
            && v[1].is_finite()
            && v[2].is_finite()
            && v[0].abs() < 20_000.0
            && v[1].abs() < 20_000.0
            && (v[0].abs() > 1.0 || v[1].abs() > 1.0)
    };

    // Priority 0 (Schema v46): Live `g_waypointMgr` (`+0x08` `CBlip*`, `+0x14` `f32[2] m_waypointXY`,
    // `+0x28` `m_state == 2`, `+0x2e` `m_bSecondaryActiveFlag`). Always takes precedence over legacy
    // scalar slots so user waypoints never get shadowed by stale scene-load coordinates!
    let wp_mgr_rva = if rvas.g_waypoint_mgr != 0 {
        rvas.g_waypoint_mgr
    } else {
        rvas.g_map_marker_mgr
    };
    if wp_mgr_rva != 0
        && let Some(mgr_addr) = base.checked_add(wp_mgr_rva)
        && let Some(mgr) = reader.read::<u64>(mgr_addr as usize)
        && mgr > 0x10000
    {
        // Schema v57 (`@mystifiedsky` stale-pin fix): `GetWaypointCoords` returns `(0,0,0)` whenever
        // `*(mgr + 0x08)` is NULL even if stale `[mgr + 0x14]` XY or lingered `state == 2` / `+0x2e`
        // bytes remain after clearing/arriving at a prior waypoint. Strictly require a live waypoint
        // object pointer (`wp_blip > 0x10000`)!
        let wp_blip = reader.read::<u64>((mgr + 0x08) as usize).unwrap_or(0);
        if wp_blip > 0x10000
            && let Some(xy) = reader.read::<[f32; 2]>((mgr + 0x14) as usize)
            && valid_xy([xy[0], xy[1], 0.0, 0.0])
        {
            return Some(([xy[0], xy[1], 0.0], true));
        }
    }

    // Priority 1: Primary Pause Map Waypoint (`waypoint_active == 1` -> `waypoint_pos`)
    if rvas.waypoint_active != 0
        && rvas.waypoint_pos != 0
        && reader.read::<u8>((base + rvas.waypoint_active) as usize) == Some(1)
        && let Some(v) = reader.read::<[f32; 4]>((base + rvas.waypoint_pos) as usize)
        && valid_xy(v)
    {
        return Some(([v[0], v[1], v[2]], true));
    }
    // Priority 2: Active Waypoint Blip Pointer (`eBlipState[+0xc1] > 3` -> coords at `+0x20`!)
    if rvas.waypoint_blip_ptr != 0
        && let Some(blip) = reader.read::<u64>((base + rvas.waypoint_blip_ptr) as usize)
        && let Some((pos, _, _)) = read_cblip_pos_and_flags_with_reader(reader, blip as usize)
    {
        return Some((pos, true));
    }
    // Priority 3: Pause Menu Map Marker / PlayerMarker Pin (`map_marker_active_id != 0` -> `map_marker_pos`)
    if rvas.map_marker_active_id != 0
        && rvas.map_marker_pos != 0
        && reader
            .read::<u32>((base + rvas.map_marker_active_id) as usize)
            .unwrap_or(0)
            != 0
        && let Some(v) = reader.read::<[f32; 4]>((base + rvas.map_marker_pos) as usize)
        && valid_xy(v)
    {
        return Some(([v[0], v[1], v[2]], true));
    }
    // Priority 4: Pause-Map `ADD MARKER (X)` Point-of-Interest Swiss-Table (`g_map_marker_mgr`)
    if scan_poi_table
        && let Some((_, pos)) =
            read_pausemap_poi_marker_diag_with_reader(reader, base, rvas, poi_budget)
    {
        return Some((pos, true));
    }
    // Priority 5: Portal / Secondary User-Placed Map Pin (`waypoint_pin_active == 1` -> `waypoint_pin_pos`)
    if rvas.waypoint_pin_active != 0
        && rvas.waypoint_pin_pos != 0
        && reader.read::<u8>((base + rvas.waypoint_pin_active) as usize) == Some(1)
        && let Some(v) = reader.read::<[f32; 4]>((base + rvas.waypoint_pin_pos) as usize)
        && valid_xy(v)
    {
        return Some(([v[0], v[1], v[2]], true));
    }
    // Priority 5b: GPS Route Slot 0 & Slot 1 (`gps_route_slots_base`, `+0x1d0`, `gps_route_slot0/1`:
    // `*(u8*)slot == 1` -> `Vec4` at `+0x10`, fallback `+0x20`). Skipped when `user_pins_only == true`
    // because active mission/safehouse yellow GPS routes also populate these route slots!
    if !user_pins_only {
        let slot1_derived = if rvas.gps_route_slots_base != 0 {
            rvas.gps_route_slots_base.saturating_add(0x1d0)
        } else {
            0
        };
        for slot_rva in [
            rvas.gps_route_slots_base,
            slot1_derived,
            rvas.gps_route_slot0,
            rvas.gps_route_slot1,
        ] {
            if slot_rva != 0 && reader.read::<u8>((base + slot_rva) as usize) == Some(1) {
                for off in [0x10u64, 0x20] {
                    if let Some(v) = reader.read::<[f32; 4]>((base + slot_rva + off) as usize)
                        && valid_xy(v)
                    {
                        return Some(([v[0], v[1], v[2]], true));
                    }
                }
            }
        }
    }
    // Priority 6: Alternate Map Menu Pin (`map_pin_alt_active == 1`) & Legacy / Scripted GPS Waypoint
    if rvas.map_pin_alt_active != 0
        && rvas.map_pin_alt_pos != 0
        && reader.read::<u8>((base + rvas.map_pin_alt_active) as usize) == Some(1)
        && let Some(v) = reader.read::<[f32; 4]>((base + rvas.map_pin_alt_pos) as usize)
        && valid_xy(v)
    {
        return Some(([v[0], v[1], v[2]], true));
    }
    if !user_pins_only
        && rvas.gps_waypoint_active != 0
        && rvas.gps_waypoint_pos != 0
        && reader
            .read::<u8>((base + rvas.gps_waypoint_active) as usize)
            .unwrap_or(0)
            != 0
        && let Some(v) = reader.read::<[f32; 4]>((base + rvas.gps_waypoint_pos) as usize)
        && valid_xy(v)
    {
        return Some(([v[0], v[1], v[2]], false));
    }
    // Priority 6b: Live `g_BlipPool` route-tagged scan (only when `scan_blip_pool` is requested!)
    if scan_blip_pool
        && rvas.blip_pool != 0
        && let Some(pool) = reader.read::<u64>((base + rvas.blip_pool) as usize)
        && pool > 0x10000
    {
        if let (Some(storage), Some(elem_size), Some(max_count), Some(flags_ptr)) = (
            reader.read::<u64>((pool + rvas.pool_storage) as usize),
            reader.read::<u32>((pool + rvas.pool_elem_size) as usize),
            reader.read::<u32>((pool + rvas.pool_max_count) as usize),
            reader.read::<u64>((pool + rvas.pool_flags) as usize),
        ) && storage > 0x10000
            && flags_ptr > 0x10000
            && (0xA0..=4096).contains(&elem_size)
            && (1..=16_384).contains(&max_count)
        {
            let valid_mask = reader.read::<u32>((pool + 0x30) as usize).unwrap_or(0);
            let mut attached_routed: Option<[f32; 3]> = None;
            let (start_i, step_cnt) = if let Some((cursor, max_slots)) = blip_budget {
                let s = cursor.load(std::sync::atomic::Ordering::Relaxed) % max_count;
                let n = max_slots.clamp(1, max_count);
                let next = (s.wrapping_add(n)) % max_count;
                cursor.store(next, std::sync::atomic::Ordering::Relaxed);
                (s, n)
            } else {
                (0u32, max_count)
            };
            for step in 0..step_cnt {
                let i = u64::from((start_i + step) % max_count);
                let Some(fl) = reader.read::<u32>((flags_ptr + i * 4) as usize) else {
                    break;
                };
                if valid_mask != 0 {
                    if (fl & valid_mask) != valid_mask {
                        continue;
                    }
                } else if fl == 0 {
                    continue;
                }
                let blip = storage + i * u64::from(elem_size);
                let state = reader.read::<u8>((blip + 0xc1) as usize).unwrap_or(0);
                if state <= 3 {
                    continue;
                }
                let bflags = reader.read::<u16>((blip + 0xb0) as usize).unwrap_or(0);
                if (bflags & 0x0400) == 0 {
                    continue;
                }
                if let Some(v) = reader.read::<[f32; 4]>((blip + 0x20) as usize)
                    && valid_xy(v)
                {
                    let attached = reader.read::<u64>((blip + 0x110) as usize).unwrap_or(0) > 0x10000;
                    if !attached {
                        return Some(([v[0], v[1], v[2]], true));
                    }
                    if attached_routed.is_none() {
                        attached_routed = Some([v[0], v[1], v[2]]);
                    }
                }
            }
            if !user_pins_only
                && let Some(p) = attached_routed
            {
                return Some((p, false));
            }
        }
    }
    // Priority 7: Primary Map Blip Pointer (`+0x20`) -> Pause Map Focus Pin -> Pause Map Target Cursor (> 5m from player!).
    // Strictly skipped when `user_pins_only == true` so hovered safehouse/mission icons NEVER hijack Teleport to Waypoint!
    if user_pins_only {
        return None;
    }
    if rvas.primary_map_blip_ptr != 0
        && let Some(blip) = reader.read::<u64>((base + rvas.primary_map_blip_ptr) as usize)
        && let Some((pos, _, _)) = read_cblip_pos_and_flags_with_reader(reader, blip as usize)
    {
        return Some((pos, true));
    }
    let focus_active = rvas.map_focus_priority != 0
        && rvas.map_focus_pos != 0
        && reader
            .read::<i32>((base + rvas.map_focus_priority) as usize)
            .unwrap_or(0)
            > 0;
    let target_active = rvas.map_target_mode != 0
        && rvas.map_target_pos != 0
        && reader.read::<i32>((base + rvas.map_target_mode) as usize) == Some(2);
    if !focus_active && !target_active {
        return None;
    }
    // Lazy player position read — ONLY when focus/target cursor is actually active!
    let player_xy = if rvas.local_player_ped != 0
        && let Some(ped) = reader.read::<u64>((base + rvas.local_player_ped) as usize)
        && ped > 0x10000
    {
        read_entity_basis_and_pos_with_reader(reader, ped, rvas).map(|(_, _, _, p)| [p[0], p[1]])
    } else {
        None
    };
    let far_from_player = |v: [f32; 4]| -> bool {
        if let Some([px, py]) = player_xy {
            (v[0] - px).hypot(v[1] - py) > 5.0
        } else {
            true
        }
    };
    if focus_active
        && let Some(v) = reader.read::<[f32; 4]>((base + rvas.map_focus_pos) as usize)
        && valid_xy(v)
        && far_from_player(v)
    {
        return Some(([v[0], v[1], v[2]], true));
    }
    if target_active
        && let Some(v) = reader.read::<[f32; 4]>((base + rvas.map_target_pos) as usize)
        && valid_xy(v)
        && far_from_player(v)
    {
        return Some(([v[0], v[1], v[2]], true));
    }
    None
}

/// Queries the title's lock-free World HeightMap (streamed high-res tile with always-resident
/// low-res global fallback) for the exact terrain/surface height at any `(x, y)` on the map.
pub fn query_world_height_at_xy(base: u64, rvas: &RvaTable, x: f32, y: f32) -> Option<f32> {
    if base == 0 || !rvas.loaded || rvas.fn_get_world_height_at_xy == 0 {
        return None;
    }
    if !x.is_finite() || !y.is_finite() || x.abs() >= 60_000.0 || y.abs() >= 60_000.0 {
        return None;
    }
    // SAFETY: verified pure 2-float Win64 ABI `(x: f32, y: f32) -> f32` heightmap sampler.
    let get_h: extern "system" fn(f32, f32) -> f32 =
        unsafe { std::mem::transmute((base + rvas.fn_get_world_height_at_xy) as usize) };
    let h = get_h(x, y);
    if h.is_finite() && (-30.0..=1500.0).contains(&h) {
        Some(h)
    } else {
        None
    }
}

/// Queries the title's lock-free World HeightMap `m_minHeights` (`[CWorldHeightMap + 0x58]`)
/// for the true street / terrain ground level UNDER buildings and overhangs (`#74`).
pub fn query_world_min_height_at_xy(base: u64, rvas: &RvaTable, x: f32, y: f32) -> Option<f32> {
    if base == 0 || !rvas.loaded || rvas.fn_get_world_min_height_at_xy == 0 {
        return None;
    }
    if !x.is_finite() || !y.is_finite() || x.abs() >= 60_000.0 || y.abs() >= 60_000.0 {
        return None;
    }
    // SAFETY: verified pure 2-float Win64 ABI `(x: f32, y: f32) -> f32` heightmap min-height sampler.
    let get_min_h: extern "system" fn(f32, f32) -> f32 =
        unsafe { std::mem::transmute((base + rvas.fn_get_world_min_height_at_xy) as usize) };
    let h = get_min_h(x, y);
    if h.is_finite() && (-30.0..=1500.0).contains(&h) {
        Some(h)
    } else {
        None
    }
}

/// Pure `#74` ground-Z selector combining `m_minHeights` (street/ground level under roofs),
/// `m_maxHeights` (building rooftops / bridge decks), and nearby streamed ground entities:
/// - Explicit 3D ground-floor blips/objectives (`2.0..=800.0`) are compared against `min_z`
///   (NOT rooftop `max_z`!) so interior/car-shop blips are NEVER bumped onto a 35 m roof.
/// - 2D pins over buildings (`max_z - min_z > 6.0 && min_z > 0.5`) use `min_z + 1.5` (street level),
///   while bridges over water (`min_z <= 0.5 && max_z > 3.0`) stay on the `max_z + 1.5` road deck!
pub fn choose_waypoint_ground_z(
    wp_z: f32,
    min_z: Option<f32>,
    max_z: Option<f32>,
    local_z: Option<f32>,
    fallback_z: f32,
) -> f32 {
    let valid_min = min_z.filter(|z| z.is_finite() && (-30.0..=1500.0).contains(z));
    let valid_max = max_z.filter(|z| z.is_finite() && (-30.0..=1500.0).contains(z));
    let valid_local = local_z.filter(|z| z.is_finite() && (-20.0..=1200.0).contains(z));

    // Explicit positive 3D elevation (e.g. mission objective, interior, or landmark):
    // compare against street/terrain `min_z` (fallback `max_z`) so ground-floor blips inside
    // tall buildings are NEVER bumped onto rooftops!
    if wp_z.is_finite() && (2.0..=800.0).contains(&wp_z) {
        if let Some(floor_z) = valid_min.or(valid_max) {
            if wp_z >= floor_z - 2.0 {
                return wp_z + 1.0;
            }
            return floor_z.max(1.5) + 1.8;
        }
        return wp_z + 1.0;
    }

    // 2D pause-map waypoint (Z == 0.0 or negative sentinel):
    let hm_ground = match (valid_min, valid_max) {
        (Some(mn), Some(mx)) => {
            if mx - mn > 6.0 && mn > 0.5 {
                // Building roof above solid terrain -> true ground/street level is `min_z`!
                Some(mn)
            } else {
                // Open road/terrain or bridge over water (`mn <= 0.5`) -> surface deck is `mx`!
                Some(mx)
            }
        }
        (Some(mn), None) => Some(mn),
        (None, Some(mx)) => Some(mx),
        (None, None) => None,
    };

    match (valid_local, hm_ground) {
        (Some(lz), Some(gz)) => {
            if lz >= gz - 3.5 && lz <= gz + 12.0 {
                lz.max(1.5)
            } else {
                gz.max(1.5) + 1.8
            }
        }
        (None, Some(gz)) => gz.max(1.5) + 1.8,
        (Some(lz), None) => lz.max(1.5),
        (None, None) => {
            if fallback_z.is_finite() {
                fallback_z.clamp(15.0, 90.0)
            } else {
                25.0
            }
        }
    }
}

/// Resolves a guaranteed-safe above-ground Z elevation for any 2D/3D waypoint `(x, y, z)`.
/// Rejects negative/sentinel Z values (e.g. `0.0` or `-200.0` from 2D pause-map pins) and
/// combines `m_minHeights` + `m_maxHeights` with nearby streamed ground entities (`#74`).
pub fn resolve_safe_waypoint_z(base: u64, rvas: &RvaTable, wp: [f32; 3], fallback_z: f32) -> f32 {
    let max_z = query_world_height_at_xy(base, rvas, wp[0], wp[1]);
    let min_z = query_world_min_height_at_xy(base, rvas, wp[0], wp[1]);
    let probe_ref_z = min_z.or(max_z).unwrap_or(fallback_z);
    let local_z = probe_ground_z_near_xy_opt(base, rvas, wp[0], wp[1], probe_ref_z);
    choose_waypoint_ground_z(wp[2], min_z, max_z, local_z, fallback_z)
}

/// Probes a `CItemInfo` / `CWeaponInfo` block for an inline ASCII identifier name if present.
fn try_read_inline_weapon_name(reader: &mut FastSafeReader, ptr: u64) -> Option<String> {
    let buf = reader.read::<[u8; 0x90]>(ptr as usize)?;
    for off in (0..0x78usize).step_by(4) {
        if !buf[off].is_ascii_alphabetic() {
            continue;
        }
        let mut len = 0usize;
        let mut ok = true;
        while off + len < buf.len() && len < 26 {
            let b = buf[off + len];
            if b == 0 {
                break;
            }
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                len += 1;
            } else {
                ok = false;
                break;
            }
        }
        if ok && (4..=24).contains(&len) && off + len < buf.len() && buf[off + len] == 0 {
            let s = std::str::from_utf8(&buf[off..off + len]).ok()?;
            if s.to_ascii_uppercase().starts_with("WEAPON_")
                || s.to_ascii_uppercase().starts_with("W_")
            {
                return Some(title_case_vehicle_name(s.trim_start_matches("WEAPON_")));
            }
        }
    }
    None
}

/// Safely walks `CInventoryItemCatalog` (`inv_catalog_db`, stride `0x68`) +
/// `CInventoryAwardDatabase` (`inv_item_db`, stride `0x70`) to build a map from
/// `CItemInfo`/`CWeaponInfo` `hash32` -> `(award_hash32, is_free_unconditional)` (`< 2 ms`).
/// Strictly ranks FREE, zero-prerequisite, unconditional, positive-quantity Story Mode awards
/// ahead of paid shop-purchase awards (`cost_cnt > 0` or `prereq_cnt > 0`)!
/// Returns `(award_db_count, catalog_db_count, item_info_hash_to_award)`.
pub fn scan_inv_award_map(
    base: u64,
    rvas: &RvaTable,
) -> (usize, usize, std::collections::HashMap<u32, (u32, bool)>) {
    // Score tuple (lower is better!): (prereq_cnt>0, cost_cnt>0, cond!=0, qty<=0, sub_cnt)
    let mut map = std::collections::HashMap::<u32, (u32, (u8, u8, u8, u8, u16))>::new();
    if base == 0 || !rvas.loaded || rvas.inv_item_db == 0 {
        return (0, 0, std::collections::HashMap::new());
    }
    let mut reader = FastSafeReader::new();

    // 1. Walk `CInventoryItemCatalog` (`[inv_catalog_db]`: array at `+0x58`, count u16 at `+0x60`, stride `0x68`):
    //    `+0x00` = catalog item hash32, `+0x10` = `CItemInfo`/`CWeaponInfo` hash32!
    let mut cat_direct_ok = std::collections::HashSet::<u32>::new();
    let mut item_to_cat_addr = std::collections::HashMap::<u32, u64>::new();
    let mut cat_to_item = std::collections::HashMap::<u32, u32>::new();
    if rvas.inv_catalog_db != 0
        && let Some(cat_db) = reader.read::<u64>((base + rvas.inv_catalog_db) as usize)
        && cat_db > 0x10000
        && let (Some(cat_arr), Some(cat_cnt)) = (
            reader.read::<u64>((cat_db + 0x58) as usize),
            reader.read::<u16>((cat_db + 0x60) as usize),
        )
        && cat_arr > 0x10000
        && cat_cnt > 0
    {
        cat_to_item.reserve(usize::from(cat_cnt));
        for i in 0..u64::from(cat_cnt) {
            let entry = cat_arr + i * 0x68;
            let Some(cat_hash) = reader.read::<u32>(entry as usize) else {
                break;
            };
            let Some(item_info_hash) = reader.read::<u32>((entry + 0x10) as usize) else {
                break;
            };
            let flags18 = reader.read::<u8>((entry + 0x18) as usize).unwrap_or(1);
            if cat_hash != 0 {
                if (flags18 & 1) == 0 {
                    cat_direct_ok.insert(cat_hash);
                }
                item_to_cat_addr.entry(cat_hash).or_insert(entry);
            }
            if cat_hash != 0 && item_info_hash != 0 {
                cat_to_item.insert(cat_hash, item_info_hash);
                item_to_cat_addr.entry(item_info_hash).or_insert(entry);
            }
        }
    }
    let _ = (&cat_direct_ok, &item_to_cat_addr);

    // 2. Walk `CInventoryAwardDatabase` (`[inv_item_db]`: array at `+0x18`, count u16 at `+0x20`, stride `0x70`):
    //    `+0x00` = `award_hash32`, `+0x20` = `sub_records*` (stride `0x30`), `+0x28` = `u16 sub_count`,
    //    `+0x38` = `u16 cost_count`, `+0x58` = `u16 prereq_count`.
    //    Inside each `sub_record`: `+0x00` = `cat_item_hash32`, `+0x08` = `i32 qty`, `+0x0c` = `u32 cond_hash`.
    let mut award_db_count = 0usize;
    if let Some(db_ptr) = reader.read::<u64>((base + rvas.inv_item_db) as usize)
        && db_ptr > 0x10000
        && let (Some(arr_ptr), Some(count)) = (
            reader.read::<u64>((db_ptr + 0x18) as usize),
            reader.read::<u16>((db_ptr + 0x20) as usize),
        )
        && arr_ptr > 0x10000
        && count > 0
    {
        award_db_count = usize::from(count);
        for i in 0..u64::from(count) {
            let entry = arr_ptr + i * 0x70;
            let Some(award_hash) = reader.read::<u32>(entry as usize) else {
                break;
            };
            if award_hash == 0 {
                continue;
            }
            let sub_ptr = reader.read::<u64>((entry + 0x20) as usize).unwrap_or(0);
            let sub_cnt = reader.read::<u16>((entry + 0x28) as usize).unwrap_or(0);
            let cost_cnt = reader.read::<u16>((entry + 0x38) as usize).unwrap_or(0);
            let prereq_cnt = reader.read::<u16>((entry + 0x58) as usize).unwrap_or(0);
            if sub_ptr > 0x10000 && sub_cnt > 0 && sub_cnt <= 32 {
                for j in 0..u64::from(sub_cnt) {
                    let sub_addr = sub_ptr + j * 0x30;
                    let Some(sub_hash) = reader.read::<u32>(sub_addr as usize) else {
                        break;
                    };
                    if sub_hash == 0 {
                        continue;
                    }
                    let sub_qty = reader.read::<i32>((sub_addr + 0x08) as usize).unwrap_or(0);
                    let sub_cond = reader.read::<u32>((sub_addr + 0x0c) as usize).unwrap_or(0);
                    let score = (
                        u8::from(prereq_cnt != 0),
                        u8::from(cost_cnt != 0),
                        u8::from(sub_cond != 0),
                        u8::from(sub_qty <= 0),
                        sub_cnt,
                    );
                    let target_hash = cat_to_item.get(&sub_hash).copied().unwrap_or(sub_hash);
                    let replace = match map.get(&target_hash) {
                        None => true,
                        Some(&(_, prev_score)) => score < prev_score,
                    };
                    if replace {
                        map.insert(target_hash, (award_hash, score));
                    }
                }
            }
            // Low-priority fallback for direct hash match.
            map.entry(award_hash)
                .or_insert((award_hash, (1, 1, 1, 1, u16::MAX)));
        }
    }

    let out: std::collections::HashMap<u32, (u32, bool)> = map
        .into_iter()
        .map(|(k, (award, sc))| {
            let free_uncond = sc.0 == 0 && sc.1 == 0 && sc.2 == 0 && sc.3 == 0;
            (k, (award, free_uncond))
        })
        .collect();
    (award_db_count, cat_to_item.len(), out)
}

/// Pure `GH #126` Weapon Locker filter: rejects blank-icon `0.0`-damage placeholder firearms that
/// lack a `CInventoryItemCatalog` entry (`cat_ptr == 0`) so unplayable ghost entries stay out of the locker.
#[inline]
pub(crate) fn is_weapon_catalog_placeholder_firearm(
    is_firearm: bool,
    damage: Option<f32>,
    has_cat_entry: bool,
) -> bool {
    is_firearm && !has_cat_entry && damage.is_none_or(|d| !d.is_finite() || d <= 0.0)
}

/// 100% safe, read-only, page-cached walk of `g_ItemInfoTable` & `g_WeaponInfoTable`
/// cross-referenced against `CInventoryItemCatalog` (`inv_catalog_db`) + `CInventoryAwardDatabase` (`inv_item_db`)
/// and dynamically named via the title's live `.gxt2` localization table (`theText::GetByHash`)!
pub fn scan_live_weapon_catalog(base: u64, rvas: &RvaTable) -> Vec<WeaponCatalogEntry> {
    if base == 0 || !rvas.loaded || rvas.item_info_base == 0 {
        return Vec::new();
    }
    let (_award_cnt, _cat_cnt, award_map) = scan_inv_award_map(base, rvas);
    let mut reader = FastSafeReader::new();

    // Build direct catalog lookup (`cat_entry + 0x00`, `(cat_entry + 0x18 & 1) == 0`, matching `CLoadOutWeapon::AddToTx`!)
    // plus `hash32 -> cat_entry_ptr` so we can extract real UI weapon display names from `CInventoryItemCatalog`!
    let mut cat_direct_ok = std::collections::HashSet::<u32>::new();
    let mut hash_to_cat_ptr = std::collections::HashMap::<u32, u64>::new();
    if rvas.inv_catalog_db != 0
        && let Some(cat_db) = reader.read::<u64>((base + rvas.inv_catalog_db) as usize)
        && cat_db > 0x10000
        && let (Some(cat_arr), Some(cat_cnt)) = (
            reader.read::<u64>((cat_db + 0x58) as usize),
            reader.read::<u16>((cat_db + 0x60) as usize),
        )
        && cat_arr > 0x10000
        && cat_cnt > 0
    {
        for i in 0..u64::from(cat_cnt) {
            let entry = cat_arr + i * 0x68;
            let Some(cat_hash) = reader.read::<u32>(entry as usize) else {
                break;
            };
            let item_hash = reader.read::<u32>((entry + 0x10) as usize).unwrap_or(0);
            let flags18 = reader.read::<u8>((entry + 0x18) as usize).unwrap_or(1);
            if cat_hash != 0 {
                if (flags18 & 1) == 0 {
                    cat_direct_ok.insert(cat_hash);
                }
                hash_to_cat_ptr.entry(cat_hash).or_insert(entry);
            }
            if item_hash != 0 {
                hash_to_cat_ptr.entry(item_hash).or_insert(entry);
            }
        }
    }

    let Some(rel_base) = reader.read::<u64>((base + rvas.item_info_base) as usize) else {
        return Vec::new();
    };
    if rel_base < 0x10000 {
        return Vec::new();
    }

    struct RawWep {
        item_info: u64,
        wep_ptr: u64,
        cat_ptr: u64,
        hash32: u32,
        award_hash32: u32,
        ammo_hash32: u32,
        ammo_award_hash32: u32,
        ammo_types: u16,
        is_firearm: bool,
        in_inv_db: bool,
        free_award: bool,
        cat_direct_ok: bool,
        has_degradation: bool,
        group_hash: u32,
        wep_type: u32,
        wep_flags: Option<[u32; 9]>,
    }

    let mut seen = std::collections::HashSet::<u32>::with_capacity(256);
    let mut raw_weps = Vec::<RawWep>::with_capacity(160);

    // Walk `weapon_info_table` FIRST (checked directly by `CLoadOutWeapon::AddToTx`!), then `item_info_table`.
    for table_rva in [rvas.weapon_info_table, rvas.item_info_table] {
        if table_rva == 0 {
            continue;
        }
        let Some(tbl_ptr) = reader.read::<u64>((base + table_rva) as usize) else {
            continue;
        };
        if tbl_ptr < 0x10000 {
            continue;
        }
        let Some(count) = reader.read::<u32>((tbl_ptr + 0x14) as usize) else {
            continue;
        };
        let Some(offsets_ptr) = reader.read::<u64>((tbl_ptr + 0x18) as usize) else {
            continue;
        };
        if count == 0 || count > 32_768 || offsets_ptr < 0x10000 {
            continue;
        }

        for i in 0..count as u64 {
            let Some(off) = reader.read::<u32>((offsets_ptr + i * 4) as usize) else {
                break;
            };
            if off == 0 {
                continue;
            }
            let item_info = rel_base.wrapping_add(u64::from(off));
            if item_info < 0x10000 {
                continue;
            }
            let Some(hash32) = reader.read::<u32>((item_info + rvas.item_info_hash) as usize)
            else {
                continue;
            };
            if hash32 == 0 || !seen.insert(hash32) {
                continue;
            }
            let wep_ptr = reader
                .read::<u64>((item_info + rvas.item_info_wep_ptr) as usize)
                .unwrap_or(0);
            if wep_ptr < 0x10000 {
                continue;
            }
            let ammo_types = reader.read::<u16>((wep_ptr + 0x118) as usize).unwrap_or(0);
            let mut ammo_hash32 = 0u32;
            let mut is_firearm = false;
            let mut mode0_damage: Option<f32> = None;
            if (1..=32).contains(&ammo_types)
                && let Some(arr_ptr) = reader.read::<u64>((wep_ptr + 0x110) as usize)
                && arr_ptr > 0x10000
                && let Some(slot0) = reader.read::<u64>(arr_ptr as usize)
                && slot0 > 0x10000
            {
                if let Some(dmg_block) = reader.read::<u64>((slot0 + 0x10) as usize)
                    && dmg_block > 0x10000
                {
                    mode0_damage = reader.read::<f32>((dmg_block + 0x18) as usize);
                }
                if let Some(ammo_info) = reader.read::<u64>((slot0 + 0x30) as usize)
                    && ammo_info > 0x10000
                    && let Some(ah) = reader.read::<u32>((ammo_info + 0x20) as usize)
                    && ah != 0
                {
                    ammo_hash32 = ah;
                    is_firearm = true;
                }
            }
            let holder_off = if rvas.wep_holder_info_off != 0 {
                rvas.wep_holder_info_off
            } else {
                0x10
            };
            let sub = reader.read::<u64>((wep_ptr + holder_off) as usize).unwrap_or(0);
            let group_hash = if sub > 0x10000 && rvas.wep_data_group_off != 0 {
                reader
                    .read::<u32>((sub + rvas.wep_data_group_off) as usize)
                    .unwrap_or(0)
            } else {
                0
            };
            let wep_type = if sub > 0x10000 && rvas.wep_data_type_off != 0 {
                reader
                    .read::<u32>((sub + rvas.wep_data_type_off) as usize)
                    .unwrap_or(u32::MAX)
            } else {
                u32::MAX
            };
            let wep_flags = if sub > 0x10000 && rvas.wep_data_flags_off != 0 {
                reader.read::<[u32; 9]>((sub + rvas.wep_data_flags_off) as usize)
            } else {
                None
            };
            let has_degradation = reader.read::<u32>((wep_ptr + 0x18c) as usize).unwrap_or(0) != 0
                || (sub > 0x10000
                    && reader.read::<u32>((sub + 0x18c) as usize).unwrap_or(0) != 0);
            let cat_ptr = hash_to_cat_ptr.get(&hash32).copied().unwrap_or(0);
            if is_weapon_catalog_placeholder_firearm(is_firearm, mode0_damage, cat_ptr != 0) {
                continue;
            }
            if !is_firearm {
                let valid_dmg = sub > 0x10000
                    && matches!(reader.read::<u32>((sub + 0x28) as usize).unwrap_or(0), 1..=64);
                let in_wep_table_and_inv = table_rva == rvas.weapon_info_table
                    && (cat_direct_ok.contains(&hash32) || award_map.contains_key(&hash32));
                // `GH #126`: require a real catalog/inventory entry on generic `CarriedInHand` props
                // so uncataloged minigame props don't flood the Weapon Locker!
                let carried_in_hand = table_rva == rvas.weapon_info_table
                    && (cat_ptr != 0 || in_wep_table_and_inv)
                    && wep_flags.is_some_and(|f| (f[0] & 1) != 0);
                let known_named_weapon = crate::names::lookup_weapon(hash32).is_some();
                if !valid_dmg && !in_wep_table_and_inv && !carried_in_hand && !known_named_weapon {
                    continue;
                }
            }
            let (award_hash32, free_award) = award_map.get(&hash32).copied().unwrap_or((0, false));
            let ammo_award_hash32 = if ammo_hash32 != 0 {
                award_map.get(&ammo_hash32).map(|&(a, _)| a).unwrap_or(0)
            } else {
                0
            };
            let direct_ok = cat_direct_ok.contains(&hash32);
            let in_inv_db = direct_ok || award_hash32 != 0;
            raw_weps.push(RawWep {
                item_info,
                wep_ptr,
                cat_ptr,
                hash32,
                award_hash32,
                ammo_hash32,
                ammo_award_hash32,
                ammo_types,
                is_firearm,
                in_inv_db,
                free_award,
                cat_direct_ok: direct_ok,
                has_degradation,
                group_hash,
                wep_type,
                wep_flags,
            });
            if raw_weps.len() >= 2048 {
                break;
            }
        }
        if raw_weps.len() >= 2048 {
            break;
        }
    }

    // Dynamically resolve real weapon display names via live `theText::GetByHash`!
    let mut text_map = std::collections::HashMap::<u32, String>::new();
    let mut cat_offs: Vec<(usize, usize, usize)> = Vec::new();
    let mut item_offs: Vec<(usize, usize, usize)> = Vec::new();
    let mut wep_offs: Vec<(usize, usize, usize)> = Vec::new();
    if rvas.fn_get_text_by_hash != 0 && super::hook::is_installed() && !raw_weps.is_empty() {
        let cat_ptrs: Vec<u64> = raw_weps
            .iter()
            .filter(|w| w.cat_ptr > 0x10000)
            .take(16)
            .map(|w| w.cat_ptr)
            .collect();
        let item_ptrs: Vec<u64> = raw_weps.iter().take(16).map(|w| w.item_info).collect();
        let wep_ptrs: Vec<u64> = raw_weps.iter().take(16).map(|w| w.wep_ptr).collect();
        cat_offs = calibrate_struct_text_offsets(&mut reader, &cat_ptrs, 0x68);
        item_offs = calibrate_struct_text_offsets(&mut reader, &item_ptrs, 0xa0);
        wep_offs = calibrate_struct_text_offsets(&mut reader, &wep_ptrs, 0xa0);

        let mut batch_hashes: Vec<u32> = Vec::with_capacity(raw_weps.len() * 6);
        for w in &raw_weps {
            if is_plausible_text_hash(w.hash32) {
                batch_hashes.push(w.hash32);
            }
            if w.cat_ptr > 0x10000 {
                for &(off, _, _) in &cat_offs {
                    if let Some(h) = reader.read::<u32>((w.cat_ptr + off as u64) as usize)
                        && is_plausible_text_hash(h)
                    {
                        batch_hashes.push(h);
                    }
                }
            }
            for &(off, _, _) in &item_offs {
                if let Some(h) = reader.read::<u32>((w.item_info + off as u64) as usize)
                    && is_plausible_text_hash(h)
                {
                    batch_hashes.push(h);
                }
            }
            for &(off, _, _) in &wep_offs {
                if let Some(h) = reader.read::<u32>((w.wep_ptr + off as u64) as usize)
                    && is_plausible_text_hash(h)
                {
                    batch_hashes.push(h);
                }
            }
        }
        text_map = super::hook::resolve_text_hashes_blocking(&batch_hashes);
    }

    let mut named_count = 0usize;
    let mut out = Vec::<WeaponCatalogEntry>::with_capacity(raw_weps.len());
    for w in raw_weps {
        let mut live_name: Option<String> = None;
        if w.cat_ptr > 0x10000 {
            for &(off, _, _) in &cat_offs {
                if let Some(h) = reader.read::<u32>((w.cat_ptr + off as u64) as usize)
                    && let Some(s) = text_map.get(&h)
                {
                    live_name = Some(s.clone());
                    break;
                }
            }
        }
        if live_name.is_none() {
            for &(off, _, _) in &item_offs {
                if let Some(h) = reader.read::<u32>((w.item_info + off as u64) as usize)
                    && let Some(s) = text_map.get(&h)
                {
                    live_name = Some(s.clone());
                    break;
                }
            }
        }
        if live_name.is_none() {
            for &(off, _, _) in &wep_offs {
                if let Some(h) = reader.read::<u32>((w.wep_ptr + off as u64) as usize)
                    && let Some(s) = text_map.get(&h)
                {
                    live_name = Some(s.clone());
                    break;
                }
            }
        }
        if live_name.is_none() {
            live_name = text_map.get(&w.hash32).cloned();
        }

        let db_name = crate::names::lookup_weapon(w.hash32);
        let (name, has_display_name) = if let Some(real) = live_name {
            named_count += 1;
            (real, true)
        } else if let Some(db) = db_name.clone() {
            named_count += 1;
            (db, true)
        } else if let Some(inline) = try_read_inline_weapon_name(&mut reader, w.item_info)
            .or_else(|| try_read_inline_weapon_name(&mut reader, w.wep_ptr))
        {
            named_count += 1;
            (inline, true)
        } else {
            let kind = match (w.cat_direct_ok, w.free_award, w.in_inv_db, w.is_firearm) {
                (true, _, _, true) => "Gun [Wheel]",
                (true, _, _, false) => "Weapon [Wheel]",
                (false, true, _, true) => "Gun [Free]",
                (false, true, _, false) => "Weapon [Free]",
                (false, false, true, true) => "Gun [Inv]",
                (false, false, true, false) => "Weapon [Inv]",
                (false, false, false, true) => "Firearm",
                (false, false, false, false) => "Weapon",
            };
            (format!("{kind} #{:02} [0x{:08X}]", out.len() + 1, w.hash32), false)
        };
        let model_name = db_name
            .filter(|d| !d.eq_ignore_ascii_case(&name))
            .unwrap_or_default();
        let category = classify_weapon_from_engine(
            rvas,
            w.group_hash,
            w.wep_type,
            w.wep_flags.as_ref(),
            &name,
            w.is_firearm,
        )
        .to_owned();
        out.push(WeaponCatalogEntry {
            name,
            model_name,
            category,
            has_display_name,
            hash32: w.hash32,
            award_hash32: w.award_hash32,
            ammo_hash32: w.ammo_hash32,
            ammo_award_hash32: w.ammo_award_hash32,
            ammo_types: w.ammo_types,
            is_firearm: w.is_firearm,
            in_inv_db: w.in_inv_db,
            free_award: w.free_award,
            cat_direct_ok: w.cat_direct_ok,
            has_degradation: w.has_degradation,
        });
    }

    let fmt_offs = |v: &[(usize, usize, usize)]| -> String {
        v.iter()
            .map(|&(o, h, u)| format!("+0x{o:x}({h}h/{u}u)"))
            .collect::<Vec<_>>()
            .join(",")
    };
    append_name_scan_diag(&format!(
        "wep_named={named_count}/{} cat_offs=[{}] item_offs=[{}] wep_offs=[{}]",
        out.len(),
        fmt_offs(&cat_offs),
        fmt_offs(&item_offs),
        fmt_offs(&wep_offs)
    ));

    // Prioritize directly grantable `CInventoryItemCatalog` named firearms FIRST, then unnamed hex at bottom!
    out.sort_by(|a, b| {
        b.cat_direct_ok
            .cmp(&a.cat_direct_ok)
            .then_with(|| b.has_display_name.cmp(&a.has_display_name))
            .then_with(|| b.is_firearm.cmp(&a.is_firearm))
            .then_with(|| b.free_award.cmp(&a.free_award))
            .then_with(|| b.in_inv_db.cmp(&a.in_inv_db))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.hash32.cmp(&b.hash32))
    });
    out
}

/// 100% safe, read-only walk of the local player ped's real `MetaPed` outfit table in
/// `g_MetaPedOutfitStore` (`meta_ped_outfit_store`, verified in the configured RVA & the configured RVA).
/// Looks up the first valid `outfit_hash` in `g_MetaPedOutfitStore` for any ped's `metaped_key`
/// (`[CPedModelInfo + 0x21c]`), ensuring newly spawned MetaPed NPCs/bodyguards always receive
/// a real drawable outfit instead of spawning invisible!
pub fn first_metaped_outfit_for_key(base: u64, rvas: &RvaTable, metaped_key: u32) -> Option<u32> {
    if base == 0 || !rvas.loaded || rvas.meta_ped_outfit_store == 0 || metaped_key == 0 {
        return None;
    }
    let mut reader = FastSafeReader::new();
    let store = reader.read::<u64>((base + rvas.meta_ped_outfit_store) as usize)?;
    if store < 0x10000 {
        return None;
    }
    let cap = reader.read::<u32>(store as usize)?;
    let buckets = reader.read::<u64>((store + 0x08) as usize)?;
    if cap == 0 || !cap.is_power_of_two() || cap > 65_536 || buckets < 0x10000 {
        return None;
    }
    let mask = cap - 1;
    let mut idx = metaped_key & mask;
    let mut bucket_addr = None;
    for _ in 0..cap.min(4096) {
        let b = buckets + u64::from(idx) * 0x18;
        let k = reader.read::<u32>(b as usize)?;
        if k == 0 {
            break;
        }
        if k == metaped_key {
            bucket_addr = Some(b);
            break;
        }
        idx = (idx + 1) & mask;
    }
    let b = bucket_addr?;
    let count = reader.read::<u32>((b + 0x0c) as usize)?;
    let arr = reader.read::<u64>((b + 0x10) as usize)?;
    if count == 0 || arr < 0x10000 {
        return None;
    }
    let mut fallback: Option<u32> = None;
    for k in 0..count.min(128) {
        let entry = arr + u64::from(k) * 0x20;
        let Some(oh) = reader.read::<u32>(entry as usize) else {
            break;
        };
        if oh == 0 {
            continue;
        }
        let selectable = reader.read::<u8>((entry + 0x18) as usize).unwrap_or(0) != 0;
        if selectable {
            return Some(oh);
        }
        if fallback.is_none() {
            fallback = Some(oh);
        }
    }
    fallback
}

/// Fast, main-thread-safe `FastSafeReader` lookup of one live player outfit hash by deterministic
/// `seed` directly from `g_MetaPedOutfitStore` (ZERO text-resolution blocking, `< 0.05 ms`).
pub fn pick_live_player_outfit_hash_by_seed(
    base: u64,
    rvas: &RvaTable,
    seed: u32,
) -> Option<u32> {
    if base == 0 || !rvas.loaded || rvas.local_player_ped == 0 || rvas.meta_ped_outfit_store == 0 {
        return None;
    }
    let mut reader = FastSafeReader::new();
    let ped = reader.read::<u64>((base + rvas.local_player_ped) as usize)?;
    if ped < 0x10000 {
        return None;
    }
    let model_info = reader.read::<u64>((ped + 0x20) as usize)?;
    if model_info < 0x10000 {
        return None;
    }
    let metaped_key = reader.read::<u32>((model_info + 0x21c) as usize)?;
    if metaped_key == 0 {
        return None;
    }
    let store = reader.read::<u64>((base + rvas.meta_ped_outfit_store) as usize)?;
    if store < 0x10000 {
        return None;
    }
    let cap = reader.read::<u32>(store as usize)?;
    let buckets = reader.read::<u64>((store + 0x08) as usize)?;
    if cap == 0 || !cap.is_power_of_two() || cap > 65_536 || buckets < 0x10000 {
        return None;
    }
    let mask = cap - 1;
    let mut idx = metaped_key & mask;
    let mut bucket_addr = None;
    for _ in 0..cap.min(4096) {
        let b = buckets + u64::from(idx) * 0x18;
        let k = reader.read::<u32>(b as usize)?;
        if k == 0 {
            break;
        }
        if k == metaped_key {
            bucket_addr = Some(b);
            break;
        }
        idx = (idx + 1) & mask;
    }
    let b = bucket_addr?;
    let count = reader.read::<u32>((b + 0x0c) as usize)?.min(4096);
    let arr = reader.read::<u64>((b + 0x10) as usize)?;
    if count == 0 || arr < 0x10000 {
        return None;
    }
    let start = seed % count;
    for step in 0..count.min(32) {
        let k = (start + step) % count;
        let entry = arr + u64::from(k) * 0x20;
        if let Some(oh) = reader.read::<u32>(entry as usize)
            && oh != 0
        {
            return Some(oh);
        }
    }
    None
}

pub fn find_nearest_object_in_pool_by_hash(
    base: u64,
    rvas: &RvaTable,
    target: [f32; 3],
    max_dist: f32,
    exclude: &[u64],
    required_hash64: u64,
) -> Option<u64> {
    if base == 0 || !rvas.loaded || rvas.object_pool == 0 {
        return None;
    }
    let mut reader = FastSafeReader::new();
    let pool = reader.read::<u64>((base + rvas.object_pool) as usize)?;
    if pool < 0x10000 {
        return None;
    }
    let storage = reader.read::<u64>((pool + rvas.pool_storage) as usize)?;
    let elem_size = reader.read::<u32>((pool + rvas.pool_elem_size) as usize)?;
    let max_count = reader.read::<u32>((pool + rvas.pool_max_count) as usize)?;
    let flags_ptr = reader.read::<u64>((pool + rvas.pool_flags) as usize)?;
    let valid_mask = reader.read::<u32>((pool + 0x30) as usize).unwrap_or(0);
    if storage < 0x10000
        || flags_ptr < 0x10000
        || !(64..=8192).contains(&elem_size)
        || max_count == 0
        || max_count > 32_768
    {
        return None;
    }

    let mut best: Option<(f32, u64)> = None;
    let max_d2 = max_dist * max_dist;
    for i in 0..max_count as u64 {
        let Some(fl) = reader.read::<u32>((flags_ptr + i * 4) as usize) else {
            break;
        };
        // Verified `fwBasePool` slot validity (`andn r10d, fl, [pool+0x30]; jne invalid`):
        // a live slot has every bit of `valid_mask` set!
        if valid_mask != 0 {
            if (fl & valid_mask) != valid_mask {
                continue;
            }
        } else if fl == 0 {
            continue;
        }
        let ent = storage + i * u64::from(elem_size);
        if exclude.contains(&ent) {
            continue;
        }
        let Some(vtable) = reader.read::<u64>(ent as usize) else {
            continue;
        };
        if vtable < 0x10000 {
            continue;
        }
        if required_hash64 != 0 {
            let Some(mi) = reader.read::<u64>((ent + 0x20) as usize) else {
                continue;
            };
            if mi < 0x10000 || reader.read::<u64>((mi + 0x60) as usize) != Some(required_hash64) {
                continue;
            }
        }
        let Some(raw_pos) = reader.read::<[u32; 4]>((ent + rvas.ped_pos_packed) as usize) else {
            continue;
        };
        let pos = unpack_sector_pos(raw_pos);
        if !pos.iter().all(|v| v.is_finite() && v.abs() < 80_000.0) {
            continue;
        }
        let dx = pos[0] - target[0];
        let dy = pos[1] - target[1];
        let dz = pos[2] - target[2];
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 <= max_d2 && best.is_none_or(|(bd2, _)| d2 < bd2) {
            best = Some((d2, ent));
        }
    }
    best.map(|(_, ptr)| ptr)
}

/// Collects all existing live `CObject*` pointers matching `required_hash64` within `max_dist`
/// of `target` so Spooner prop spawning never mistakes a pre-existing world prop for a newly
/// created one.
pub fn collect_objects_in_pool_by_hash(
    base: u64,
    rvas: &RvaTable,
    target: [f32; 3],
    max_dist: f32,
    required_hash64: u64,
) -> Vec<u64> {
    let mut out = Vec::new();
    if base == 0 || !rvas.loaded || rvas.object_pool == 0 {
        return out;
    }
    let mut reader = FastSafeReader::new();
    let Some(pool) = reader.read::<u64>((base + rvas.object_pool) as usize) else {
        return out;
    };
    if pool < 0x10000 {
        return out;
    }
    let (Some(storage), Some(elem_size), Some(max_count), Some(flags_ptr)) = (
        reader.read::<u64>((pool + rvas.pool_storage) as usize),
        reader.read::<u32>((pool + rvas.pool_elem_size) as usize),
        reader.read::<u32>((pool + rvas.pool_max_count) as usize),
        reader.read::<u64>((pool + rvas.pool_flags) as usize),
    ) else {
        return out;
    };
    let valid_mask = reader.read::<u32>((pool + 0x30) as usize).unwrap_or(0);
    if storage < 0x10000
        || flags_ptr < 0x10000
        || !(64..=8192).contains(&elem_size)
        || max_count == 0
        || max_count > 32_768
    {
        return out;
    }
    let max_d2 = max_dist * max_dist;
    for i in 0..max_count as u64 {
        let Some(fl) = reader.read::<u32>((flags_ptr + i * 4) as usize) else {
            break;
        };
        if valid_mask != 0 {
            if (fl & valid_mask) != valid_mask {
                continue;
            }
        } else if fl == 0 {
            continue;
        }
        let ent = storage + i * u64::from(elem_size);
        if required_hash64 != 0 {
            let Some(mi) = reader.read::<u64>((ent + 0x20) as usize) else {
                continue;
            };
            if mi < 0x10000 || reader.read::<u64>((mi + 0x60) as usize) != Some(required_hash64) {
                continue;
            }
        }
        let Some(raw_pos) = reader.read::<[u32; 4]>((ent + rvas.ped_pos_packed) as usize) else {
            continue;
        };
        let pos = unpack_sector_pos(raw_pos);
        if !pos.iter().all(|v| v.is_finite() && v.abs() < 80_000.0) {
            continue;
        }
        let dx = pos[0] - target[0];
        let dy = pos[1] - target[1];
        let dz = pos[2] - target[2];
        if dx * dx + dy * dy + dz * dz <= max_d2 {
            out.push(ent);
        }
    }
    out
}

/// Safely writes the global world gravity scale (`1.0` = normal, `0.25` = Moon Gravity).
pub fn direct_set_world_gravity(base: u64, rvas: &RvaTable, scale: f32) -> Result<(), &'static str> {
    if base == 0 {
        return Err("Offline preview mode");
    }
    if !rvas.loaded || rvas.world_gravity_scale == 0 {
        return Err("world_gravity_scale RVA missing in rvas.json");
    }
    let v = scale.clamp(0.02, 3.0);
    if safe_write::<f32>((base + rvas.world_gravity_scale) as usize, v) {
        Ok(())
    } else {
        Err("World gravity global not writable")
    }
}

/// Lowercase Jenkins one-at-a-time 32-bit hash for matching labels, outfit IDs & model names.
pub fn joaat32_lower(s: &str) -> u32 {
    let mut h = 0u32;
    for b in s.bytes() {
        let c = if b.is_ascii_uppercase() { b + 32 } else { b };
        h = h.wrapping_add(u32::from(c));
        h = h.wrapping_add(h.wrapping_shl(10));
        h ^= h.wrapping_shr(6);
    }
    h = h.wrapping_add(h.wrapping_shl(3));
    h ^= h.wrapping_shr(11);
    h = h.wrapping_add(h.wrapping_shl(15));
    h
}

/// Safely walks `g_Weather` (`+0x00 u32 count`, `+weather_types_ptr_off u64 array`, stride `0x38`,
/// entry `+0x00 = u32 name_hash32`) to dynamically discover ALL live engine weather slots and
/// match real human-readable names via live localization + standard meteorological vocabulary.
pub fn scan_live_weather_catalog(base: u64, rvas: &RvaTable) -> Vec<WeatherCatalogEntry> {
    if base == 0 || !rvas.loaded || rvas.weather_struct == 0 || rvas.weather_types_ptr_off == 0 {
        return Vec::new();
    }
    let mut reader = FastSafeReader::new();
    let wb = base + rvas.weather_struct;
    let Some(count) = reader.read::<u32>(wb as usize) else {
        return Vec::new();
    };
    let Some(arr_ptr) = reader.read::<u64>((wb + rvas.weather_types_ptr_off) as usize) else {
        return Vec::new();
    };
    if count == 0 || count > 512 || arr_ptr < 0x10000 {
        return Vec::new();
    }
    const VOCAB: &[(&str, &str)] = &[
        ("EXTRASUNNY", "Extra Sunny"),
        ("CLEAR", "Clear"),
        ("SUNNY", "Sunny"),
        ("CLOUDS", "Clouds"),
        ("CLOUDY", "Cloudy"),
        ("PARTLYCLOUDY", "Partly Cloudy"),
        ("PARTLY_CLOUDY", "Partly Cloudy"),
        ("MOSTLYCLOUDY", "Mostly Cloudy"),
        ("MOSTLY_CLOUDY", "Mostly Cloudy"),
        ("LIGHTCLOUDS", "Light Clouds"),
        ("HEAVYCLOUDS", "Heavy Clouds"),
        ("SMOG", "Smog"),
        ("FOGGY", "Foggy"),
        ("FOG", "Fog"),
        ("MISTY", "Misty"),
        ("MIST", "Mist"),
        ("HAZE", "Haze"),
        ("HAZY", "Hazy"),
        ("OVERCAST", "Overcast"),
        ("OVERCASTDARK", "Overcast Dark"),
        ("CLEARING", "Clearing"),
        ("DRIZZLE", "Drizzle"),
        ("LIGHTRAIN", "Light Rain"),
        ("LIGHT_RAIN", "Light Rain"),
        ("RAIN", "Rain"),
        ("RAINY", "Rainy"),
        ("HEAVYRAIN", "Heavy Rain"),
        ("HEAVY_RAIN", "Heavy Rain"),
        ("SHOWER", "Shower"),
        ("SHOWERS", "Showers"),
        ("THUNDER", "Thunder"),
        ("THUNDERSTORM", "Thunderstorm"),
        ("STORM", "Storm"),
        ("STORMY", "Stormy"),
        ("TROPICALSTORM", "Tropical Storm"),
        ("TROPICAL_STORM", "Tropical Storm"),
        ("HURRICANE", "Hurricane"),
        ("SQUALL", "Squall"),
        ("MONSOON", "Monsoon"),
        ("SANDSTORM", "Sandstorm"),
        ("HEATWAVE", "Heatwave"),
        ("HIGHPRESSURE", "High Pressure"),
        ("LOWPRESSURE", "Low Pressure"),
        ("WINDY", "Windy"),
        ("SUNNYWINDY", "Sunny & Windy"),
        ("BREEZY", "Breezy"),
        ("HUMID", "Humid"),
        ("DRY", "Dry"),
        ("NEUTRAL", "Neutral"),
        ("SNOW", "Snow"),
        ("SNOWLIGHT", "Snowlight"),
        ("LIGHTSNOW", "Light Snow"),
        ("BLIZZARD", "Blizzard"),
        ("XMAS", "Xmas"),
        ("HALLOWEEN", "Halloween"),
        ("SLEET", "Sleet"),
        ("HAIL", "Hail"),
        ("GROUNDBLIZZARD", "Ground Blizzard"),
        ("WHITEOUT", "Whiteout"),
        ("UNDERWATER", "Underwater"),
        ("UNDERWATERDEEP", "Underwater Deep"),
        ("SUNSET", "Sunset"),
        ("SUNRISE", "Sunrise"),
        ("DUSK", "Dusk"),
        ("DAWN", "Dawn"),
        ("SMOKE", "Smoke"),
        ("ASH", "Ash"),
        ("CLEAR_SKY", "Clear Sky"),
        ("EXTRA_SUNNY", "Extra Sunny"),
        ("SUNNY_CLEAR", "Sunny Clear"),
        ("BRIGHT", "Bright"),
        ("FAIR", "Fair"),
        ("WARM", "Warm"),
        ("HOT", "Hot"),
        ("MILD", "Mild"),
        ("COOL", "Cool"),
        ("COLD", "Cold"),
        ("TROPICAL", "Tropical"),
        ("COASTAL", "Coastal"),
        ("OCEAN", "Ocean"),
        ("BEACH", "Beach"),
        ("SWAMP", "Swamp"),
        ("MARSH", "Marsh"),
        ("BAYOU", "Bayou"),
        ("CITY", "City"),
        ("URBAN", "Urban"),
        ("MORNING", "Morning"),
        ("AFTERNOON", "Afternoon"),
        ("EVENING", "Evening"),
        ("NIGHT", "Night"),
        ("MIDNIGHT", "Midnight"),
        ("TWILIGHT", "Twilight"),
        ("GOLDEN", "Golden Hour"),
        ("GOLDENHOUR", "Golden Hour"),
        ("SUNSHINE", "Sunshine"),
        ("DOWNPOUR", "Downpour"),
        ("DELUGE", "Deluge"),
        ("SPRINKLE", "Sprinkle"),
        ("GALE", "Gale"),
        ("CYCLONE", "Cyclone"),
        ("TYPHOON", "Typhoon"),
        ("TORNADO", "Tornado"),
        ("WATERSPOUT", "Waterspout"),
        ("SCATTERED", "Scattered Clouds"),
        ("BROKEN", "Broken Clouds"),
        ("CUMULUS", "Cumulus"),
        ("CIRRUS", "Cirrus"),
        ("STRATUS", "Stratus"),
        ("NIMBUS", "Nimbus"),
        ("CLEAR_NIGHT", "Clear Night"),
        ("CLOUDY_NIGHT", "Cloudy Night"),
        ("RAINY_NIGHT", "Rainy Night"),
        ("FOGGY_NIGHT", "Foggy Night"),
        ("STORMY_NIGHT", "Stormy Night"),
        ("HEAT_HAZE", "Heat Haze"),
        ("SMOGGY", "Smoggy"),
        ("DUST", "Dust"),
        ("DUSTSTORM", "Dust Storm"),
        ("INTERIOR", "Interior"),
        ("CUTSCENE", "Cutscene"),
        ("CINEMATIC", "Cinematic"),
        ("TRANSITION", "Transition"),
        ("DEFAULT", "Default"),
        ("DEBUG", "Debug"),
    ];
    let mut vocab_map = std::collections::HashMap::<u32, (&'static str, &'static str)>::with_capacity(
        VOCAB.len(),
    );
    for &(key, label) in VOCAB {
        vocab_map.insert(joaat32_lower(key), (key, label));
    }

    let mut hashes = Vec::with_capacity(count as usize);
    for i in 0..count as u64 {
        let entry = arr_ptr + i * 0x38;
        let h = reader.read::<u32>(entry as usize).unwrap_or(0);
        hashes.push(h);
    }
    let resolved_text = super::hook::resolve_text_hashes_blocking(&hashes);

    let mut out = Vec::with_capacity(count as usize);
    for (idx, h) in hashes.into_iter().enumerate() {
        let (name, short_name) = if let Some(&(key, label)) = vocab_map.get(&h) {
            (label.to_owned(), key.to_owned())
        } else if let Some(txt) = resolved_text.get(&h) {
            let clean = title_case_vehicle_name(txt);
            (clean, format!("W{idx}"))
        } else {
            (format!("Weather #{idx}"), format!("W{idx}"))
        };
        out.push(WeatherCatalogEntry {
            id: idx as i32,
            name,
            short_name,
        });
    }
    out
}

/// Safely reads the live rendered 3D camera `Mat34V` (`[right, forward, up, world_pos]`)
/// from `base + rvas.cam_mat_base` (`+0x00` right, `+0x10` fwd, `+0x20` up, `+0x30` sector-packed pos).
pub fn read_camera_mat34(
    base: u64,
    rvas: &RvaTable,
) -> Option<([f32; 3], [f32; 3], [f32; 3], [f32; 3])> {
    if base == 0 || !rvas.loaded || rvas.cam_mat_base == 0 {
        return None;
    }
    let addr = (base + rvas.cam_mat_base) as usize;
    let r = safe_read::<[f32; 4]>(addr)?;
    let f = safe_read::<[f32; 4]>(addr + 0x10)?;
    let u = safe_read::<[f32; 4]>(addr + 0x20)?;
    let p_raw = safe_read::<[u32; 4]>(addr + 0x30)?;
    let pos = unpack_sector_pos(p_raw);
    let flen = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt();
    if !(0.5..=1.5).contains(&flen)
        || !pos.iter().all(|v| v.is_finite() && v.abs() < 80_000.0)
        || !r[..3].iter().all(|v| v.is_finite())
        || !u[..3].iter().all(|v| v.is_finite())
    {
        return None;
    }
    Some((
        [r[0], r[1], r[2]],
        [f[0] / flen, f[1] / flen, f[2] / flen],
        [u[0], u[1], u[2]],
        pos,
    ))
}

/// O(1) live-slot check verifying `ent` is still an active, non-freed entity inside `pool_rva`.
/// Uses a zero-alloc stack `FastSafeReader` to minimize `VirtualQuery` syscalls in hot loops!
pub fn is_entity_live_in_pool(base: u64, rvas: &RvaTable, pool_rva: u64, ent: u64) -> bool {
    if base == 0 || !rvas.loaded || pool_rva == 0 || ent < 0x10000 {
        return false;
    }
    let mut reader = FastSafeReader::new();
    let Some(pool) = reader.read::<u64>((base + pool_rva) as usize) else {
        return false;
    };
    if pool < 0x10000 {
        return false;
    }
    let (Some(storage), Some(elem_size), Some(max_count), Some(flags_ptr)) = (
        reader.read::<u64>((pool + rvas.pool_storage) as usize),
        reader.read::<u32>((pool + rvas.pool_elem_size) as usize),
        reader.read::<u32>((pool + rvas.pool_max_count) as usize),
        reader.read::<u64>((pool + rvas.pool_flags) as usize),
    ) else {
        return false;
    };
    let elem = u64::from(elem_size);
    if storage < 0x10000
        || flags_ptr < 0x10000
        || !(64..=32_768).contains(&elem_size)
        || max_count == 0
        || max_count > 32_768
        || ent < storage
    {
        return false;
    }
    let off = ent - storage;
    if off % elem != 0 {
        return false;
    }
    let idx = off / elem;
    if idx >= u64::from(max_count) {
        return false;
    }
    let valid_mask = reader.read::<u32>((pool + 0x30) as usize).unwrap_or(0);
    let Some(fl) = reader.read::<u32>((flags_ptr + idx * 4) as usize) else {
        return false;
    };
    let slot_live = if valid_mask != 0 {
        (fl & valid_mask) == valid_mask
    } else {
        fl != 0
    };
    if !slot_live {
        return false;
    }
    reader.read::<u64>(ent as usize).is_some_and(|vt| {
        vt > 0x10000
            && vt < 0x0000_8000_0000_0000
            && reader
                .read::<u64>((vt + 8) as usize)
                .is_some_and(|fn_ptr| fn_ptr > 0x10000 && fn_ptr < 0x0000_8000_0000_0000)
    })
}

/// Universal safe read-only pool query returning active `(dist_m, entity_ptr)` sorted nearest-first.
/// Works identically across `vehicle_pool`, `ped_pool`, and `object_pool`.
pub fn find_nearby_entities_in_pool(
    base: u64,
    rvas: &RvaTable,
    pool_rva: u64,
    center: [f32; 3],
    max_dist: f32,
    exclude: &[u64],
    limit: usize,
) -> Vec<(f32, u64)> {
    find_nearby_entities_in_pool_inner(base, rvas, pool_rva, center, max_dist, exclude, limit, None)
}

/// Incremental round-robin budgeted pool query scanning at most `max_slots` pool slots per call
/// (`< 0.5 ms` even on a cold 64 KiB page epoch!). Ideal for continuous background trainer loops.
#[allow(clippy::too_many_arguments)]
pub fn find_nearby_entities_in_pool_budgeted(
    base: u64,
    rvas: &RvaTable,
    pool_rva: u64,
    center: [f32; 3],
    max_dist: f32,
    exclude: &[u64],
    limit: usize,
    cursor: &std::sync::atomic::AtomicU32,
    max_slots: u32,
) -> Vec<(f32, u64)> {
    find_nearby_entities_in_pool_inner(
        base,
        rvas,
        pool_rva,
        center,
        max_dist,
        exclude,
        limit,
        Some((cursor, max_slots)),
    )
}

#[allow(clippy::too_many_arguments)]
fn find_nearby_entities_in_pool_inner(
    base: u64,
    rvas: &RvaTable,
    pool_rva: u64,
    center: [f32; 3],
    max_dist: f32,
    exclude: &[u64],
    limit: usize,
    budget: Option<(&std::sync::atomic::AtomicU32, u32)>,
) -> Vec<(f32, u64)> {
    if base == 0 || !rvas.loaded || pool_rva == 0 || limit == 0 {
        return Vec::new();
    }
    let mut reader = FastSafeReader::new();
    let Some(pool) = reader.read::<u64>((base + pool_rva) as usize) else {
        return Vec::new();
    };
    if pool < 0x10000 {
        return Vec::new();
    }
    let (Some(storage), Some(elem_size), Some(max_count), Some(flags_ptr)) = (
        reader.read::<u64>((pool + rvas.pool_storage) as usize),
        reader.read::<u32>((pool + rvas.pool_elem_size) as usize),
        reader.read::<u32>((pool + rvas.pool_max_count) as usize),
        reader.read::<u64>((pool + rvas.pool_flags) as usize),
    ) else {
        return Vec::new();
    };
    let valid_mask = reader.read::<u32>((pool + 0x30) as usize).unwrap_or(0);
    if storage < 0x10000
        || flags_ptr < 0x10000
        || !(64..=32_768).contains(&elem_size)
        || max_count == 0
        || max_count > 32_768
    {
        return Vec::new();
    }
    let (start_i, step_cnt) = if let Some((cursor, max_slots)) = budget {
        let s = cursor.load(std::sync::atomic::Ordering::Relaxed) % max_count;
        let n = max_slots.clamp(1, max_count);
        (s, n)
    } else {
        (0u32, max_count)
    };
    let early_cap = if budget.is_some() {
        limit.saturating_add(2)
    } else {
        usize::MAX
    };
    let max_d2 = max_dist * max_dist;
    let mut hits = Vec::<(f32, u64)>::new();
    let mut scanned = 0u32;
    for step in 0..step_cnt {
        scanned = step + 1;
        let i = u64::from((start_i + step) % max_count);
        let Some(fl) = reader.read::<u32>((flags_ptr + i * 4) as usize) else {
            break;
        };
        if valid_mask != 0 {
            if (fl & valid_mask) != valid_mask {
                continue;
            }
        } else if fl == 0 {
            continue;
        }
        let ent = storage + i * u64::from(elem_size);
        if exclude.contains(&ent) {
            continue;
        }
        let Some(vtable) = reader.read::<u64>(ent as usize) else {
            continue;
        };
        if vtable < 0x10000 {
            continue;
        }
        let Some(raw_pos) = reader.read::<[u32; 4]>((ent + rvas.ped_pos_packed) as usize) else {
            continue;
        };
        let pos = unpack_sector_pos(raw_pos);
        if !pos.iter().all(|v| v.is_finite() && v.abs() < 80_000.0) {
            continue;
        }
        let dx = pos[0] - center[0];
        let dy = pos[1] - center[1];
        let dz = pos[2] - center[2];
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 <= max_d2 {
            hits.push((d2.sqrt(), ent));
            if hits.len() >= early_cap {
                break;
            }
        }
    }
    if let Some((cursor, _)) = budget {
        let advance = scanned.max(1);
        cursor.store(
            (start_i.wrapping_add(advance)) % max_count,
            std::sync::atomic::Ordering::Relaxed,
        );
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    hits.truncate(limit);
    hits
}

static PROBE_Z_CUR_V: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

static PROBE_Z_CUR_P: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

static PROBE_Z_CUR_O: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Probes nearby streamed vehicles/peds/objects within 120m of `(x, y)` for a valid ground Z
/// using bounded rolling pool slices (`<= 128` slots/pool, early-exit when a `< 25m` hit is found!).
pub fn probe_ground_z_near_xy_opt(
    base: u64,
    rvas: &RvaTable,
    x: f32,
    y: f32,
    ref_z: f32,
) -> Option<f32> {
    if base == 0 || !rvas.loaded {
        return None;
    }
    let mut best_d2 = 120.0f32 * 120.0;
    let mut best_z = None;
    for (pool_rva, cursor) in [
        (rvas.vehicle_pool, &PROBE_Z_CUR_V),
        (rvas.ped_pool, &PROBE_Z_CUR_P),
        (rvas.object_pool, &PROBE_Z_CUR_O),
    ] {
        for &(_d, ent) in &find_nearby_entities_in_pool_budgeted(
            base,
            rvas,
            pool_rva,
            [x, y, ref_z],
            250.0,
            &[],
            6,
            cursor,
            128,
        ) {
            if let Some(raw) = safe_read::<[u32; 4]>((ent + rvas.ped_pos_packed) as usize) {
                let p = unpack_sector_pos(raw);
                let d2 = (p[0] - x) * (p[0] - x) + (p[1] - y) * (p[1] - y);
                if d2 < best_d2 && p[2].is_finite() && (-50.0..=1500.0).contains(&p[2]) {
                    best_d2 = d2;
                    best_z = Some(p[2] + 1.2);
                }
            }
        }
        if best_d2 < 25.0 * 25.0 {
            break;
        }
    }
    best_z
}

/// One live equipped MetaPed clothing/hair/accessory part read from `mp_data` (`+0x50`/`+0x54`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedMetaPedPart {
    pub category_hash: u32,
    pub item_hash: u32,
    pub var_hash: u32,
}
