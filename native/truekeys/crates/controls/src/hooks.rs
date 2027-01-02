//! Where the plug-in meets the game (game.exe, the supported build).
//!
//! **Action values.** An action keeps its input in rows of 48 bytes (`state+0x8`, count at
//! `state+0x4`, `state` = action+0xD0): `+0x4` the value now, `+0xC` the value last frame. The
//! game's readers fetch a row through `ACTION_ROW_READ` (`0x144DB8680`): the value getter
//! `0x144DB8640` (behind `0x14501BC80`, which ~440 places call: is-pressed, just-pressed, normal
//! value, the script natives) and the previous-value getter `0x14501BD10`. At those two calls the
//! caller holds `state` in RDI; a small thunk passes it on, and if the mod drives that action the
//! reader gets a copy of the row with our value (the larger of ours and the real one) in it.
//! Disabled actions still read 0: the game's filter after the row (`0x144DB86A0`) checks the
//! enable bytes as before.
//!
//! **Pressed bit.** Some code asks `0x1407CCB90` (bit 0 of `action+0x158`) instead; its 40 calls
//! and 2 tail jumps go through [`digital_press`], which adds the mod's actions.
//!
//! **Pad.** The pad writers: the left / right stick values a few minigames need, and the host's
//! stand-in keys kept away from the pad (see [`STAND_IN`]).
//!
//! Not covered: code reading a row's history (hold time, double taps: `0x1404B7E1E` and
//! friends) or the pressed bit inline. The log shows per action how often each path read it.

use alloc::string::String;
use core::cell::UnsafeCell;
use core::ffi::c_void;
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use host::hooks::{redirect_with_tail_jumps, CallSite, HookStatus, TailJumpSite};

const ACTION_ROW_READ: u32 = 0x04DB_8680;
const ROW_READ_CURRENT: u32 = 0x04DB_8656;
const ROW_READ_PREVIOUS: u32 = 0x0501_BD26;
/// Row reads that go on to the row's history ring (hold time, recent press/release); the caller
/// holds the action state in RSI at each.
const ROW_READ_HISTORY: [u32; 5] = [0x004B_7E1E, 0x00B6_0186, 0x00B6_0298, 0x00BE_9C60, 0x043A_2526];
/// The input clock (ms) the game stamps history entries with.
pub const INPUT_CLOCK: usize = 0x09AB_1C74;
/// Entries in the mod's history ring per action (newest last).
pub const RING: usize = 8;
/// Input source the mod writes into rows and entries (what the game itself uses for "none").
const SOURCE: u32 = 0x00F0_00FF;

const DIGITAL_PRESS: u32 = 0x007C_CB90;
const DIGITAL_CALLS: [u32; 39] = [
    0x0042_D83C, 0x0042_D967, 0x0042_D9C1, 0x0042_DA48, 0x0042_DAB0, 0x006A_C790, 0x007C_CB76, 0x0088_0687,
    0x0088_077F, 0x0094_F143, 0x0097_C28B, 0x00A2_5296, 0x00BC_11A5, 0x00BC_4EFB, 0x00CD_C8C9, 0x0159_56A5,
    0x0159_56DD, 0x018A_80BE, 0x018A_80FA, 0x018A_91F1, 0x0204_0C03, 0x0204_2A1A, 0x0204_2C24, 0x0204_2CF5,
    0x02EA_E375, 0x02FE_0F66, 0x0305_1B7E, 0x0305_1BBB, 0x0305_1ECF, 0x0305_1F07, 0x036A_C160, 0x036B_62B8,
    0x036C_3343, 0x0382_246F, 0x0430_D6A6, 0x0465_31C5, 0x0466_42D3, 0x0475_6414, 0x0475_6450,
];
const DIGITAL_JUMPS: [u32; 2] = [0x0223_DA40, 0x04AC_D9D5];
/// The held-input watcher's pressed-bit check (0x144FA5100 at 0x144FA545A): an object that keeps
/// going while its action stays pressed. Redirected like the other pressed-bit reads, so it sees
/// the actions the keys drive.
const HOLD_WATCH_CALL: u32 = 0x04FA_545A;

const WRITE_BUTTON: u32 = 0x0439_EEB0;
const WRITE_TRIGGER: u32 = 0x0439_EEF0;
const WRITE_LEFT_STICK: u32 = 0x001F_EC90;
const WRITE_RIGHT_STICK: u32 = 0x020C_D2B0;

/// Actions in the game's table (ids index the counters).
pub const ACTIONS: usize = 0x35a;
pub const SLOTS: usize = 64;

static BASE: AtomicUsize = AtomicUsize::new(0);

// --- The driven actions, published once per tick -------------------------------------------

struct Slot {
    state: AtomicUsize,
    id: AtomicU32,
    cur: AtomicU32,
    prev: AtomicU32,
    /// History: (value bits << 32) | time, oldest first; `ring_n` used.
    ring: [AtomicU64; RING],
    ring_n: AtomicU32,
}

#[allow(clippy::declare_interior_mutable_const)]
const RZ: AtomicU64 = AtomicU64::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const SLOT: Slot = Slot {
    state: AtomicUsize::new(0),
    id: AtomicU32::new(0),
    cur: AtomicU32::new(0),
    prev: AtomicU32::new(0),
    ring: [RZ; RING],
    ring_n: AtomicU32::new(0),
};
#[allow(clippy::declare_interior_mutable_const)]
const BANK: [Slot; SLOTS] = [SLOT; SLOTS];
static BANKS: [[Slot; SLOTS]; 2] = [BANK, BANK];
static COUNT: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// How often the game read each action through each path (current value, previous value,
/// pressed bit) while the mod drove it.
#[allow(clippy::declare_interior_mutable_const)]
const ZERO: AtomicU32 = AtomicU32::new(0);
pub static READ_NOW: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];
pub static READ_PREV: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];
pub static READ_PRESS: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];

/// One driven action: its state pointer (`action+0xD0`), id, value now, value last tick, and
/// its value changes (value, input-clock ms), oldest first, at most [`RING`].
pub struct Drive {
    pub state: usize,
    pub id: usize,
    pub cur: f32,
    pub prev: f32,
    pub history: alloc::vec::Vec<(f32, u32)>,
}

/// Makes `list` what the game's readers see from now on (the previous list stays readable
/// until the next call, for readers still in it).
pub fn publish(list: &[Drive]) {
    let next = 1 - LIVE.load(Ordering::Relaxed);
    let n = list.len().min(SLOTS);
    for (slot, d) in BANKS[next].iter().zip(list.iter().take(n)) {
        slot.state.store(d.state, Ordering::Relaxed);
        slot.id.store(d.id as u32, Ordering::Relaxed);
        slot.cur.store(d.cur.to_bits(), Ordering::Relaxed);
        slot.prev.store(d.prev.to_bits(), Ordering::Relaxed);
        let h = &d.history[d.history.len().saturating_sub(RING)..];
        for (r, &(v, t)) in slot.ring.iter().zip(h) {
            r.store((u64::from(v.to_bits()) << 32) | u64::from(t), Ordering::Relaxed);
        }
        slot.ring_n.store(h.len() as u32, Ordering::Relaxed);
    }
    COUNT[next].store(n, Ordering::Relaxed);
    LIVE.store(next, Ordering::Release);
}

#[inline]
fn find_slot(state: usize) -> Option<&'static Slot> {
    let b = LIVE.load(Ordering::Acquire);
    let n = COUNT[b].load(Ordering::Relaxed);
    BANKS[b][..n].iter().find(|slot| slot.state.load(Ordering::Relaxed) == state)
}

#[inline]
fn find(state: usize) -> Option<(usize, f32, f32)> {
    find_slot(state).map(|slot| {
        (
            slot.id.load(Ordering::Relaxed) as usize,
            f32::from_bits(slot.cur.load(Ordering::Relaxed)),
            f32::from_bits(slot.prev.load(Ordering::Relaxed)),
        )
    })
}

// --- Trigger pressure ----------------------------------------------------------------------

/// The trigger pressure meter's levels (f32 bits, 0..1; 1 = full, nothing scaled): the left
/// trigger's, the right one's (the same unless split, meter.rs), and the shared one for actions that
/// are neither.
static PRESSURE: [AtomicU32; 3] = [const { AtomicU32::new(0x3F80_0000) }; 3];
/// The level one frame before: the game's "previous" value is scaled with it, so raising the meter
/// from zero shows as a new press (previous 0, now not).
static PRESSURE_PREV: [AtomicU32; 3] = [const { AtomicU32::new(0x3F80_0000) }; 3];
/// The action states (`action+0xD0`) whose analog value the meter scales, whatever pressed them
/// (the mod or a native key). A press still counts as one, except at (about) zero: RELEASED_AT.
static PRESSURE_STATES: [AtomicUsize; 32] = [const { AtomicUsize::new(0) }; 32];
/// Which of PRESSURE's levels each of those goes by.
static PRESSURE_LEVELS: [AtomicUsize; 32] = [const { AtomicUsize::new(SHARED) }; 32];
static PRESSURE_N: AtomicUsize = AtomicUsize::new(0);
/// Any level below full, now or one frame before (the reads' quick way out otherwise).
static PRESSURE_ON: AtomicU32 = AtomicU32::new(0);
/// PRESSURE's shared level (0 and 1: the left and the right trigger's, as meter::side).
pub const SHARED: usize = 2;

/// The meter's levels for this frame: left, right, shared (called once per per-frame step).
pub fn set_pressure(levels: [f32; 3]) {
    let mut on = false;
    for (i, level) in levels.into_iter().enumerate() {
        let level = if level.is_finite() { level.clamp(0.0, 1.0) } else { 1.0 };
        let before = PRESSURE[i].swap(level.to_bits(), Ordering::Relaxed);
        PRESSURE_PREV[i].store(before, Ordering::Relaxed);
        on |= level < 1.0 || f32::from_bits(before) < 1.0;
    }
    PRESSURE_ON.store(u32::from(on), Ordering::Relaxed);
}

/// The states the meter scales from now on (at most 32), each with its level (0, 1 or SHARED).
pub fn set_pressure_states(states: &[(usize, usize)]) {
    let n = states.len().min(PRESSURE_STATES.len());
    PRESSURE_N.store(0, Ordering::Release);
    for (i, &(s, level)) in states.iter().take(n).enumerate() {
        PRESSURE_STATES[i].store(s, Ordering::Relaxed);
        PRESSURE_LEVELS[i].store(level.min(SHARED), Ordering::Relaxed);
    }
    PRESSURE_N.store(n, Ordering::Release);
}

/// At or below this level a pressure action counts as not pressed.
pub use crate::meter::RELEASED_AT;

/// A level as the actions get it: at or below RELEASED_AT, 0 (let go).
#[inline]
fn effective(bits: u32) -> f32 {
    let m = f32::from_bits(bits);
    if m <= RELEASED_AT { 0.0 } else { m }
}

/// The meter's (now, one frame before) levels for `state` if it scales it (and either isn't full).
#[inline]
fn pressure_for(state: usize) -> Option<(f32, f32)> {
    if PRESSURE_ON.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let n = PRESSURE_N.load(Ordering::Acquire);
    let i = PRESSURE_STATES[..n].iter().position(|s| s.load(Ordering::Relaxed) == state)?;
    let level = PRESSURE_LEVELS[i].load(Ordering::Relaxed);
    let (m, p) = (effective(PRESSURE[level].load(Ordering::Relaxed)), effective(PRESSURE_PREV[level].load(Ordering::Relaxed)));
    (m < 1.0 || p < 1.0).then_some((m, p))
}

fn further(a: f32, b: f32) -> f32 {
    if b.abs() > a.abs() {
        b
    } else {
        a
    }
}

// --- Row reads -----------------------------------------------------------------------------

type Row = [u32; 12];

// Compare only the supported build's current native action states. No
// rebinding on entry/exit, no writes to the player's keys or input rows.
pub static SHUTTER_STATE: AtomicUsize = AtomicUsize::new(0);
pub static SHUTTER_FRAME: AtomicU32 = AtomicU32::new(0);
pub static MUTED_HOLSTER: AtomicUsize = AtomicUsize::new(0);
pub static MUTED_WHEEL: AtomicUsize = AtomicUsize::new(0);
/// Crouching, while its key is the weapon wheel's for dropping.
pub static MUTED_DUCK: AtomicUsize = AtomicUsize::new(0);

/// Flying a drone, up and down: what the plug-in says is all the game sees of them, whatever its own keys do.
pub static OURS_ALONE: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

#[inline]
fn ours_alone(state: usize) -> bool {
    OURS_ALONE.iter().any(|one| state == one.load(Ordering::Relaxed))
}

#[inline]
fn muted(state: usize) -> bool {
    [&MUTED_HOLSTER, &MUTED_WHEEL, &MUTED_DUCK].iter().any(|one| state == one.load(Ordering::Relaxed))
}

static IDLE_ROW: Row = [SOURCE, 0, SOURCE, 0, SOURCE, 0, 0, 0, 0, 0, 0, 0];
/// A row copy plus the history ring it points at.
#[repr(C)]
struct RowAndRing {
    row: Row,
    ring: [u32; 3 * (RING + 1)],
}
struct RowCell(UnsafeCell<RowAndRing>);
// SAFETY: each slot is written by one reader at a time (the ring hands out 256 of them in turn)
// and read right after by the same game code.
unsafe impl Sync for RowCell {}
#[allow(clippy::declare_interior_mutable_const)]
const ROW: RowCell = RowCell(UnsafeCell::new(RowAndRing { row: [0; 12], ring: [0; 3 * (RING + 1)] }));
static CELLS: [RowCell; 256] = [ROW; 256];
static CELL_AT: AtomicUsize = AtomicUsize::new(0);

#[unsafe(naked)]
unsafe extern "system" fn row_thunk_now(_: u32, _: *const Row, _: u32) -> *const Row {
    core::arch::naked_asm!("mov r9, rdi", "jmp {}", sym row_now);
}

#[unsafe(naked)]
unsafe extern "system" fn row_thunk_prev(_: u32, _: *const Row, _: u32) -> *const Row {
    core::arch::naked_asm!("mov r9, rdi", "jmp {}", sym row_prev);
}

#[unsafe(naked)]
unsafe extern "system" fn row_thunk_hist(_: u32, _: *const Row, _: u32) -> *const Row {
    core::arch::naked_asm!("mov r9, rsi", "jmp {}", sym row_hist);
}

pub static READ_HIST: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];

unsafe extern "system" fn row_hist(count: u32, rows: *const Row, index: u32, state: *const u8) -> *const Row {
    row(count, rows, index, state, &READ_HIST)
}

unsafe extern "system" fn row_now(count: u32, rows: *const Row, index: u32, state: *const u8) -> *const Row {
    row(count, rows, index, state, &READ_NOW)
}

unsafe extern "system" fn row_prev(count: u32, rows: *const Row, index: u32, state: *const u8) -> *const Row {
    row(count, rows, index, state, &READ_PREV)
}

#[inline(always)]
unsafe fn row(count: u32, rows: *const Row, index: u32, state: *const u8, counter: &[AtomicU32; ACTIONS]) -> *const Row {
    let base = BASE.load(Ordering::Relaxed);
    let native: unsafe extern "system" fn(u32, *const Row, u32) -> *const Row =
        core::mem::transmute(base + ACTION_ROW_READ as usize);
    let original = native(count, rows, index);
    if index != 0 || original.is_null() || state.is_null() {
        return original;
    }
    if muted(state as usize) {
        return &IDLE_ROW;
    }
    let original: *const Row = if ours_alone(state as usize) { &IDLE_ROW } else { original };
    minigame_seen(state as usize);
    if core::ptr::eq(counter, &READ_NOW) {
        // The step, when the pad update doesn't run it (a cheap count first: reads are many).
        if READS_SKIPPED.fetch_add(1, Ordering::Relaxed) % 64 == 0 {
            fallback_frame();
        }
        if state as usize == SHUTTER_STATE.load(Ordering::Relaxed) {
            SHUTTER_FRAME.store(learn::frame(), Ordering::Relaxed);
        }
        let tracking = learn::READ_TRACKING.load(Ordering::Relaxed);
        if tracking != 0 {
            learn::read(state as usize, tracking);
        }
    }
    if core::ptr::eq(counter, &READ_NOW) && original.cast::<u32>().add(1).read_unaligned() & 0x7FFF_FFFF != 0 {
        learn::hit(state as usize);
        let src = original.cast::<u32>().read_unaligned();
        if src != SOURCE && src != 0 {
            learn::source(state as usize, src);
        }
    }
    // Overlay mode: every action is let go, with nothing in its history.
    if crate::overlay::on() {
        let mut copy = original.read_unaligned();
        copy[..4].fill(0);
        let cell = &CELLS[CELL_AT.fetch_add(1, Ordering::Relaxed) % CELLS.len()];
        let out = cell.0.get();
        let ring = &mut (*out).ring;
        ring[..3].fill(0);
        let ptr = ring.as_ptr() as u64;
        copy[6] = (RING + 1) as u32;
        copy[7] = 1;
        copy[8] = ptr as u32;
        copy[9] = (ptr >> 32) as u32;
        copy[10] = 0;
        copy[11] = 0;
        (*out).row = copy;
        return out.cast::<Row>().cast_const();
    }
    let pressure = pressure_for(state as usize);
    let Some(slot) = find_slot(state as usize) else {
        // A pressure action the mod doesn't drive (a native key): its values scaled, the rest
        // (history included) as the game has it.
        let Some((m, p)) = pressure else { return original };
        let mut copy = original.read_unaligned();
        copy[1] = (f32::from_bits(copy[1]) * m).to_bits();
        copy[3] = (f32::from_bits(copy[3]) * p).to_bits();
        let cell = &CELLS[CELL_AT.fetch_add(1, Ordering::Relaxed) % CELLS.len()];
        let out = cell.0.get();
        (*out).row = copy;
        return out.cast::<Row>().cast_const();
    };
    let id = slot.id.load(Ordering::Relaxed) as usize;
    let cur = f32::from_bits(slot.cur.load(Ordering::Relaxed));
    let prev = f32::from_bits(slot.prev.load(Ordering::Relaxed));
    if let Some(c) = counter.get(id) {
        c.fetch_add(1, Ordering::Relaxed);
    }
    let mut copy = original.read_unaligned();
    // The game's own values of a pressure action at the meter's level (the mod's `*level` values
    // have it already).
    if let Some((m, p)) = pressure {
        copy[1] = (f32::from_bits(copy[1]) * m).to_bits();
        copy[3] = (f32::from_bits(copy[3]) * p).to_bits();
    }
    if cur != 0.0 {
        copy[0] = SOURCE;
    }
    copy[1] = further(f32::from_bits(copy[1]), cur).to_bits();
    if prev != 0.0 {
        copy[2] = SOURCE;
    }
    copy[3] = further(f32::from_bits(copy[3]), prev).to_bits();
    let cell = &CELLS[CELL_AT.fetch_add(1, Ordering::Relaxed) % CELLS.len()];
    let out = cell.0.get();
    // The mod's history ring: a 0 entry at time 0 (long ago), then the changes, oldest first.
    // Layout as the game's (row +0x18 capacity, +0x1C count, +0x20 entries, +0x28 newest index;
    // an entry is source, value, time).
    let n = (slot.ring_n.load(Ordering::Relaxed) as usize).min(RING);
    let ring = &mut (*out).ring;
    ring[0] = SOURCE;
    ring[1] = 0;
    ring[2] = 0;
    for i in 0..n {
        let e = slot.ring[i].load(Ordering::Relaxed);
        ring[3 * (i + 1)] = SOURCE;
        ring[3 * (i + 1) + 1] = (e >> 32) as u32;
        ring[3 * (i + 1) + 2] = e as u32;
    }
    let ptr = ring.as_ptr() as u64;
    copy[6] = (RING + 1) as u32;
    copy[7] = (n + 1) as u32;
    copy[8] = ptr as u32;
    copy[9] = (ptr >> 32) as u32;
    copy[10] = n as u32;
    copy[11] = 0;
    (*out).row = copy;
    out.cast::<Row>().cast_const()
}

// --- Pressed bit ---------------------------------------------------------------------------

unsafe extern "system" fn digital_press(action: *const u8) -> bool {
    if crate::overlay::on() || (!action.is_null() && muted(action as usize + 0xD0)) {
        return false;
    }
    let base = BASE.load(Ordering::Relaxed);
    let native: unsafe extern "system" fn(*const u8) -> bool = core::mem::transmute(base + DIGITAL_PRESS as usize);
    if native(action) && (action.is_null() || !ours_alone(action as usize + 0xD0)) {
        if !action.is_null() {
            learn::hit(action as usize + 0xD0);
            // A pressure action with the meter at (about) zero: let go, so raising the meter again
            // is a new press (the gym's next rep without clicking again).
            if pressure_for(action as usize + 0xD0).is_some_and(|(m, _)| m == 0.0) {
                return false;
            }
        }
        return true;
    }
    if action.is_null() || action.add(0x158).read() & 2 == 0 {
        return false;
    }
    let state = action.add(0xD0);
    if state.add(0x45).read() != 1 || state.add(0x46).read() & 1 != 0 {
        return false;
    }
    match find(state as usize) {
        Some((id, cur, _)) if cur.abs() > 0.5 => {
            if let Some(c) = READ_PRESS.get(id) {
                c.fetch_add(1, Ordering::Relaxed);
            }
            true
        }
        _ => false,
    }
}

// --- Learning -----------------------------------------------------------------------------

/// Which actions the game read with a real (pad-made) non-zero value: when a key sends a pad
/// button, the mod compares these before and after to log the game's own actions for that
/// press (`LEARN` lines), so `pad:` targets can be replaced by the actions themselves.
pub mod learn {
    use super::{ACTIONS, ZERO};
    use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

    pub static HITS: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];
    /// `log_reads`: the frame each action's current value was last read in (by anything).
    pub static READ: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];
    pub static READ_TRACKING: AtomicU32 = AtomicU32::new(0);
    pub const DOOR_READS: u32 = 8192;
    pub const VIEWFINDER_READS: u32 = 16384;
    pub const LOG_READS: u32 = 1;
    pub const FISHING_READS: u32 = 2;
    pub const PRESSURE_READS: u32 = 4;
    pub const CABLE_READS: u32 = 8;
    pub const RADIO_READS: u32 = 16;
    pub const POOL_READS: u32 = 32;
    pub const PHONE_READS: u32 = 64;
    pub const BINOCULAR_READS: u32 = 256;
    pub const GRATE_READS: u32 = 512;
    pub const PAUSE_READS: u32 = 2048;
    pub const PHOTO_READS: u32 = 4096;

    pub fn set_tracking(mask: u32, enabled: bool) {
        let current = READ_TRACKING.load(Ordering::Relaxed) & mask != 0;
        if current != enabled {
            if enabled {
                READ_TRACKING.fetch_or(mask, Ordering::Relaxed);
            } else {
                READ_TRACKING.fetch_and(!mask, Ordering::Relaxed);
            }
        }
    }

    pub fn read_recently(id: usize) -> bool {
        read_within(id, 20)
    }

    /// Whether the game read the action in the last `frames` frames.
    pub fn read_within(id: usize, frames: u32) -> bool {
        let at = READ[id].load(Ordering::Relaxed);
        at != 0 && frame().wrapping_sub(at) <= frames
    }

    #[inline]
    pub fn read(state: usize, tracking: u32) {
        if let Some(id) = id_of(state) {
            if (tracking & DOOR_READS != 0 && crate::door::watches(id))
                || (tracking & VIEWFINDER_READS != 0 && crate::viewfinder::watches(id))
            {
                READ[id].store(frame(), Ordering::Relaxed);
                return;
            }
            let binoculars = tracking & BINOCULAR_READS != 0 && crate::scope::watches_action(id);
            let grate = tracking & GRATE_READS != 0 && crate::grate::watches(id);
            let photo = tracking & PHOTO_READS != 0 && crate::photo::watches_action(id);
            let tab = tracking & PAUSE_READS != 0 && crate::pause_scroll::watches_action(id);
            if grate || photo || tab || binoculars || tracking & LOG_READS != 0 || crate::fishing::watches_action(id) || crate::meter::watches_action(id) || crate::cable::watches_action(id) || crate::radiomenu::watches_action(id) || crate::pool::watches_action(id) || crate::phone_call::watches_action(id) {
                READ[id].store(frame(), Ordering::Relaxed);
            }
        }
    }
    pub static LAST: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];
    static FRAME: AtomicU32 = AtomicU32::new(1);

    #[allow(clippy::declare_interior_mutable_const)]
    const UZ: AtomicUsize = AtomicUsize::new(0);
    /// Two banks of (state pointer, id), sorted by state pointer.
    #[allow(clippy::declare_interior_mutable_const)]
    const UZ_ROW: [AtomicUsize; ACTIONS] = [UZ; ACTIONS];
    #[allow(clippy::declare_interior_mutable_const)]
    const ZERO_ROW: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];
    static STATES: [[AtomicUsize; ACTIONS]; 2] = [UZ_ROW; 2];
    static IDS: [[AtomicU32; ACTIONS]; 2] = [ZERO_ROW; 2];
    static COUNT: [AtomicUsize; 2] = [UZ; 2];
    static LIVE: AtomicUsize = AtomicUsize::new(0);

    /// The game's frame as the mod counts it (one per per-frame step).
    pub fn next_frame() -> u32 {
        FRAME.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn frame() -> u32 {
        FRAME.load(Ordering::Relaxed)
    }

    /// Sets the state-pointer -> id map (`list` sorted by pointer).
    pub fn set_map(list: &[(usize, usize)]) {
        let next = 1 - LIVE.load(Ordering::Relaxed);
        let n = list.len().min(ACTIONS);
        for (i, &(state, id)) in list.iter().take(n).enumerate() {
            STATES[next][i].store(state, Ordering::Relaxed);
            IDS[next][i].store(id as u32, Ordering::Relaxed);
        }
        COUNT[next].store(n, Ordering::Relaxed);
        LIVE.store(next, Ordering::Release);
    }

    /// The input source a real (pad) press last put in each action's row 0.
    pub static SOURCES: [AtomicU32; ACTIONS] = [ZERO; ACTIONS];

    #[inline]
    pub fn source(state: usize, src: u32) {
        if let Some(id) = id_of(state) {
            SOURCES[id].store(src, Ordering::Relaxed);
        }
    }

    #[inline]
    fn id_of(state: usize) -> Option<usize> {
        let b = LIVE.load(Ordering::Acquire);
        let (mut lo, mut hi) = (0usize, COUNT[b].load(Ordering::Relaxed));
        while lo < hi {
            let mid = (lo + hi) / 2;
            let s = STATES[b][mid].load(Ordering::Relaxed);
            if s == state {
                let id = IDS[b][mid].load(Ordering::Relaxed) as usize;
                return (id < ACTIONS).then_some(id);
            }
            if s < state { lo = mid + 1 } else { hi = mid }
        }
        None
    }

    #[inline]
    pub fn hit(state: usize) {
        let b = LIVE.load(Ordering::Acquire);
        let (mut lo, mut hi) = (0usize, COUNT[b].load(Ordering::Relaxed));
        while lo < hi {
            let mid = (lo + hi) / 2;
            let s = STATES[b][mid].load(Ordering::Relaxed);
            if s == state {
                let id = IDS[b][mid].load(Ordering::Relaxed) as usize;
                if id < ACTIONS {
                    HITS[id].fetch_add(1, Ordering::Relaxed);
                    LAST[id].store(frame(), Ordering::Relaxed);
                }
                return;
            }
            if s < state {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
    }
}

// --- Pad fallback --------------------------------------------------------------------------

static HELD: AtomicU32 = AtomicU32::new(0);
static LT: AtomicU32 = AtomicU32::new(0);
static RT: AtomicU32 = AtomicU32::new(0);
static LX: AtomicU32 = AtomicU32::new(0);
static LY: AtomicU32 = AtomicU32::new(0);
/// Bit 0: left stick overridden.
static STICK: AtomicU32 = AtomicU32::new(0);
/// Pad buttons (`1 << writer index`) whose real input is ignored this tick: the ones the host's
/// keyboard stand-in presses for keys the mod handles itself (see [`STAND_IN`]).
static SUPPRESS: AtomicU32 = AtomicU32::new(0);

/// Keys a host may also turn into pad buttons (so its start-up screens work without a
/// controller): (virtual key, pad writer index). While the mod runs and one is held, that pad
/// button is ignored, so the key does only what truekeys.ini says.
pub const STAND_IN: [(u8, u32); 7] = [
    (0x0D, 0x6), // Enter -> A
    (0x08, 0x5), // Backspace -> B
    (b'Y', 0x4), // Y -> Y
    (0x26, 0xC), // Up
    (0x27, 0xD), // Right
    (0x28, 0xE), // Down
    (0x25, 0xF), // Left
];

/// Pad buttons to ignore this tick (`1 << writer index`).
pub fn set_suppress(mask: u32) {
    SUPPRESS.store(mask, Ordering::Relaxed);
}

/// The mod is on: stand-in keys are dropped from the pad (checked live in the pad writer).
static TAKE_KEYS: AtomicU32 = AtomicU32::new(0);

/// The mod is on and `host_pad = ignore` (or `auto` with the keyboard and mouse in use):
/// everything the host writes to the pad (buttons, triggers, sticks) is dropped; only the mod's
/// own pad inputs count.
static DROP_HOST_PAD: AtomicU32 = AtomicU32::new(0);

pub fn set_drop_host_pad(on: bool) {
    DROP_HOST_PAD.store(on as u32, Ordering::Relaxed);
}

fn host_pad_dropped() -> bool {
    DROP_HOST_PAD.load(Ordering::Relaxed) != 0
}

/// The host wrote pad input since the step last asked: a button down that isn't a held key's
/// stand-in, or a trigger or stick past [`HOST_PAD_FAR`]. For `host_pad = auto` (device.rs).
static HOST_PAD_SEEN: AtomicU32 = AtomicU32::new(0);
/// How far a trigger or stick must be for that: past a worn stick's drift and a resting trigger.
const HOST_PAD_FAR: f32 = 0.5;

fn host_pad_seen() {
    HOST_PAD_SEEN.store(1, Ordering::Relaxed);
}

/// The host itself presses a pad's button for the player (Darner answers the start screen): the
/// actions have to be on their controller buttons for it, whether the window is in front or not.
static HOST_PRESSES: AtomicU32 = AtomicU32::new(0);

pub fn host_presses() {
    HOST_PRESSES.store(1, Ordering::Relaxed);
}

pub fn take_host_presses() -> bool {
    HOST_PRESSES.swap(0, Ordering::Relaxed) != 0
}

pub fn take_host_pad_seen() -> bool {
    HOST_PAD_SEEN.swap(0, Ordering::Relaxed) != 0
}

pub fn set_take_keys(on: bool) {
    TAKE_KEYS.store(on as u32, Ordering::Relaxed);
}

/// Whether the keyboard key a host turns into pad button `index` is down right now (checked at
/// the moment the game reads the pad, so even the first frame of a tap is caught).
fn stand_in_down(index: u32) -> bool {
    STAND_IN.iter().any(|&(vk, i)| i == index && host::os::async_key_down(i32::from(vk)))
}

/// Pad inputs for this tick: button bits (`1 << writer index`), triggers, left stick (if any).
pub fn set_pad(buttons: u32, lt: f32, rt: f32, stick: Option<(f32, f32)>) {
    HELD.store(buttons, Ordering::Relaxed);
    LT.store(lt.to_bits(), Ordering::Relaxed);
    RT.store(rt.to_bits(), Ordering::Relaxed);
    match stick {
        Some((x, y)) => {
            LX.store(x.to_bits(), Ordering::Relaxed);
            LY.store(y.to_bits(), Ordering::Relaxed);
            STICK.store(1, Ordering::Relaxed);
        }
        None => STICK.store(0, Ordering::Relaxed),
    }
}

fn f(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

pub(crate) unsafe extern "system" fn write_button(device: *mut u8, index: u32, raw: u32) {
    let base = BASE.load(Ordering::Relaxed);
    let held = index < 32 && HELD.load(Ordering::Relaxed) & (1 << index) != 0;
    let suppressed = index < 32
        && (SUPPRESS.load(Ordering::Relaxed) & (1 << index) != 0
            || (raw != 0 && TAKE_KEYS.load(Ordering::Relaxed) != 0 && stand_in_down(index)));
    if raw != 0 && !suppressed {
        host_pad_seen();
    }
    let raw = if suppressed || host_pad_dropped() { 0 } else { raw };
    let w: unsafe extern "system" fn(*mut u8, u32, u32) = core::mem::transmute(base + WRITE_BUTTON as usize);
    w(device, index, if held { 1 } else { raw });
}

unsafe fn trigger(device: *mut u8, axis: u32, raw: f32, dz: f32, limit: f32, add: f32) {
    let base = BASE.load(Ordering::Relaxed);
    let w: unsafe extern "system" fn(*mut u8, u32, f32, f32, f32) = core::mem::transmute(base + WRITE_TRIGGER as usize);
    if raw > HOST_PAD_FAR {
        host_pad_seen();
    }
    let raw = if host_pad_dropped() { 0.0 } else { raw };
    w(device, axis, if add > raw { add } else { raw }, dz, limit);
}

pub(crate) unsafe extern "system" fn write_left_trigger(device: *mut u8, axis: u32, raw: f32, dz: f32, limit: f32) {
    trigger(device, axis, raw, dz, limit, f(&LT));
}

pub(crate) unsafe extern "system" fn write_right_trigger(device: *mut u8, axis: u32, raw: f32, dz: f32, limit: f32) {
    trigger(device, axis, raw, dz, limit, f(&RT));
}

pub(crate) unsafe extern "system" fn write_left_stick(device: *mut u8, x: f32, y: f32) {
    let base = BASE.load(Ordering::Relaxed);
    if x.abs() > HOST_PAD_FAR || y.abs() > HOST_PAD_FAR {
        host_pad_seen();
    }
    // `pad:` stick values go in as they are: + down (pad:LS_UP leans a bike forward; tried in game).
    let (x, y) = if STICK.load(Ordering::Relaxed) != 0 {
        (f(&LX), f(&LY))
    } else if host_pad_dropped() {
        (0.0, 0.0)
    } else {
        (x, y)
    };
    let w: unsafe extern "system" fn(*mut u8, f32, f32) = core::mem::transmute(base + WRITE_LEFT_STICK as usize);
    w(device, x, y);
}

/// The mod's per-frame step. It runs right after the game's input update ([`input_update`]): once
/// per game frame, on every host, before the game's code reads this frame's actions. The game
/// keeps each action's value now and last frame, and a press is "just pressed" for the one frame
/// where they differ, so the step has to run exactly once per frame: run less often, a press stays
/// "just pressed" for several frames (a crouch or a tab toggled twice: no effect); more often, the
/// game misses it.
///
/// It used to run from the pad update, which the game calls from inside the input update only when
/// a pad is there: larp has a stand-in pad, but PengVIn, dilih and VODKA with its keyboard mode
/// off have none, so the step fell back to the slower, irregular paths below (2 to 75 steps a
/// second instead of one a frame) and taps and clicks went missing on some machines and not on
/// others. The pad update and the fallbacks still run it when the input update's hook can't go in.
static FRAME_HOOK: AtomicUsize = AtomicUsize::new(0);

pub fn set_frame_hook(f: Option<fn()>) {
    FRAME_HOOK.store(f.map_or(0, |f| f as usize), Ordering::Release);
}

/// The game's input update (it polls the devices, the pad update among them, moves the input clock
/// and takes the queued key events) and its one call, from the game's update.
const INPUT_UPDATE: u32 = 0x041C_B8E0;
const INPUT_UPDATE_CALL: u32 = 0x0223_303A;

/// When the input update last ran the step (µs).
static INPUT_STEP_US: AtomicU64 = AtomicU64::new(0);
/// Steps per source since the last report: the input update, the pad update.
pub static INPUT_STEPS: AtomicU32 = AtomicU32::new(0);
pub static PAD_STEPS: AtomicU32 = AtomicU32::new(0);

fn run_step(hook: usize) {
    // SAFETY: FRAME_HOOK only ever holds a `fn()` (set_frame_hook).
    let f: fn() = unsafe { core::mem::transmute(hook) };
    f();
}

/// Whether the input update ran the step lately (then nothing else does).
fn input_driven(now: u64) -> bool {
    now.saturating_sub(INPUT_STEP_US.load(Ordering::Relaxed)) < PAD_QUIET_US
}

unsafe extern "system" fn input_update() {
    let base = BASE.load(Ordering::Relaxed);
    let update: unsafe extern "system" fn() = core::mem::transmute(base + INPUT_UPDATE as usize);
    update();
    let hook = FRAME_HOOK.load(Ordering::Acquire);
    if hook != 0 {
        INPUT_STEP_US.store(host::sys::now_us(), Ordering::Relaxed);
        INPUT_STEPS.fetch_add(1, Ordering::Relaxed);
        run_step(hook);
    }
}

/// When the pad update last ran the step (µs), and when a fallback last did instead.
static PAD_STEP_US: AtomicU64 = AtomicU64::new(0);
static FALLBACK_STEP_US: AtomicU64 = AtomicU64::new(0);
/// Steps the fallbacks ran since the last report.
pub static FALLBACK_STEPS: AtomicU32 = AtomicU32::new(0);
/// Action reads since the last time check (they come by the thousand a frame).
static READS_SKIPPED: AtomicU32 = AtomicU32::new(0);
/// Without a pad update this long, a fallback runs the step.
const PAD_QUIET_US: u64 = 250_000;
/// The game frame the fallback last stepped in (camera::frame).
static FALLBACK_GAME_FRAME: AtomicU32 = AtomicU32::new(0);
/// Should the game's frame number stop moving, the fallback still steps this often.
const FALLBACK_STALL_US: u64 = 100_000;

/// The pad update the step hangs on isn't always called: on PengVIn, loaded into the world, the
/// game can skip it for a whole session (no keys, no mouse; a menu sometimes brings it back).
/// While it is quiet, code the game runs every frame runs the step instead: the gameplay camera's
/// look input (camera.rs) and the game's action reads (menus too: with the step stopped in the
/// pause menu, the Esc that opened it stayed pressed as the menu's back and closed it at once).
///
/// One step per game frame at most: each step moves the actions' "now" into "previous", so a
/// second step inside one frame made a new press read as already held and the game missed it
/// (clicks and taps that worked only now and then).
pub fn fallback_frame() {
    let hook = FRAME_HOOK.load(Ordering::Acquire);
    if hook == 0 {
        return;
    }
    let now = host::sys::now_us();
    if input_driven(now) || now.saturating_sub(PAD_STEP_US.load(Ordering::Relaxed)) < PAD_QUIET_US {
        return;
    }
    // SAFETY: BASE is the mapped supported image (set before the hooks go in).
    let frame = unsafe { crate::camera::frame(BASE.load(Ordering::Relaxed)) };
    let since = now.saturating_sub(FALLBACK_STEP_US.load(Ordering::Relaxed));
    // Only one caller takes this frame (the camera and the reads can be on different threads).
    let last = FALLBACK_GAME_FRAME.load(Ordering::Relaxed);
    if last == frame && since < FALLBACK_STALL_US
        || FALLBACK_GAME_FRAME.compare_exchange(last, frame, Ordering::AcqRel, Ordering::Relaxed).is_err()
    {
        return;
    }
    FALLBACK_STEP_US.store(now, Ordering::Relaxed);
    FALLBACK_STEPS.fetch_add(1, Ordering::Relaxed);
    run_step(hook);
}

/// Right stick set by the mod (the weapon wheel's mouse pointer); used instead of the pad's.
static RSTICK: AtomicU32 = AtomicU32::new(0);
static RX: AtomicU32 = AtomicU32::new(0);
static RY: AtomicU32 = AtomicU32::new(0);

pub fn set_right_stick(stick: Option<(f32, f32)>) {
    match stick {
        Some((x, y)) => {
            RX.store(x.to_bits(), Ordering::Relaxed);
            RY.store(y.to_bits(), Ordering::Relaxed);
            RSTICK.store(1, Ordering::Relaxed);
        }
        None => RSTICK.store(0, Ordering::Relaxed),
    }
}

pub(crate) unsafe extern "system" fn write_right_stick(device: *mut u8, x: f32, y: f32) {
    let hook = FRAME_HOOK.load(Ordering::Acquire);
    let now = host::sys::now_us();
    if hook != 0 && !input_driven(now) {
        PAD_STEP_US.store(now, Ordering::Relaxed);
        PAD_STEPS.fetch_add(1, Ordering::Relaxed);
        run_step(hook);
    }
    let base = BASE.load(Ordering::Relaxed);
    if x.abs() > HOST_PAD_FAR || y.abs() > HOST_PAD_FAR {
        host_pad_seen();
    }
    let (x, y) = if RSTICK.load(Ordering::Relaxed) != 0 {
        (f(&RX), f(&RY))
    } else if host_pad_dropped() {
        (0.0, 0.0)
    } else {
        (x, y)
    };
    let w: unsafe extern "system" fn(*mut u8, f32, f32) = core::mem::transmute(base + WRITE_RIGHT_STICK as usize);
    w(device, x, y);
}

// --- Install / remove ----------------------------------------------------------------------

fn row_sites() -> [CallSite; 2 + ROW_READ_HISTORY.len()] {
    let h = |call_rva| CallSite { call_rva, original_rva: ACTION_ROW_READ, replacement: row_thunk_hist as *const c_void };
    [
        CallSite { call_rva: ROW_READ_CURRENT, original_rva: ACTION_ROW_READ, replacement: row_thunk_now as *const c_void },
        CallSite { call_rva: ROW_READ_PREVIOUS, original_rva: ACTION_ROW_READ, replacement: row_thunk_prev as *const c_void },
        h(ROW_READ_HISTORY[0]),
        h(ROW_READ_HISTORY[1]),
        h(ROW_READ_HISTORY[2]),
        h(ROW_READ_HISTORY[3]),
        h(ROW_READ_HISTORY[4]),
    ]
}

fn digital_sites() -> (alloc::vec::Vec<CallSite>, alloc::vec::Vec<TailJumpSite>) {
    let mut calls: alloc::vec::Vec<CallSite> = DIGITAL_CALLS
        .iter()
        .map(|&call_rva| CallSite { call_rva, original_rva: DIGITAL_PRESS, replacement: digital_press as *const c_void })
        .collect();
    calls.push(CallSite { call_rva: HOLD_WATCH_CALL, original_rva: DIGITAL_PRESS, replacement: digital_press as *const c_void });
    let jumps = DIGITAL_JUMPS
        .iter()
        .map(|&jump_rva| TailJumpSite { jump_rva, original_rva: DIGITAL_PRESS, replacement: digital_press as *const c_void })
        .collect();
    (calls, jumps)
}

/// Whether the hooks are in: before that none of the `write_…` may be called.
pub(crate) fn ready() -> bool {
    BASE.load(Ordering::Acquire) != 0
}

/// What got installed.
#[derive(Clone, Copy, Default)]
pub struct Installed {
    pub rows: bool,
    pub digital: bool,
    pub pad: bool,
    /// The step after the game's input update ([`FRAME_HOOK`]).
    pub input: bool,
    pub nitrous: bool,
}

fn status(r: Result<HookStatus, String>) -> Result<(), String> {
    match r? {
        HookStatus::Installed => Ok(()),
        HookStatus::AlreadyPatched => Err(String::from("already redirected by another mod")),
    }
}

// --- Driver's horn and nitrous -------------------------------------------------------------
//
// Only the car-input update is redirected. The selector's other users (including the
// vehicle ability reader) must keep seeing the original action.
const VEHICLE_ACTION: u32 = 0x0223_4020;
const VEHICLE_FLAG: u32 = 0x053B_65A0;
const PACK_CONTROL: u32 = 0x04EC_3E30;
const BOOST_HELD_READER: usize = 0x052D_2970;
const BOOST_EDGE_READER: u32 = 0x052D_2920;
const SOURCE_FILTER: usize = 0x0A9B_3F50;
const CAR_BOOST: usize = 0x129;
const HORN: usize = 0x0B1;
const HORN_FLAG: u32 = 0x12;

static KEYBOARD_BOOST: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static BOOST_QUERY: crate::vehicle_boost::Query = crate::vehicle_boost::Query::new();
type ReadButton = unsafe extern "system" fn(usize, u32, f32, u32) -> u8;

pub fn set_keyboard_boost(active: bool) {
    KEYBOARD_BOOST.store(active, Ordering::Relaxed);
}

fn boost_thread() -> u32 {
    if !KEYBOARD_BOOST.load(Ordering::Relaxed) { return 0; }
    let addr = host::win::GET_CURRENT_THREAD_ID.get();
    if addr == 0 { return 0; }
    // SAFETY: resolved by the host at startup.
    let id: unsafe extern "system" fn() -> u32 = unsafe { core::mem::transmute(addr) };
    unsafe { id() }
}

unsafe extern "system" fn select_horn(pad: usize, out: *mut usize, kind: u8) -> usize {
    let base = BASE.load(Ordering::Acquire);
    BOOST_QUERY.begin(boost_thread(), kind == 0 && pad == base + PAD_ONE);
    let stock: unsafe extern "system" fn(usize, *mut usize, u8) -> usize =
        core::mem::transmute(base + VEHICLE_ACTION as usize);
    stock(pad, out, kind)
}

// Mirror the game's action-enabled check before asking its normal button reader.
// Doing this in the reader keeps key remaps, aliases and direct action targets working.
unsafe fn button_held(base: usize, id: usize) -> Option<bool> {
    let state = action_state(base, id)?;
    if ((state + 0x88) as *const u8).read() & 2 == 0 { return Some(false); }
    let pressed: ReadButton = core::mem::transmute(base + BOOST_HELD_READER);
    let source = ((base + SOURCE_FILTER) as *const u32).read();
    Some(pressed(state, 0, 0.5, source) != 0)
}

// This flag query only occurs with a nitrous kit and throttle. The stock
// decision allows a horn that was already sounding before acceleration.
// With independent keys a new horn press must also sound while driving.
unsafe extern "system" fn horn_under_throttle(vehicle: usize, flag: u32) -> u8 {
    let base = BASE.load(Ordering::Acquire);
    let thread = boost_thread();
    if flag == HORN_FLAG && BOOST_QUERY.selected(thread) {
        if let (Some(boost), Some(horn)) = (button_held(base, CAR_BOOST), button_held(base, HORN)) {
            if BOOST_QUERY.arm(thread, boost) { return u8::from(horn); }
        }
    }
    let stock: unsafe extern "system" fn(usize, u32) -> u8 = core::mem::transmute(base + VEHICLE_FLAG as usize);
    stock(vehicle, flag)
}

unsafe extern "system" fn boost_held(out: *mut u64, value: u32) {
    let base = BASE.load(Ordering::Acquire);
    let value = BOOST_QUERY.take(boost_thread()).map_or(value, u32::from);
    let stock: unsafe extern "system" fn(*mut u64, u32) = core::mem::transmute(base + PACK_CONTROL as usize);
    stock(out, value)
}

// The alternate path asks for a rising edge, not a held value. Leave its
// mode selection, latching and release rules to the game.
unsafe extern "system" fn boost_pressed(state: usize, row: u32, threshold: f32, source: u32) -> u8 {
    let base = BASE.load(Ordering::Acquire);
    let stock: ReadButton = core::mem::transmute(base + BOOST_EDGE_READER as usize);
    if BOOST_QUERY.take(boost_thread()).is_some() {
        if let Some(boost) = action_state(base, CAR_BOOST) {
            if ((boost + 0x88) as *const u8).read() & 2 == 0 { return 0; }
            return stock(boost, row, threshold, source);
        }
    }
    stock(state, row, threshold, source)
}

unsafe fn install_nitrous(base: usize, size: usize) -> Result<(), String> {
    let entries: &[(usize, &[u8])] = &[
        (VEHICLE_ACTION as usize, &[0x56, 0x48, 0x83, 0xEC, 0x30, 0x41, 0x83, 0xF8, 8]),
        (VEHICLE_FLAG as usize, &[0x56, 0x48, 0x83, 0xEC, 0x20, 0x48]),
        (PACK_CONTROL as usize, &[0x89, 0x11, 0xC7, 0x41, 4, 1]),
        (BOOST_HELD_READER, &[0x48, 0x83, 0xEC, 0x38, 0xC5, 0xF8]),
        (BOOST_EDGE_READER as usize, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30]),
    ];
    if SOURCE_FILTER + 4 > size || host::win::GET_CURRENT_THREAD_ID.get() == 0 {
        return Err(String::from("vehicle controls unavailable"));
    }
    for &(offset, entry) in entries {
        if offset + entry.len() > size || core::slice::from_raw_parts((base + offset) as *const u8, entry.len()) != entry {
            return Err(String::from("unexpected vehicle controls"));
        }
    }
    let sites = [
        CallSite { call_rva: 0x0382_225E, original_rva: VEHICLE_ACTION, replacement: select_horn as *const c_void },
        CallSite { call_rva: 0x0382_2418, original_rva: VEHICLE_FLAG, replacement: horn_under_throttle as *const c_void },
        CallSite { call_rva: 0x0382_24EF, original_rva: PACK_CONTROL, replacement: boost_held as *const c_void },
        CallSite { call_rva: 0x0382_2699, original_rva: BOOST_EDGE_READER, replacement: boost_pressed as *const c_void },
    ];
    status(redirect_with_tail_jumps(base, size, &sites, &[]))
}

/// Installs the hook groups independently; reports failures in `notes`.
pub fn install(base: usize, size: usize, notes: &mut alloc::vec::Vec<String>) -> Installed {
    BASE.store(base, Ordering::Release);
    publish(&[]);
    let mut done = Installed::default();
    // SAFETY: base..base+size is the mapped supported image; every site is checked byte for byte
    // against its stock `call rel32` / `jmp rel32` before anything is written.
    unsafe {
        match status(redirect_with_tail_jumps(base, size, &row_sites(), &[])) {
            Ok(()) => done.rows = true,
            Err(e) => notes.push(alloc::format!("action value hooks: {e}")),
        }
        let (calls, jumps) = digital_sites();
        match status(redirect_with_tail_jumps(base, size, &calls, &jumps)) {
            Ok(()) => done.digital = true,
            Err(e) => notes.push(alloc::format!("pressed-bit hooks: {e}")),
        }
        // (Darner: the game's function with these calls is Darner's own, which calls the four `write_…` itself: [`crate::darner_pad`].)
        done.pad = true;
        if let Err(e) = install_nitrous(base, size) {
            notes.push(alloc::format!("vehicle boost hooks: {e}"));
        } else {
            done.nitrous = true;
        }
        let input = [CallSite { call_rva: INPUT_UPDATE_CALL, original_rva: INPUT_UPDATE, replacement: input_update as *const c_void }];
        match status(redirect_with_tail_jumps(base, size, &input, &[])) {
            Ok(()) => done.input = true,
            Err(e) => notes.push(alloc::format!("input update hook (the per-frame step falls back to the pad update): {e}")),
        }
    }
    done
}

/// The source of the action's first binding, as a real press puts it into a row (`source << 8 | 1`;
/// RB 0x300b -> 0x00300b01). `None`: the action has no list of bindings. (From Badjo's patch.)
///
/// # Safety
/// `action` is a live action object, as from [`action_state`] (state - 0xD0).
pub unsafe fn binding_source(action: usize) -> Option<u32> {
    let m = ((action + 0x10) as *const usize).read_unaligned();
    let list = if m > 0x10000 { ((m + 0x10) as *const usize).read_unaligned() } else { 0 };
    let entry = if list > 0x10000 { ((list + 8) as *const usize).read_unaligned() } else { 0 };
    (entry > 0x10000).then(|| ((entry as *const u32).read_unaligned() << 8) | 1)
}

/// The action object's state (`action+0xD0`) for action `id` in the player's pad, if the
/// current control scheme binds it.
pub unsafe fn action_state(base: usize, id: usize) -> Option<usize> {
    action_state_in(base, PAD_ONE, id)
}

/// The player's control (its mapper at +0x2C0 is the one native keys bind into).
pub const PAD_ONE: usize = 0x0AB7_78D0;

/// [`action_state`] in the control object at `pad_rva`.
pub unsafe fn action_state_in(base: usize, pad_rva: usize, id: usize) -> Option<usize> {
    const RESOLVE_ACTION: usize = 0x0501_BDD0;
    let pad = (base + pad_rva) as *const u8;
    let binding = 0x2A50 + 4 * id;
    let actions = pad.add(0x308).cast::<*const u8>().read_unaligned();
    let scheme = pad.add(0x2A45).read();
    let index = pad.add(binding).cast::<u16>().read_unaligned();
    let binding_scheme = pad.add(binding + 2).read();
    if actions.is_null() || index == 0 || binding_scheme == 0 {
        return None;
    }
    let resolve: unsafe extern "system" fn(*const u8, u8, u16, u8) -> *const u8 = core::mem::transmute(base + RESOLVE_ACTION);
    let a = resolve(actions, scheme, index, binding_scheme);
    // No check of `action+0x158` bit 1 here: it drops out now and then (ATTACK, AIM in the first
    // test), and the game's own enable check after the row read still applies.
    (!a.is_null()).then(|| a as usize + 0xD0)
}

// --- Mapper per-source lookups (srclookup.rs: the wheel's LB-only mappings) ---------------------------------

/// The world map's camera fetch (worldmap.rs), if the map's functions are the supported build's.
/// A host's own map mouse on the same two calls (larp's) is taken over: both would move the map's
/// cursor. Returns how many calls were taken from another mod.
pub fn install_map(base: usize, size: usize) -> Result<usize, String> {
    if !crate::worldmap::functions_match(base, size) {
        return Err(String::from("the map's functions are not the supported build's"));
    }
    crate::worldmap::set_base(base);
    // SAFETY: each site must be a `call rel32`; our replacements call the stock functions.
    unsafe { host::hooks::redirect_or_take(base, size, &crate::worldmap::sites()) }
}

pub fn install_lookup(base: usize, size: usize) -> Result<(), String> {
    crate::srclookup::set_base(base);
    // SAFETY: every site is checked byte for byte against its stock `call rel32` first.
    unsafe { status(redirect_with_tail_jumps(base, size, &crate::srclookup::sites(), &[])) }
}

/// The native mouse look (camera.rs): the two look-input call sites.
pub fn install_look(base: usize, size: usize) -> Result<(), String> {
    crate::camera::set_look_base(base);
    // SAFETY: both sites are checked byte for byte against their stock `call rel32` first.
    unsafe { status(redirect_with_tail_jumps(base, size, &crate::camera::look_sites(), &[])) }
}

/// The vehicle camera's auto-center (camera.rs): its one call site. A host's own hook on the
/// same call (larp's auto-center switch) is taken over: ours does that work. Returns how many calls
/// were taken from another mod.
pub fn install_auto_center(base: usize, size: usize) -> Result<usize, String> {
    if !crate::camera::auto_center_matches(base) {
        return Err(String::from("the auto-center update is not the supported build's"));
    }
    let sites = crate::camera::auto_center_sites(base);
    // SAFETY: the site must be a `call rel32`; our replacement calls the stock function.
    unsafe { host::hooks::redirect_or_take(base, size, &sites) }
}

// --- Minigame detection -----------------------------------------------------------------
// The lockpick minigames (slim jim, hotwire, snap gun) read the LOCKPICK_* / SNAPGUN_* stick
// actions; any read of one of them stamps the frame, so the step knows a minigame is open (mouse = virtual right stick).
pub static MINIGAME_STATES: [AtomicUsize; 8] = [const { AtomicUsize::new(0) }; 8];
pub static MEDITATION_STATES: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
pub static MEDITATION_FRAME: AtomicU32 = AtomicU32::new(0);
pub static MINIGAME_FRAME: AtomicU32 = AtomicU32::new(0);
/// cable.rs: the state of the action it starts from, and the frame that was last read in.
pub static CABLE_STATE: AtomicUsize = AtomicUsize::new(0);
pub static CABLE_FRAME: AtomicU32 = AtomicU32::new(0);
/// pool.rs: the same for the pool table's modes.
pub static POOL_STATE: AtomicUsize = AtomicUsize::new(0);
pub static POOL_FRAME: AtomicU32 = AtomicU32::new(0);

#[inline(always)]
fn minigame_seen(state: usize) {
    if CABLE_STATE.load(Ordering::Relaxed) == state {
        CABLE_FRAME.store(learn::frame(), Ordering::Relaxed);
    }
    if POOL_STATE.load(Ordering::Relaxed) == state {
        POOL_FRAME.store(learn::frame(), Ordering::Relaxed);
    }
    if MEDITATION_STATES.iter().any(|s| s.load(Ordering::Relaxed) == state) {
        MEDITATION_FRAME.store(learn::frame(), Ordering::Relaxed);
    }
    for s in &MINIGAME_STATES {
        if s.load(Ordering::Relaxed) == state {
            MINIGAME_FRAME.store(learn::frame(), Ordering::Relaxed);
            return;
        }
    }
}
