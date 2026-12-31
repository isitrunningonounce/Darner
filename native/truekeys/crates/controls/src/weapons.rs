//! Weapon slots on the number keys and a weapons-only mouse wheel, through the game's own equip
//! function (research and first version by Night6767).
//!
//! The game has the PC weapon-slot actions (`SELECT_WEAPON_*`) but no control for them, so instead
//! the plug-in looks up the player's carried weapons in the inventory and equips the selected item:
//!
//! - `0x1405332F0 (equipped, &guid, slot, &options) -> u32` equips an item. `equipped` is the
//!   player's equipped-weapons component (ECS component 0x19) + 0x10; slot 0 is the right hand
//!   (a holster slot would stow the item instead). Options (48 bytes): `+0x00` = 0x3_0000_0002
//!   (animated equip), `+0x0D` = 0x0101, `+0x20` = a weapon hash with a zero guid (unarmed:
//!   0xA2719263), else 0. It runs for every ped; its three call sites are redirected through
//!   [`equip_seen`] to follow what the player picks some other way (the wheel, a pickup).
//! - The inventory (ECS component 0x26) `+0x18 -> +0x10` is a hash table: `+0x60` group count (a
//!   power of two), `+0x68` the groups, 0x190 bytes each: 16 control bytes (bit 7 clear = used),
//!   then 16 entries `{guid lo, guid hi, item}`.
//! - item `+0x78` equippable part: `+0x28` definition (`+0x10` weapon info: `+0x20` weapon hash,
//!   `+0x370` fire type: 1 melee / gadget, 2 bullets (pistol, rifle), 3-5 other shots, projectiles
//!   and sprays; `+0x110` / `+0x118` ammo types, empty on the guns seen), `+0x30` (else definition `+0x100`) the
//!   slot config: three slot tables at `+0x28 / +0x30 / +0x38`, each `+0x10 -> +0x14` count,
//!   `+0x18` u32 slots. Slot 0 right hand, 1 left hand, 2-3 holsters, 4+ back / sling.
//!
//! Keys: 1 unarmed, 2 melee, 3 sidearms, 4 gadgets (binoculars, flashlight, fishing rod),
//! 5 long guns, 6 other firearms / throwables; 7-9 are free. Pressing a key again cycles through its
//! items. The wheel cycles unarmed + every weapon, gadgets left out.

#![cfg_attr(test, allow(dead_code))]

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::peek::{copy, ptr, r16, r32, r64, r8};

const EQUIP: usize = 0x0053_32F0;
const EQUIP_PROLOGUE: [u8; 7] = [0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53];
const EQUIP_CALLS: [u32; 3] = [0x0053_2BBD, 0x00A4_AB54, 0x0146_3C01];
const LOCAL_PLAYER: usize = 0x0AB5_6E38;
const ECS_TABLE: usize = 0x0ABB_EED8;
const ECS_STRIDE: usize = 0x0ABB_EECC;
const ECS_POOLS: usize = 0x0ABB_EEE8;
pub const UNARMED: u32 = 0xA271_9263;
const BINOCULARS: u32 = 0x316C_3F7E;
const FLASHLIGHT: u32 = 0x44E7_75A3;
const FISHING_ROD: u32 = 0x6260_CDB7;
// The research notes and the user's inventory dump identify this as the knife.
// Its projectile fire type is genuine; it can also perform the native melee actions.
const DUAL_USE_KNIFE: u32 = 0x7155_CD2C;
// These hand-held items can report no firearm or ammo. Match the weapon
// identifiers observed in hand, not the separate inventory entry IDs.
const MOLOTOV: u32 = 0x5D20_01C8;
const FLASH_GRENADE: u32 = 0x4D00_BD75;
const STICKY_BOMB: u32 = 0x29D7_F359;
const FRAG_GRENADE: u32 = 0x34C0_6751;

fn native_throwable(weapon: u32) -> bool {
    matches!(weapon, MOLOTOV | FLASH_GRENADE | STICKY_BOMB | FRAG_GRENADE)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseRange {
    Other,
    Melee,
    ThrowableMelee,
    NativeThrow,
    AwaitingInventory,
}

impl CloseRange {
    // Ordinary melee retains the original layer behavior even when aiming.
    // The dual-use knife gets the melee layer only outside aim so ATTACK throws it while aimed.
    pub fn melee_layer(self, gun: bool, aim: bool) -> bool {
        match self {
            Self::NativeThrow | Self::AwaitingInventory => false,
            Self::ThrowableMelee => !aim,
            Self::Melee => true,
            Self::Other => !gun,
        }
    }

    // A generic slot also holds tools. Only the confirmed dual-use knife
    // needs its native throw suppressed outside aim.
    pub fn exclusive(self, aim: bool) -> bool {
        self == Self::ThrowableMelee && !aim
    }
}

/// A dual-use knife must not switch from a swing to a throw (or vice versa)
/// between one attack press and its release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressOwner {
    Native,
    Swing,
    Spent,
}

#[derive(Default)]
pub struct AttackPress(Option<(u16, PressOwner)>);

impl AttackPress {
    /// The two optional results suppress the native attack and the melee alias,
    /// respectively. Only claim a plain, dedicated alias on the attack button.
    pub fn step(&mut self, cfg: &crate::config::Config, held: &[u16], range: CloseRange,
                aim: bool, active: bool) -> (Option<u16>, Option<u16>) {
        use crate::config::{is_mouse_button, What};
        let previous = self.0.take();
        if !active || (previous.is_none() && matches!(range, CloseRange::Other | CloseRange::Melee))
            || !held.iter().any(|&c| is_mouse_button(c))
        {
            return (None, None);
        }
        let Some(code) = cfg.keybind.iter().find_map(|(name, c)| {
            (name == "ATTACK" && is_mouse_button(*c) && held.contains(c)).then_some(*c)
        }) else { return (None, None) };
        let Some((_, targets)) = cfg.sections.iter().find(|s| s.name == "melee")
            .and_then(|s| s.binds.iter().find(|(c, _)| *c == code)) else { return (None, None) };
        // (Darner: the button also carries the grapple's blows on a key of their own, so more than one
        // key may stand here, each of them a punch's and nothing else.)
        let mut is_swing = false;
        for t in targets {
            let What::Key(alias) = t.what else { return (None, None) };
            if t.toggle || t.tap || t.short || t.hold {
                return (None, None);
            }
            let mut any = false;
            for (name, key) in &cfg.keybind {
                if *key == alias {
                    if !name.starts_with("MELEE_") && name != "PARACHUTE_SMOKE" {
                        return (None, None);
                    }
                    any = true;
                    is_swing |= name == "MELEE_ATTACK" || name == "MELEE_ATTACK_LIGHT";
                }
            }
            if !any {
                return (None, None);
            }
        }
        if !is_swing {
            return (None, None);
        }
        let swing = range.exclusive(aim);
        let owner = match previous.filter(|(c, _)| *c == code).map(|p| p.1) {
            Some(PressOwner::Swing) if !swing => PressOwner::Spent,
            Some(owner) => owner,
            None if swing => PressOwner::Swing,
            None if matches!(range, CloseRange::ThrowableMelee | CloseRange::NativeThrow
                | CloseRange::AwaitingInventory) => PressOwner::Native,
            _ => return (None, None),
        };
        self.0 = Some((code, owner));
        match owner {
            PressOwner::Native => (None, Some(code)),
            PressOwner::Swing => (Some(code), None),
            PressOwner::Spent => (Some(code), Some(code)),
        }
    }
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);
static IN_OUR_CALL: AtomicBool = AtomicBool::new(false);
/// The player's last equip seen at the equip function: guid lo / hi (0, 0: unarmed), and whether
/// one is waiting to be taken by the step.
static SEEN_LO: AtomicUsize = AtomicUsize::new(0);
static SEEN_HI: AtomicUsize = AtomicUsize::new(0);
static SEEN_NEW: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Item {
    pub guid: (u64, u64),
    pub key: u8,
    pub weapon: u32,
    pub ammo: u32,
    pub firearm: bool,
    pub slots: [u32; 6],
    pub nslots: usize,
    pub def40: usize,
}

type Guid = (u64, u64);

/// Current GUIDs for the hands, holsters and back slots. The inventory also contains weapons
/// which no longer occupy any of these places. Their definitions alone aren't proof of ownership.
#[derive(Default)]
struct Loadout([Option<Guid>; 6]);

impl Loadout {
    fn read(base: usize) -> Option<Self> {
        let equipment = component(base, 0x19)?;
        let owner = r64(equipment + 0x10);
        if !ptr(owner) {
            return None;
        }
        // The game's equip path looks up a GUID in six 0x28-byte records (0x140A1BB10).
        // Use the current item (+8), not the pending item (+0), of each record.
        let records = copy(owner + 0x58 + 0x30, 6 * 0x28)?;
        let mut loadout = Self::default();
        for (slot, record) in loadout.0.iter_mut().zip(records.chunks_exact(0x28)) {
            let current = u64::from_le_bytes(record[8..16].try_into().ok()?) as usize;
            if current == 0 { continue; }
            if !ptr(current) { return None; }
            let bytes = copy(current, 16)?;
            let lo = u64::from_le_bytes(bytes[..8].try_into().ok()?);
            let hi = u64::from_le_bytes(bytes[8..].try_into().ok()?);
            if lo != 0 && hi != 0 { *slot = Some((lo, hi)); }
        }
        Some(loadout)
    }

    fn selectable(&self, item: &Item) -> bool {
        // These three named tools can live in the inventory without occupying a weapon slot.
        matches!(item.weapon, BINOCULARS | FLASHLIGHT | FISHING_ROD) || self.0.contains(&Some(item.guid))
    }
}

/// The item in the player's right hand now: Some(None) while the hand is empty (unarmed), None
/// when the equipped-weapons component can't be read. Read straight from the component (as
/// [`equip`] checks it), so holstering and the game's own equips count too.
pub fn in_hand(base: usize) -> Option<Option<(u64, u64)>> {
    Loadout::read(base).map(|l| l.0[0])
}

/// The inventory item `guid`'s memory for the log: the equippable part, its definition and the
/// weapon info (for finding what marks a gun).
pub fn item_dump(base: usize, guid: (u64, u64), out: &mut Vec<String>) {
    let Some(inv) = component(base, 0x26) else { return };
    let tab = r64(r64(inv + 0x18) + 0x10);
    if !ptr(tab) {
        return;
    }
    let groups = r32(tab + 0x60) as usize;
    let table = r64(tab + 0x68);
    if groups == 0 || groups > 1024 || !groups.is_power_of_two() || !ptr(table) {
        return;
    }
    for g in 0..groups {
        for i in 0..16 {
            let grp = table + g * 0x190;
            if r8(grp + i) & 0x80 != 0 {
                continue;
            }
            let e = grp + 0x10 + i * 0x18;
            if (r64(e) as u64, r64(e + 8) as u64) != guid {
                continue;
            }
            let at = r64(e + 16);
            let eq = r64(at + 0x78);
            let def = if ptr(eq) { r64(eq + 0x28) } else { 0 };
            let info = if ptr(def) { r64(def + 0x10) } else { 0 };
            out.push(alloc::format!("item {at:#x} equippable {eq:#x} definition {def:#x} weapon info {info:#x}"));
            for (name, p, len) in [("equippable", eq, 0x80), ("definition", def, 0x120), ("weapon info", info, 0x400)] {
                if ptr(p) {
                    out.push(alloc::format!(" {name}:"));
                    crate::peek::rows(out, p, len, "  ");
                }
            }
            return;
        }
    }
}

/// The six loadout places (hands, holsters, back) for the log: `-` when empty.
pub fn loadout_line(base: usize) -> String {
    match Loadout::read(base) {
        None => String::from("unreadable"),
        Some(l) => {
            let parts: Vec<String> = l.0.iter().map(|g| g.map_or_else(|| String::from("-"), |(lo, _)| alloc::format!("{:08x}", lo as u32))).collect();
            parts.join(" ")
        }
    }
}

/// The slots: items per key 2..=9 (index 0 = key 2), the key in hand (1 unarmed) and each key's
/// cursor.
pub struct Slots {
    pub buckets: [Vec<Item>; 8],
    pub active: u8,
    pub cursor: [usize; 8],
    pub synced_ms: u64,
    last_right: Option<Guid>,
}

impl Slots {
    pub const fn new() -> Self {
        Slots { buckets: [const { Vec::new() }; 8], active: 1, cursor: [0; 8], synced_ms: 0, last_right: None }
    }
}

/// Whether the equip function is the supported build's (checked before anything is called).
pub fn functions_match(base: usize, size: usize) -> bool {
    EQUIP + EQUIP_PROLOGUE.len() <= size
        // SAFETY: inside the mapped image.
        && unsafe { core::slice::from_raw_parts((base + EQUIP) as *const u8, EQUIP_PROLOGUE.len()) } == EQUIP_PROLOGUE
}

#[cfg(not(test))]
pub fn sites() -> Vec<host::hooks::CallSite> {
    EQUIP_CALLS
        .iter()
        .map(|&call_rva| host::hooks::CallSite { call_rva, original_rva: EQUIP as u32, replacement: equip_seen as *const core::ffi::c_void })
        .collect()
}

pub fn set_base(base: usize) {
    BASE.store(base, Ordering::Release);
    INSTALLED.store(true, Ordering::Release);
}

pub fn installed() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

/// The local player's ECS component `index` (0x19 equipped weapons, 0x26 inventory), as the game
/// finds it (0x1451CADA0): the ped's id `+0x9C` -> the component table's slot -> the pool.
pub fn component(base: usize, index: usize) -> Option<usize> {
    let ped = r64(base + LOCAL_PLAYER);
    if !ptr(ped) {
        return None;
    }
    let id = r32(ped + 0x9C) as usize;
    if id & 0x3E_0000 != 0x6_0000 {
        return None;
    }
    let table = r64(base + ECS_TABLE);
    let stride = r32(base + ECS_STRIDE) as usize;
    if !ptr(table & !3) || stride == 0 {
        return None;
    }
    let slot = r16(table + ((id & 0x1_FFFF) * stride + index) * 2) as usize;
    if slot == 0xFFFF {
        return None;
    }
    let pools = r64(base + ECS_POOLS);
    let start = r64(pools + index * 16);
    let size = r64(pools + index * 16 + 8);
    (ptr(start) && size != 0 && size < 0x10_0000).then_some(start + slot * size)
}

/// An inventory item that can go in the right hand, with what it is.
fn item_info(at: usize) -> Option<(usize, Item)> {
    let eq = r64(at + 0x78);
    if !ptr(eq) {
        return None;
    }
    let def = r64(eq + 0x28);
    let mut cfg = r64(eq + 0x30);
    if cfg == 0 && ptr(def) {
        cfg = r64(def + 0x100);
    }
    if !ptr(cfg) {
        return None;
    }
    let (mut hand, mut slots, mut nslots) = (false, [0u32; 6], 0usize);
    for t in 0..3 {
        let holder = r64(cfg + 0x28 + 8 * t);
        let list = if ptr(holder) { r64(holder + 0x10) } else { 0 };
        if !ptr(list) {
            continue;
        }
        let count = r32(list + 0x14).min(16) as usize;
        let arr = r64(list + 0x18);
        if !ptr(arr) {
            continue;
        }
        for k in 0..count {
            let s = r32(arr + 4 * k);
            hand |= s == 0;
            if nslots < slots.len() && !slots[..nslots].contains(&s) {
                slots[nslots] = s;
                nslots += 1;
            }
        }
    }
    if !hand {
        return None;
    }
    let (mut weapon, mut ammo, mut firearm, mut def40) = (0, 0, false, 0);
    if ptr(def) {
        def40 = r64(def + 0x40);
        let info = r64(def + 0x10);
        if ptr(info) {
            weapon = r32(info + 0x20);
            // The fire type (+0x364 bit 1, noted before, is clear on the pistol and the rifle).
            firearm = matches!(r32(info + 0x370), 2..=5);
            if r16(info + 0x118) != 0 {
                let first = r64(r64(info + 0x110));
                let sub = if ptr(first) { r64(first + 0x28) } else { 0 };
                if ptr(sub) {
                    ammo = r32(sub + 0x20);
                }
            }
        }
    }
    let mut item = Item { guid: (0, 0), key: 0, weapon, ammo, firearm, slots, nslots, def40 };
    item.key = classify(&item);
    Some((if ptr(def) { def } else { eq }, item))
}

/// The key an item goes on.
pub fn classify(i: &Item) -> u8 {
    let slots = &i.slots[..i.nslots];
    if native_throwable(i.weapon) {
        6
    } else if i.weapon == DUAL_USE_KNIFE {
        2
    } else if matches!(i.weapon, BINOCULARS | FLASHLIGHT | FISHING_ROD) {
        4
    } else if slots.iter().any(|&s| s >= 4) {
        5
    } else if slots.iter().any(|&s| s == 2 || s == 3) {
        3
    } else if slots == [0] && !i.firearm && i.ammo == 0 {
        4
    } else if i.firearm || i.ammo != 0 {
        6
    } else {
        2
    }
}

/// Only currently selectable right-hand items, one per definition. Filter before deduplication:
/// two instances of the same model can be in the inventory with only the second one carried.
pub fn scan(base: usize) -> Vec<Item> {
    let mut out = Vec::new();
    let Some(loadout) = Loadout::read(base) else { return out };
    let Some(inv) = component(base, 0x26) else { return out };
    let tab = r64(r64(inv + 0x18) + 0x10);
    if !ptr(tab) {
        return out;
    }
    let groups = r32(tab + 0x60) as usize;
    let table = r64(tab + 0x68);
    if groups == 0 || groups > 1024 || !groups.is_power_of_two() || !ptr(table) {
        return out;
    }
    const GROUP: usize = 0x190;
    let Some(raw) = copy(table, groups * GROUP) else { return out };
    let rd64 = |o: usize| u64::from_le_bytes(raw[o..o + 8].try_into().unwrap_or([0; 8]));
    let mut defs: Vec<usize> = Vec::new();
    for g in 0..groups {
        for i in 0..16 {
            if raw[g * GROUP + i] & 0x80 != 0 {
                continue;
            }
            let e = g * GROUP + 0x10 + i * 0x18;
            let (lo, hi, at) = (rd64(e), rd64(e + 8), rd64(e + 16) as usize);
            if (lo == 0 && hi == 0) || !ptr(at) {
                continue;
            }
            if let Some((def, mut item)) = item_info(at) {
                item.guid = (lo, hi);
                if !loadout.selectable(&item) { continue; }
                if defs.contains(&def) || out.iter().any(|o: &Item| o.guid == (lo, hi)) {
                    continue;
                }
                defs.push(def);
                out.push(item);
            }
        }
    }
    out
}

impl Slots {
    /// Reads the inventory again; a line for the log when the slots changed.
    pub fn sync(&mut self, base: usize, now: u64) -> Option<String> {
        self.synced_ms = now;
        self.replace(scan(base))
    }

    fn replace(&mut self, found: Vec<Item>) -> Option<String> {
        let mut fresh: [Vec<Item>; 8] = [const { Vec::new() }; 8];
        for i in found {
            fresh[usize::from(i.key.clamp(2, 9) - 2)].push(i);
        }
        for b in &mut fresh {
            b.sort_by_key(|i| (i.weapon, i.guid.1));
        }
        if fresh == self.buckets {
            return None;
        }
        for (b, items) in fresh.iter().enumerate() {
            let old = self.buckets[b].get(self.cursor[b]);
            let pos = old.and_then(|i| items.iter().position(|j| j.guid == i.guid));
            if pos.is_none() && self.active == b as u8 + 2 {
                self.active = 1;
            }
            self.cursor[b] = pos.unwrap_or(0);
        }
        self.buckets = fresh;
        let mut l = String::from("WEAPONS slots:");
        for (n, b) in self.buckets.iter().enumerate() {
            if !b.is_empty() {
                l.push_str(&alloc::format!(" {}=", n + 2));
                let names: Vec<String> = b.iter().map(|i| alloc::format!("{:08x}", i.weapon)).collect();
                l.push_str(&names.join("/"));
            }
        }
        Some(l)
    }

    /// Whether the item `guid` shoots (its fire type; None: not among the carried weapons read so
    /// far).
    pub fn firearm(&self, guid: (u64, u64)) -> Option<bool> {
        self.buckets.iter().flatten().find(|i| i.guid == guid).map(|i| i.firearm)
    }

    /// Whether the item `guid` in the hand is thrown: it has ammo and doesn't shoot, or it isn't among
    /// the carried weapons (what a scene hands the player, like a ball).
    pub fn thrown(&self, guid: (u64, u64)) -> bool {
        self.buckets.iter().flatten().find(|i| i.guid == guid).is_none_or(|i| i.ammo != 0 && !i.firearm)
    }

    /// Keep the last readable hand through a failed component read. An explicit
    /// empty hand clears it immediately, even when the inventory has not updated.
    pub fn observe_right(&mut self, raw: Option<Option<Guid>>) -> CloseRange {
        if let Some(hand) = raw {
            self.last_right = hand;
        }
        self.last_right.map_or(CloseRange::Other, |g| self.close_range(g))
    }

    /// Decide whether the melee layer owns the attack. Slot selection alone cannot
    /// distinguish a throwable from an unarmed or melee attack.
    pub fn close_range(&self, guid: (u64, u64)) -> CloseRange {
        if guid == (0, 0) {
            return CloseRange::Other;
        }
        self.buckets.iter().flatten().find(|i| i.guid == guid).map_or(CloseRange::AwaitingInventory, |i| {
            if native_throwable(i.weapon) {
                CloseRange::NativeThrow
            } else if i.weapon == DUAL_USE_KNIFE {
                CloseRange::ThrowableMelee
            } else if i.key == 2 && !i.firearm {
                CloseRange::Melee
            } else {
                CloseRange::Other
            }
        })
    }

    /// The item `guid` for the log: weapon hash, whether it shoots, ammo type and key.
    pub fn describe(&self, guid: (u64, u64)) -> String {
        match self.buckets.iter().flatten().find(|i| i.guid == guid) {
            Some(i) => alloc::format!("weapon {:08x} shoots {} ammo {:08x} key {}", i.weapon, i.firearm, i.ammo, i.key),
            None => String::from("not among the carried weapons"),
        }
    }

    /// Takes an equip the game did by itself (the wheel, a pickup), so the keys and the wheel go on
    /// from there.
    pub fn follow(&mut self) {
        if !SEEN_NEW.swap(false, Ordering::AcqRel) {
            return;
        }
        let guid = (SEEN_LO.load(Ordering::Relaxed) as u64, SEEN_HI.load(Ordering::Relaxed) as u64);
        if guid == (0, 0) {
            self.active = 1;
            return;
        }
        for (b, items) in self.buckets.iter().enumerate() {
            if let Some(p) = items.iter().position(|i| i.guid == guid) {
                self.active = b as u8 + 2;
                self.cursor[b] = p;
                return;
            }
        }
    }

    /// Key `key` (1-9) pressed: what to equip (None: nothing on that key). Again on the key in hand:
    /// the next item of that key.
    pub fn pick(&mut self, key: u8) -> Option<Option<Item>> {
        if key == 1 {
            self.active = 1;
            return Some(None);
        }
        if !(2..=9).contains(&key) {
            return None;
        }
        let b = usize::from(key - 2);
        let n = self.buckets[b].len();
        if n == 0 {
            return None;
        }
        let cur = self.cursor[b] % n;
        let next = if self.active == key && n > 1 { (cur + 1) % n } else { cur };
        self.cursor[b] = next;
        self.active = key;
        Some(Some(self.buckets[b][next]))
    }

    /// The wheel cycles unarmed and carried weapons. With no weapons, let the game handle the
    /// wheel; the presence of a flashlight in the inventory doesn't fill an empty weapon slot.
    pub fn step(&mut self, dir: i32) -> Option<Option<Item>> {
        let mut ring: Vec<(u8, usize)> = alloc::vec![(1, 0)];
        for (b, items) in self.buckets.iter().enumerate() {
            if b + 2 == 4 {
                continue;
            }
            ring.extend((0..items.len()).map(|c| (b as u8 + 2, c)));
        }
        if ring.len() <= 1 {
            return None;
        }
        let cur = (self.active, if self.active >= 2 { self.cursor[usize::from(self.active - 2)] } else { 0 });
        let at = ring.iter().position(|&r| r == cur).unwrap_or(0) as i32;
        let (key, c) = ring[(at + dir.signum()).rem_euclid(ring.len() as i32) as usize];
        self.active = key;
        if key == 1 {
            return Some(None);
        }
        self.cursor[usize::from(key - 2)] = c;
        Some(Some(self.buckets[usize::from(key - 2)][c]))
    }
}

/// Equips `item` (None: unarmed) into the right hand through the game's equip function. The
/// game thread only (the per-frame step).
#[cfg(not(test))]
pub fn equip(base: usize, item: Option<Item>) -> Option<u32> {
    if !installed() {
        return None;
    }
    let mgr = component(base, 0x19)? + 0x10;
    if let Some(i) = item {
        let loadout = Loadout::read(base)?;
        if !loadout.selectable(&i) || loadout.0[0] == Some(i.guid) { return None; }
    }
    #[repr(C, align(32))]
    struct Opts([u8; 64]);
    #[repr(C, align(16))]
    struct Guid([u64; 2]);
    let mut opts = Opts([0; 64]);
    opts.0[..8].copy_from_slice(&0x0000_0003_0000_0002u64.to_le_bytes());
    opts.0[0x0D..0x0F].copy_from_slice(&0x0101u16.to_le_bytes());
    let guid = match item {
        Some(i) => Guid([i.guid.0, i.guid.1]),
        None => {
            opts.0[0x20..0x24].copy_from_slice(&UNARMED.to_le_bytes());
            Guid([0, 0])
        }
    };
    IN_OUR_CALL.store(true, Ordering::Release);
    // SAFETY: the supported build's equip function (prologue checked at start), with the player's
    // own equipped-weapons component and an item guid read from the player's inventory.
    let r = unsafe {
        let f: unsafe extern "system" fn(usize, *const Guid, u32, *const Opts) -> u32 = core::mem::transmute(base + EQUIP);
        f(mgr, &guid, 0, &opts)
    };
    IN_OUR_CALL.store(false, Ordering::Release);
    Some(r)
}

/// The redirected equip calls: notes the player's own right-hand equips, then the game's function.
#[cfg(not(test))]
unsafe extern "system" fn equip_seen(mgr: usize, guid: *const [u64; 2], slot: u32, opts: usize) -> u32 {
    let base = BASE.load(Ordering::Acquire);
    if !IN_OUR_CALL.load(Ordering::Relaxed) && slot == 0 && component(base, 0x19).is_some_and(|c| c + 0x10 == mgr) {
        let g = if guid.is_null() { [0, 0] } else { guid.read_unaligned() };
        let hash = if ptr(opts) { r32(opts + 0x20) } else { 0 };
        if g != [0, 0] || hash == UNARMED {
            SEEN_LO.store(g[0] as usize, Ordering::Relaxed);
            SEEN_HI.store(g[1] as usize, Ordering::Relaxed);
            SEEN_NEW.store(true, Ordering::Release);
        }
    }
    let f: unsafe extern "system" fn(usize, *const [u64; 2], u32, usize) -> u32 = core::mem::transmute(base + EQUIP);
    f(mgr, guid, slot, opts)
}

/// Dump lines (F11): the items found and the slots.
pub fn dump(base: usize, slots: &Slots, out: &mut Vec<String>) {
    out.push(String::from("== WEAPONS: right-hand items in the inventory (ECS 0x26)"));
    for (n, i) in scan(base).iter().enumerate() {
        out.push(alloc::format!(
            "  [{n}] key {} weapon {:08x} ammo {:08x} firearm {} slots {:?} def40 {:#x} guid {:016x}:{:016x}",
            i.key, i.weapon, i.ammo, i.firearm, &i.slots[..i.nslots], i.def40, i.guid.0, i.guid.1
        ));
    }
    out.push(alloc::format!("  in hand: key {}", slots.active));
    for (b, items) in slots.buckets.iter().enumerate() {
        if !items.is_empty() {
            let l: Vec<String> = items.iter().map(|i| alloc::format!("{:08x}", i.weapon)).collect();
            out.push(alloc::format!("  key {} (cursor {}): {}", b + 2, slots.cursor[b], l.join(" ")));
        }
    }
    if let Some(c) = component(base, 0x19) {
        out.push(alloc::format!("== equipped weapons (ECS 0x19) at {c:#x}"));
        crate::peek::rows(out, c, 0x1D0, "  ");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(key: u8, w: u32) -> Item {
        Item { guid: (u64::from(w), 1), key, weapon: w, ammo: 0, firearm: false, slots: [0; 6], nslots: 1, def40: 0 }
    }

    #[test]
    fn keys_cycle_their_items_and_the_wheel_skips_gadgets() {
        let mut s = Slots::new();
        s.buckets[1] = alloc::vec![item(3, 10), item(3, 11)];
        s.buckets[2] = alloc::vec![item(4, 20)];
        s.buckets[3] = alloc::vec![item(5, 30)];
        assert_eq!(s.pick(3), Some(Some(item(3, 10))));
        assert_eq!(s.pick(3), Some(Some(item(3, 11))), "again: the next sidearm");
        assert_eq!(s.pick(7), None, "nothing on 7");
        assert_eq!(s.pick(1), Some(None));
        // Ring: unarmed, 10, 11, 30 (the gadget 20 left out).
        assert_eq!(s.step(1), Some(Some(item(3, 10))));
        assert_eq!(s.step(1), Some(Some(item(3, 11))));
        assert_eq!(s.step(1), Some(Some(item(5, 30))));
        assert_eq!(s.step(1), Some(None));
        assert_eq!(s.step(-1), Some(Some(item(5, 30))));
    }

    #[test]
    fn what_has_ammo_and_does_not_shoot_is_thrown() {
        let bat = item(2, 10);
        let grenade = Item { ammo: 7, ..item(6, 11) };
        let pistol = Item { ammo: 8, firearm: true, ..item(3, 12) };
        let mut s = Slots::new();
        (s.buckets[0], s.buckets[1], s.buckets[4]) = (alloc::vec![bat], alloc::vec![pistol], alloc::vec![grenade]);
        assert_eq!([bat, grenade, pistol].map(|i| s.thrown(i.guid)), [false, true, false]);
        assert!(s.thrown((99, 9)), "a scene's, not among the carried ones");
    }

    #[test]
    fn discarded_weapons_in_the_inventory_are_not_hotkey_or_scroll_candidates() {
        let bat = item(2, 0x5a1f4c6e);
        let rifle = item(5, 0x83fea5e1);
        let carried = Item { guid: (91, 23), ..rifle };
        let tools = item(4, FLASHLIGHT);
        let mut loadout = Loadout::default();
        loadout.0[4] = Some(carried.guid);
        let selectable = |slots: &Loadout| [bat, rifle, carried, tools].into_iter()
            .filter(|i| slots.selectable(i)).collect();
        let mut s = Slots::new();
        s.replace(selectable(&loadout));
        assert_eq!(s.pick(2), None);
        assert_eq!(s.pick(5), Some(Some(carried)));
        assert_eq!(s.step(1), Some(None));
        assert_eq!(s.step(-1), Some(Some(carried)));

        loadout.0[4] = None;
        s.replace(selectable(&loadout));
        assert_eq!(s.pick(5), None);
        assert_eq!(s.step(1), None);
        assert_eq!(s.step(-1), None);
        assert_eq!(s.pick(4), Some(Some(tools)));
        s.replace(Vec::new());
        assert_eq!(s.pick(4), None);
        assert_eq!(s.active, 1);
        assert_eq!(s.cursor, [0; 8]);

        loadout.0[5] = Some(rifle.guid);
        s.replace(selectable(&loadout));
        assert_eq!(s.pick(5), Some(Some(rifle)));
    }

    #[test]
    fn close_range_knife_and_standard_melee_preserve_aimed_throw_and_gun_input() {
        let mut knife = item(0, DUAL_USE_KNIFE);
        knife.firearm = true;
        knife.slots = [0, 1, 0, 0, 0, 0];
        knife.nslots = 2;
        knife.key = classify(&knife);
        assert_eq!(knife.key, 2);
        let mut bat = item(0, 0x5a1f4c6e);
        bat.slots = [0, 1, 0, 0, 0, 0];
        bat.nslots = 2;
        bat.key = classify(&bat);
        assert_eq!(bat.key, 2);
        let mut firearm = item(0, 0x32e2eb0a);
        firearm.firearm = true;
        firearm.slots = [0, 1, 2, 3, 0, 0];
        firearm.nslots = 4;
        firearm.key = classify(&firearm);
        let gadget = item(4, FLASHLIGHT);

        let mut s = Slots::new();
        s.replace(alloc::vec![knife, bat, firearm, gadget]);
        let k = s.close_range(knife.guid);
        assert_eq!(k, CloseRange::ThrowableMelee);
        assert!(k.melee_layer(true, false) && k.exclusive(false));
        assert!(!k.melee_layer(true, true) && !k.exclusive(true));
        // Keep the intended behavior even if a future game build reports a different fire type.
        assert!(!k.melee_layer(false, true));
        let b = s.close_range(bat.guid);
        assert_eq!(b, CloseRange::Melee);
        assert!(b.melee_layer(false, false) && !b.exclusive(false));
        assert!(b.melee_layer(false, true) && !b.exclusive(true));
        let f = s.close_range(firearm.guid);
        assert_eq!(f, CloseRange::Other);
        assert!(!f.melee_layer(true, false) && !f.melee_layer(true, true));
        assert!(!f.exclusive(false));
        let g = s.close_range(gadget.guid);
        assert_eq!(g, CloseRange::Other);
        assert!(g.melee_layer(false, false) && !g.exclusive(false));
        assert_eq!(s.close_range((999, 999)), CloseRange::AwaitingInventory);
    }

    #[test]
    fn molotov_goes_to_throwables_even_without_a_projectile_flag() {
        // Regression: the bottle had no firearm flag or ammo and ended up on 2.
        let mut bottle = item(0, 0x5D20_01C8);
        bottle.slots = [0, 1, 0, 0, 0, 0];
        bottle.nslots = 2;
        bottle.key = classify(&bottle);
        assert_eq!(bottle.key, 6);
        let mut knife = item(0, DUAL_USE_KNIFE);
        knife.key = classify(&knife);
        let mut slots = Slots::new();
        slots.replace(alloc::vec![knife, bottle]);
        assert_eq!(slots.pick(2), Some(Some(knife)));
        assert_eq!(slots.pick(6), Some(Some(bottle)));
        assert_eq!(slots.firearm(bottle.guid), Some(false));
    }

    #[test]
    fn molotov_never_injects_melee_or_suppresses_native_attack() {
        // Moving to slot 6 alone still lets a non-firearm fall through to [melee].
        let bottle = item(6, 0x5D20_01C8);
        let mut slots = Slots::new();
        slots.replace(alloc::vec![bottle]);
        let mode = slots.close_range(bottle.guid);
        for aim in [false, true] {
            assert!(!mode.melee_layer(false, aim));
            assert!(!mode.exclusive(aim));
        }
        assert!(slots.close_range((0, 0)).melee_layer(false, false));
    }

    #[test]
    fn grenade_and_sticky_bomb_ids_use_the_native_throw_action() {
        // Recorded weapon IDs, not the inventory labels. Both tap and aim must
        // stay with ATTACK even if the game reports no firearm or ammo flag.
        for id in [0x4D00_BD75, 0x29D7_F359, 0x34C0_6751] {
            let mut i = item(0, id);
            i.slots = [0, 1, 0, 0, 0, 0];
            i.nslots = 2;
            i.key = classify(&i);
            let mut s = Slots::new();
            s.replace(alloc::vec![i]);
            let mode = s.close_range(i.guid);
            for aim in [false, true] {
                assert!(!mode.melee_layer(false, aim), "melee for {id:x}");
                assert!(!mode.exclusive(aim), "native attack suppressed for {id:x}");
            }
            assert_eq!(i.key, 6);
            assert_eq!(s.pick(6), Some(Some(i)));
            assert_eq!(s.firearm(i.guid), Some(false));
        }
    }

    #[test]
    fn throwables_do_not_claim_other_hand_items() {
        // Regular knives and the gas can have similar hand and ammo metadata.
        for id in [0x8852_F2F6, 0x3680_764E, 0x00AB_CDEF] {
            let mut i = item(0, id);
            i.slots = [0, 1, 0, 0, 0, 0];
            i.nslots = 2;
            i.key = classify(&i);
            assert_eq!(i.key, 2);
            let mut s = Slots::new();
            s.replace(alloc::vec![i]);
            assert_eq!(s.close_range(i.guid), CloseRange::Melee);
        }
    }

    #[test]
    fn an_equipped_item_waiting_for_the_inventory_is_not_an_empty_hand() {
        let mut s = Slots::new();
        let grenade = item(6, FRAG_GRENADE);
        let old = item(2, DUAL_USE_KNIFE);
        s.replace(alloc::vec![old]);
        assert!(s.close_range(old.guid).melee_layer(true, false));
        // The new hand can be visible several frames before the inventory scan.
        for aim in [false, true] {
            let pending = s.close_range(grenade.guid);
            assert!(!pending.melee_layer(false, aim), "unindexed item generated a melee action");
            assert!(!pending.exclusive(aim));
        }
        s.replace(alloc::vec![grenade]);
        assert_eq!(s.close_range(grenade.guid), CloseRange::NativeThrow);
    }

    #[test]
    fn one_failed_read_cannot_resurrect_the_previous_knife() {
        let mut s = Slots::new();
        let knife = item(2, DUAL_USE_KNIFE);
        let bottle = item(6, MOLOTOV);
        s.replace(alloc::vec![knife]);
        assert_eq!(s.observe_right(Some(Some(knife.guid))), CloseRange::ThrowableMelee);
        assert_eq!(s.observe_right(Some(Some(bottle.guid))), CloseRange::AwaitingInventory);
        assert_eq!(s.observe_right(None), CloseRange::AwaitingInventory);
        s.replace(alloc::vec![bottle]);
        assert_eq!(s.observe_right(None), CloseRange::NativeThrow);
        assert!(s.observe_right(Some(None)).melee_layer(false, false));
        assert_eq!(s.observe_right(None), CloseRange::Other);
        s.replace(alloc::vec![knife]);
        assert!(s.observe_right(Some(Some(knife.guid))).exclusive(false));
    }


    fn stock() -> crate::config::Config {
        let (cfg, notes) = crate::config::Config::parse(include_str!("../../../config/truekeys.ini"));
        assert!(notes.is_empty(), "{notes:?}");
        cfg
    }

    #[test]
    fn attack_guard_aim_release_does_not_add_a_swing() {
        let cfg = stock();
        let key = crate::config::key_code("Mouse1").unwrap();
        for first in [CloseRange::ThrowableMelee, CloseRange::NativeThrow, CloseRange::AwaitingInventory] {
            let mut press = AttackPress::default();
            let release = first == CloseRange::ThrowableMelee;
            assert_eq!(press.step(&cfg, &[key], first, release, true), (None, Some(key)));
            for next in [CloseRange::ThrowableMelee, CloseRange::Other, CloseRange::Melee] {
                assert_eq!(press.step(&cfg, &[key], next, false, true), (None, Some(key)));
            }
            assert_eq!(press.step(&cfg, &[], CloseRange::Other, false, true), (None, None));
            assert_eq!(press.step(&cfg, &[key], CloseRange::ThrowableMelee, false, true), (Some(key), None));
        }
    }

    #[test]
    fn attack_guard_pressing_aim_while_swinging_does_not_throw() {
        let cfg = stock();
        let key = crate::config::key_code("Mouse1").unwrap();
        let mut press = AttackPress::default();
        assert_eq!(press.step(&cfg, &[key], CloseRange::ThrowableMelee, false, true), (Some(key), None));
        assert_eq!(press.step(&cfg, &[key], CloseRange::ThrowableMelee, true, true), (Some(key), Some(key)));
        // Once the swing ended, neither holding nor tapping aim restarts it.
        assert_eq!(press.step(&cfg, &[key], CloseRange::ThrowableMelee, false, true), (Some(key), Some(key)));
        assert_eq!(press.step(&cfg, &[key], CloseRange::NativeThrow, false, true), (Some(key), Some(key)));
        assert_eq!(press.step(&cfg, &[key], CloseRange::Other, false, false), (None, None));
        assert_eq!(press.step(&cfg, &[key], CloseRange::NativeThrow, false, true), (None, Some(key)));
    }

    #[test]
    fn attack_guard_only_claims_the_matching_native_attack_and_a_dedicated_alias() {
        let from = |t:&str| crate::config::Config::parse(t).0;
        let cfg = from("[native]
Mouse4 = ATTACK
Mouse1 = RELOAD
F18 = MELEE_ATTACK
[melee : -]
Mouse4 = key:F18
Mouse1 = key:F18
");
        let act = crate::config::key_code("Mouse4").unwrap();
        let reload = crate::config::key_code("Mouse1").unwrap();
        let mut press = AttackPress::default();
        assert_eq!(press.step(&cfg, &[reload], CloseRange::ThrowableMelee, false, true), (None, None));
        assert_eq!(press.step(&cfg, &[act,reload], CloseRange::ThrowableMelee, false, true), (Some(act), None));
        let mixed = from("[native]
Mouse4 = ATTACK
F18 = MELEE_ATTACK
[melee : -]
Mouse4 = key:F18 key:J
");
        assert_eq!(press.step(&mixed, &[act], CloseRange::ThrowableMelee, false, true), (None, None));
        assert_eq!(press.step(&cfg, &[act], CloseRange::Other, false, true), (None, None));
        assert_eq!(press.step(&cfg, &[act], CloseRange::Melee, false, true), (None, None));
    }
    #[test]
    fn attack_guard_releases_on_context_change_and_respects_composite_bindings() {
        let cfg = stock();
        let key = crate::config::key_code("Mouse1").unwrap();
        let mut press = AttackPress::default();
        for _ in 0..8 {
            assert_eq!(press.step(&cfg, &[key], CloseRange::ThrowableMelee, false, true), (Some(key), None));
            assert_eq!(press.step(&cfg, &[key], CloseRange::ThrowableMelee, true, false), (None, None));
            assert_eq!(press.step(&cfg, &[key], CloseRange::ThrowableMelee, true, true), (None, Some(key)));
            assert_eq!(press.step(&cfg, &[], CloseRange::Other, false, true), (None, None));
        }
        for (actions, targets) in [
            ("MELEE_ATTACK RELOAD", "key:F18"), ("RELOAD", "key:F18"),
            ("MELEE_ATTACK", "tap:key:F18"), ("MELEE_ATTACK", "hold:key:F18"),
        ] {
            let ini = alloc::format!("[native]\nMouse1 = ATTACK\nF18 = {actions}\n[melee : -]\nMouse1 = {targets}\n");
            let (cfg, notes) = crate::config::Config::parse(&ini);
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(press.step(&cfg, &[key], CloseRange::ThrowableMelee, false, true), (None, None));
        }
    }

    #[test]
    fn classifies_by_slots() {
        let mut i = item(0, 1);
        i.slots = [0, 4, 0, 0, 0, 0];
        i.nslots = 2;
        assert_eq!(classify(&i), 5);
        i.slots = [0, 2, 0, 0, 0, 0];
        assert_eq!(classify(&i), 3);
        i.nslots = 1;
        assert_eq!(classify(&i), 4, "hand only, no ammo: a gadget");
        i.firearm = true;
        assert_eq!(classify(&i), 6);
        i.weapon = BINOCULARS;
        assert_eq!(classify(&i), 4);
    }
}
