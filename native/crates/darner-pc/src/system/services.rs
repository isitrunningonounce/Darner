//! The game's own small functions for the system's services, replaced one by one ("The services" in docs/PC_SYSTEM.md).
//!
//! A hundred and sixty of them each asked a helper for an object of the console's and called one of its methods. Those the game needs are ours
//! now; the helper finds nothing for the others, which they take as "not here". The library for the console's online service, which is part of
//! the game, is never begun.
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use windows::Win32::Foundation::{E_NOTIMPL, S_OK};
use windows::core::HRESULT;
use windows_sys::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;

use super::tasks::lock;
use super::{Game, game, put, saves, tasks, title, user};

/// The ways these functions begin: `mov rax, rsp`, one or two registers kept, room on the stack.
const R30: &[u8] = &[0x48, 0x8B, 0xC4, 0x57, 0x48, 0x83, 0xEC, 0x30];
const R40: &[u8] = &[0x48, 0x8B, 0xC4, 0x57, 0x48, 0x83, 0xEC, 0x40];
const S40: &[u8] = &[0x48, 0x8B, 0xC4, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x40];
const S50: &[u8] = &[0x48, 0x8B, 0xC4, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x50];
const S70: &[u8] = &[0x48, 0x8B, 0xC4, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x70];
const B20: &[u8] = &[0x40, 0x53, 0x48, 0x83, 0xEC, 0x20];
const B30: &[u8] = &[0x40, 0x53, 0x48, 0x83, 0xEC, 0x30];
const D30: &[u8] = &[0x40, 0x57, 0x48, 0x83, 0xEC, 0x30];
const BD0: &[u8] = &[0x40, 0x53, 0x48, 0x81, 0xEC, 0xD0, 0, 0, 0];
const K08: &[u8] = &[0x48, 0x89, 0x5C, 0x24, 0x08];
const K10: &[u8] = &[0x48, 0x89, 0x5C, 0x24, 0x10];
const K20: &[u8] = &[0x48, 0x89, 0x5C, 0x24, 0x20];

/// Where each is in the game's program, how it begins, and what stands in its place.
struct Service {
    rva: usize,
    entry: &'static [u8],
    ours: usize,
}

macro_rules! services {
    ($($rva:literal $entry:ident $ours:path;)+) => {
        fn services() -> Vec<Service> {
            vec![$(Service { rva: $rva, entry: $entry, ours: $ours as *const () as usize },)+]
        }
    };
}

services! {
    // The console's runtime as a whole: its begin and its end, the helper, and the online service's library.
    0x55E_2A70 K08 begun;
    0x55D_CF80 B20 ended;
    0x55D_E048 K08 not_here;
    0x55E_A1B0 K10 not_online;

    0x55D_CAC0 R30 tasks::status;
    0x55D_D794 R40 tasks::create_queue;
    0x55D_D9B0 R40 tasks::next_of_queue;
    0x55D_DA38 B30 tasks::close_queue;
    0x55D_DA98 S40 tasks::end_queue;
    0x55D_DC5C R30 tasks::size;
    0x55D_DCD4 B30 tasks::cancel;
    0x55D_DD30 R30 tasks::run;

    0x55D_CB38 R30 user::again;
    0x55D_CBB0 B30 user::close;
    0x55D_CD58 S40 user::when_changed;
    0x55D_D04C R30 user::id;
    0x55D_D0C4 R30 user::local_id;
    0x55D_E0C8 R30 user::differ;
    0x55D_E140 R30 user::add_async;
    0x55D_E1B8 R30 user::added;
    0x55D_E230 R30 user::by_id;
    0x55D_E2B0 R30 user::by_local_id;
    0x55D_E330 R30 user::is_guest;
    0x55D_E3A8 R30 user::state;
    0x55D_E420 S50 user::name;
    0x55D_E4CC R30 user::age_group;
    0x55D_E548 S50 user::may;
    0x55D_E5F4 S40 user::ask_leave_async;
    0x55D_E690 R30 saves::plain_answer;
    0x55D_E6FC S70 user::token_async;
    0x55D_E7DC R30 tasks::size;
    0x55D_E858 S50 user::token;
    0x55D_E904 R30 user::no_longer;

    0x55D_CA58 R30 title::has;
    0x55D_EB88 K20 title::kind;
    0x55D_D264 D30 title::id;
    0x55E_2E38 R40 title::begin_anew;
    0x55D_D13C R40 title::machine_id;
    0x55D_D1D0 R40 title::device_id;
    0x55D_EAF4 R40 title::sandbox;
    0x55D_EA0C BD0 title::machine;
    0x55D_CDFC R30 title::high_range;
    0x55D_EC88 D30 title::stay_on;
    0x55D_ECF8 B30 title::nothing;
    0x55E_09A0 R40 title::folder;
    0x55E_0A34 D30 title::room;
    0x55E_0E30 R30 title::network;
    0x55D_FFC8 R30 title::package;
    0x55E_0044 B30 title::is_package;
    0x55E_00A4 S50 title::watch_package;
    0x55E_0160 B30 title::nothing;
    0x55E_01C0 R30 title::progress;
    0x55E_0230 S40 title::when_progress;
    0x55E_02D0 S40 title::parts_there;
    0x55E_0684 S40 title::each_package;
    0x55E_0FCC R30 title::store;
    0x55E_1050 B30 title::nothing;
    0x55E_2658 R40 title::licence_async;
    0x55E_26E8 R30 title::licence;
    0x55E_15DC R30 title::is_owned;
    0x55E_164C B30 title::nothing;
    0x55E_2510 S50 title::when_lost;
    0x55E_25C0 R40 title::no_longer;

    0x55D_E988 R30 crate::screenshot::of_the_game;

    0x55D_F210 S40 saves::open_async;
    0x55D_F2B0 R30 saves::opened;
    0x55D_F32C B30 saves::close_store;
    0x55D_F394 R30 saves::room_async;
    0x55D_F410 R30 saves::room;
    0x55D_F48C R40 saves::remove_async;
    0x55D_F518 R30 saves::plain_answer;
    0x55D_F588 S40 saves::slot_info;
    0x55D_F62C R40 saves::each_slot;
    0x55D_F6C0 R40 saves::slot;
    0x55D_F754 B30 saves::close_slot;
    0x55D_F7BC S40 saves::each_part;
    0x55D_F864 S50 saves::read_parts;
    0x55D_F918 S40 saves::read_async;
    0x55D_F9BC S40 saves::parts_read;
    0x55D_FA60 R40 saves::update;
    0x55D_FAF4 B30 saves::close_update;
    0x55D_FB5C S40 saves::write_part;
    0x55D_FC04 R30 saves::write_async;
    0x55D_FC84 R30 saves::plain_answer;
}

/// Where the game's program begins, once its services are ours.
static BASE: AtomicUsize = AtomicUsize::new(0);

pub(super) fn installed() -> bool {
    BASE.load(Relaxed) != 0
}

/// The console's library is not looked for: there is nothing to begin.
extern "system" fn begun(_: usize, _: usize) -> HRESULT {
    S_OK
}
extern "system" fn ended() {}

/// (Everything else of the library's says by itself that it was never begun.)
extern "system" fn not_online(_: usize) -> HRESULT {
    E_NOTIMPL
}

/// In place of the helper. Who asks is said once: a service the game does need belongs in the table.
extern "system" fn not_here(_provider: usize, _interface: usize, out: *mut usize) -> HRESULT {
    static SAID: Mutex<BTreeSet<[usize; 2]>> = Mutex::new(BTreeSet::new());
    let mut up = [std::ptr::null_mut(); 2];
    // SAFETY: room for as many as asked for.
    unsafe { RtlCaptureStackBackTrace(1, 2, up.as_mut_ptr(), std::ptr::null_mut()) };
    let who = up.map(|at| (at as usize).wrapping_sub(BASE.load(Relaxed)));
    if lock(&SAID).insert(who) {
        tracing::info!("the game asks for a service there is none of: +{:x}, asked at +{:x}", who[0], who[1]);
    }
    let _ = put(out, 0);
    E_NOTIMPL
}

/// Those the game does without: where one of them begins otherwise (another program's hook was there first), it stays as it is. Its own way to the
/// console's service finds nothing, which the game takes as "not here".
const SPARED: [usize; 1] = [0x55D_E988];

/// Whether a function begins with a jump to somewhere else: another program's hook (a mod's, an overlay's). None of the game's begins so.
fn hooked(begins: &[u8]) -> bool {
    matches!(begins, [0xE9, ..] | [0xFF, 0x25, ..] | [0x48, 0xB8, ..])
}

/// Ours in place of one of them, at `at`. Another program's hook that was there first goes, for ours needs nothing of what was there: then `true`.
///
/// # Safety
/// As for [`install`].
unsafe fn take(Service { rva, entry, ours }: &Service, at: usize) -> Result<bool, String> {
    // SAFETY: the function's beginning, in mapped code.
    let is = unsafe { std::slice::from_raw_parts(at as *const u8, 16) }.to_vec();
    let theirs = is[..entry.len()] != **entry && hooked(&is) && !SPARED.contains(rva);
    let begins = if theirs { &is[..entry.len()] } else { entry };
    // SAFETY: a function of the build's, whose beginning is compared first; ours has its signature, and nothing of the game runs yet.
    unsafe { darner_loader::replace(at, begins, *ours) }.map_err(|e| format!("the service at +{rva:x}: {e} (it begins {is:02x?})"))?;
    if theirs {
        tracing::warn!("the service at +{rva:x}: another program's hook was there first (it began {is:02x?}); ours is in its place");
    }
    Ok(theirs)
}

/// Before any code of the game's runs. An error stops the start: a part of them ours and a part not is no state to run in.
///
/// # Safety
/// `base` is where the game's program is mapped, of the build this table is for.
pub(super) unsafe fn install(base: usize, of: Game) -> Result<(), String> {
    super::GAME.set(of).map_err(|_| "a second game in one process")?;
    let services = services();
    for service in &services {
        // SAFETY: by this function's contract.
        if let Err(why) = unsafe { take(service, base + service.rva) } {
            if !SPARED.contains(&service.rva) {
                return Err(why);
            }
            tracing::warn!("{why}; the game goes without it: its own photos are not kept");
        }
    }
    BASE.store(base, Relaxed);
    let Game { id, saves, storage, .. } = game();
    tracing::info!("{} services of the system are ours: {id:08X}, saves in {}, files in {}", services.len(), saves.display(), storage.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_place_is_there_once() {
        let services = services();
        let places: BTreeSet<usize> = services.iter().map(|service| service.rva).collect();
        assert_eq!(places.len(), services.len());
        assert!(services.iter().all(|service| service.entry.len() >= 5 && service.ours != 0));
        assert!(SPARED.iter().all(|rva| places.contains(rva)));
    }

    /// `HUSTLER_TEST_PROGRAM=<the game's exe>`: each begins as the table says, and is a function's beginning.
    #[test]
    #[ignore = "needs the game's program"]
    fn the_table_is_the_programs() {
        let file = std::fs::read(std::env::var_os("HUSTLER_TEST_PROGRAM").expect("HUSTLER_TEST_PROGRAM")).unwrap();
        let info = darner_pe::ImageInfo::parse(&file).unwrap();
        for Service { rva, entry, .. } in services() {
            let section = info.sections.iter().find(|s| (s.rva..s.rva + s.virtual_size).contains(&(rva as u32))).unwrap();
            let at = section.file_offset as usize + rva - section.rva as usize;
            assert_eq!(&file[at..at + entry.len()], entry, "+{rva:x}");
            assert!(matches!(file[at - 1], 0xCC | 0xC3), "+{rva:x} is no beginning");
        }
    }

    /// A mod's hook, or an overlay's, at one of them does not keep the game from starting. Other code does: that is another build's.
    #[test]
    fn a_hook_that_was_there_first_goes() {
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
        extern "system" fn seven() -> u32 {
            7
        }
        // SAFETY: a page of our own, which stays.
        let page = unsafe { VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as usize;
        assert_ne!(page, 0);
        let holds = |code: [u8; 16]| {
            // SAFETY: the page has room for them, and nobody runs it now.
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len()) };
        };
        // SAFETY: the same page.
        let is = || unsafe { std::slice::from_raw_parts(page as *const u8, 16) }.to_vec();
        // SAFETY: no function of the game's, but one of ours that nobody runs meanwhile.
        let take = |rva| unsafe { super::take(&Service { rva, entry: S70, ours: seven as *const () as usize }, page) };
        // SAFETY: the function that is there once ours has its place.
        let run: extern "system" fn() -> u32 = unsafe { std::mem::transmute(page) };

        let hook = [0xE9, 0xFF, 0x18, 0xA0, 0xFA, 0x90, 0x90, 0x90, 0x90, 0x48, 0xC7, 0x40, 0xF0, 0xFE, 0xFF, 0xFF];
        holds(hook);
        assert_eq!((take(0x55D_E6FC), run()), (Ok(true), 7));
        let mut own = hook;
        own[..S70.len()].copy_from_slice(S70);
        holds(own);
        assert_eq!((take(0x55D_E6FC), run()), (Ok(false), 7));
        for (rva, code) in [(0x55D_E6FC, [0x90; 16]), (SPARED[0], hook)] {
            holds(code);
            assert!(take(rva).is_err_and(|why| why.contains("it begins")));
            assert_eq!(is(), code);
        }
    }

    #[test]
    fn nothing_is_there_for_the_rest() {
        let mut out = 5;
        assert_eq!((not_here(0, 0, &mut out), out), (E_NOTIMPL, 0));
        assert_eq!(not_here(0, 0, std::ptr::null_mut()), E_NOTIMPL);
        assert_eq!(begun(0, 0), S_OK);
        assert!(not_online(0).is_err());
        ended();
    }
}
