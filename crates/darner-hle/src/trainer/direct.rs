//! Options that call the title's own code directly, where no script function
//! does the job: the story wallet and the title's cheat vehicles. Every place
//! is the one 1.0.2.1 has, and is used only once its code bytes match
//! ([`check`]); a place that doesn't match leaves its options doing nothing.
//! Pointers read out of the title's memory go through `ReadProcessMemory`, so
//! a bad one only fails.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{Ctx, N, Thread, call, ent};

/// The local player's ped (a global the title's code reads everywhere).
const PLAYER_PED: usize = 0xab5_6e38;
/// `(ped id) -> inventory owner`; the story wallet is at +0x198 of it.
const INVENTORY_OWNER: usize = 0x50a_b0d0;
const INVENTORY_OWNER_CODE: &str = "48 83 EC 28 E8 ?? ?? ?? ?? 48 85 C0 74 09 48 8B 40 18 48 83 C4 28 C3";
const WALLET_AT: usize = 0x198;
/// `(wallet, &transaction, kind, amount, reason, &flag)`: a transaction id
/// other than the "none" one back means the money went in.
const ADD_CASH: usize = 0x11f_c930;
const ADD_CASH_CODE: &str = "4D 85 C9 0F 8F ?? ?? ?? ?? 8B 05 41 04 94 09 89 02 C3";
const NO_TRANSACTION: usize = 0xab3_cd80;
const CASH_KIND: u32 = 0x7c40_7083;
const CASH_REASON: u32 = 0xbc94_03c8;
/// The cheat dispatcher; its handler table is found from it (`lea rcx, [table]`
/// 27 bytes in).
const CHEAT_DISPATCH: usize = 0x301_35f0;
const CHEAT_DISPATCH_CODE: &str =
    "8B 01 48 8D 48 F0 48 83 F9 03 73 0C 48 8D 0D ?? ?? ?? ?? 80 34 08 01 C3 48 8D 0D ?? ?? ?? ?? 48 FF 24 C1";
/// A vehicle cheat's handler: `sub rsp, 28h; mov rcx, <model key>; call <spawn>`.
const VEHICLE_CHEAT_CODE: &str = "48 83 EC 28 48 B9 ?? ?? ?? ?? ?? ?? ?? ?? E8";
/// How long a spawned vehicle is looked for near the player.
const SPAWN_LOOK: Duration = Duration::from_secs(10);
const SPAWN_REACH: f32 = 30.0;
/// GET_CLOSEST_VEHICLE's flags as the title's scripts pass them (0 faults).
const CLOSEST_FLAGS: u64 = 70;

/// The amounts the cash actions add.
pub(super) const CASH: [(&str, u64); 3] = [("add_cash_10k", 10_000), ("add_cash_100k", 100_000), ("add_cash_1m", 1_000_000)];
/// How many of the title's cheat vehicles there are (handlers 7 to 15 that
/// spawn one).
pub(super) const VEHICLE_CHEATS: usize = 7;

static CHECKED: AtomicBool = AtomicBool::new(false);
static CASH_OK: AtomicBool = AtomicBool::new(false);
static CHEATS_OK: AtomicBool = AtomicBool::new(false);

/// A vehicle asked for, looked for until it shows up near the player.
pub(super) struct Spawning {
    key: u64,
    until: Instant,
    next: Instant,
}

fn base() -> usize {
    crate::scripthook::base()
}

/// Reads `T` from the title's memory; `None` when it can't be read.
fn read<T: Copy + Default>(at: usize) -> Option<T> {
    if at < 0x10000 {
        return None;
    }
    let mut v = T::default();
    let mut got = 0usize;
    // SAFETY: a read of our own process; a bad address only fails.
    let ok = unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            at as *const _,
            (&raw mut v).cast(),
            size_of::<T>(),
            &mut got,
        )
    };
    (ok != 0 && got == size_of::<T>()).then_some(v)
}

fn plausible(p: usize) -> bool {
    (0x10000..0x7fff_ffff_0000).contains(&p) && p.is_multiple_of(8)
}

/// Whether the image has `pattern` (hex bytes, `??` any) at `rva`.
fn code_at(rva: usize, pattern: &str) -> bool {
    let b = base();
    b != 0
        && pattern.split_whitespace().enumerate().all(|(i, t)| {
            t == "??" || (u8::from_str_radix(t, 16).ok().is_some_and(|want| read::<u8>(b + rva + i) == Some(want)))
        })
}

/// Checks every place once the update is hooked.
fn check() {
    if CHECKED.load(Ordering::Relaxed) || base() == 0 {
        return;
    }
    CHECKED.store(true, Ordering::Relaxed);
    CASH_OK.store(code_at(ADD_CASH, ADD_CASH_CODE) && code_at(INVENTORY_OWNER, INVENTORY_OWNER_CODE), Ordering::Relaxed);
    CHEATS_OK.store(code_at(CHEAT_DISPATCH, CHEAT_DISPATCH_CODE) && spawner().is_some(), Ordering::Relaxed);
    tracing::info!(cash = CASH_OK.load(Ordering::Relaxed), vehicles = CHEATS_OK.load(Ordering::Relaxed), "trainer: direct options");
}

/// The cheat vehicles' model keys and the spawn function they all call
/// (`None` unless at least two handlers agree on it).
fn spawner() -> Option<(usize, [u64; VEHICLE_CHEATS])> {
    let b = base();
    let disp = b + CHEAT_DISPATCH;
    let table = (disp + 31).wrapping_add_signed(read::<i32>(disp + 27)? as isize);
    let size = crate::runtime::image_size(b);
    let mut keys = [0u64; VEHICLE_CHEATS];
    let (mut target, mut n) = (0usize, 0usize);
    for i in 0..16 {
        let h = read::<usize>(table + i * 8)?;
        if h < b || h + 19 > b + size || !code_at(h - b, VEHICLE_CHEAT_CODE) {
            continue;
        }
        let to = (h + 19).wrapping_add_signed(read::<i32>(h + 15)? as isize);
        if target != 0 && to != target {
            return None;
        }
        target = to;
        if n < VEHICLE_CHEATS {
            keys[n] = read::<u64>(h + 6)?;
        }
        n += 1;
    }
    (n >= 2 && target >= b && target < b + size).then_some((target, keys))
}

/// Adds `amount` to the played character's story wallet.
fn add_cash(amount: u64) -> &'static str {
    let b = base();
    let Some(ped) = read::<usize>(b + PLAYER_PED).filter(|&p| plausible(p)) else { return "trainer.done.not_done" };
    let Some(id) = read::<u32>(ped + 0x9c).filter(|id| id & 0x1ffff != 0x1ffff) else { return "trainer.done.not_done" };
    // SAFETY: checked by its code bytes; on the script thread, as the title calls it.
    let owner_of: extern "system" fn(u32) -> usize = unsafe { std::mem::transmute(b + INVENTORY_OWNER) };
    let owner = owner_of(id);
    if !plausible(owner) {
        return "trainer.done.no_wallet";
    }
    let Some(wallet) = read::<usize>(owner + WALLET_AT).filter(|&w| plausible(w)) else { return "trainer.done.no_wallet" };
    let Some(none) = read::<u32>(b + NO_TRANSACTION) else { return "trainer.done.not_done" };
    let (mut done, mut flag) = (none, 0u8);
    // SAFETY: as above.
    let add: extern "system" fn(usize, *mut u32, u32, u64, u32, *mut u8) = unsafe { std::mem::transmute(b + ADD_CASH) };
    add(wallet, &mut done, CASH_KIND, amount, CASH_REASON, &mut flag);
    if done == none { "trainer.done.wallet_refused" } else { "trainer.done.cash_added" }
}

/// An action of this module; `None` when `key` isn't one of them.
pub(super) fn run(t: &mut Thread, key: &str) -> Option<&'static str> {
    if let Some(&(_, amount)) = CASH.iter().find(|(k, _)| *k == key) {
        check();
        return Some(if CASH_OK.load(Ordering::Relaxed) { add_cash(amount) } else { "trainer.done.not_matched" });
    }
    let n: usize = key.strip_prefix("spawn_vehicle_")?.parse().ok()?;
    check();
    if !CHEATS_OK.load(Ordering::Relaxed) {
        return Some("trainer.done.not_matched");
    }
    let Some((spawn, keys)) = spawner() else { return Some("trainer.done.not_matched") };
    let Some(&model) = keys.get(n.wrapping_sub(1)).filter(|k| **k != 0) else { return Some("trainer.done.not_done") };
    // SAFETY: the function every vehicle cheat calls with its model key, found
    // through checked code; on the script thread.
    let spawn: extern "system" fn(u64) = unsafe { std::mem::transmute(spawn) };
    spawn(model);
    let now = Instant::now();
    t.spawning = Some(Spawning { key: model, until: now + SPAWN_LOOK, next: now + Duration::from_millis(300) });
    Some("trainer.done.spawning")
}

/// Each update while a vehicle is asked for: once it is near the player, it
/// is made theirs (not stolen, nothing reported) and they are put in it.
pub(super) fn frame(t: &mut Thread, c: &Ctx, now: Instant) {
    let Some(s) = t.spawning.as_mut() else { return };
    if now < s.next {
        return;
    }
    s.next = now + Duration::from_millis(300);
    let model = |v: [u64; 2]| ent(N::GetEntityModel, v, &[]).map_or(0, |r| r[0]);
    let found = c.veh.filter(|v| model(*v) == s.key).or_else(|| {
        let at = ent(N::GetEntityCoords, c.ped, &[0])?;
        let r = call(N::GetClosestVehicle, &[at[0], at[1], super::f(SPAWN_REACH), 0, CLOSEST_FLAGS])?;
        let v = [r[0], r[1]];
        (v[0] != 0 && model(v) == s.key).then_some(v)
    });
    let Some(v) = found else {
        if now >= s.until {
            t.spawning = None;
            super::note("trainer.done.spawn_not_found".to_owned());
        }
        return;
    };
    ent(N::SetVehicleIsStolen, v, &[0]);
    ent(N::SetVehicleHasBeenOwnedByPlayer, v, &[1]);
    ent(N::SetVehicleInfluencesWantedLevel, v, &[0]);
    call(N::CancelAllPoliceReports, &[]);
    if c.veh != Some(v) {
        call(N::SetPedIntoVehicle, &[c.ped[0], c.ped[1], v[0], v[1], u64::MAX]);
    }
    t.spawning = None;
    super::note("trainer.done.spawned".to_owned());
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_actions_are_named_and_counted() {
        assert_eq!(super::CASH.len(), 3);
        assert_eq!(super::VEHICLE_CHEATS, 7);
        assert!(super::plausible(0x1_4000_0000) && !super::plausible(0x1_4000_0001) && !super::plausible(8));
    }
}
