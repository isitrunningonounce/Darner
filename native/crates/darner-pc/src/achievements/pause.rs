//! Three entries in the game's pause menu, before its Settings row: "Achievements" opens their page ([`super::page`]), "Darner menu" the settings',
//! "Quit game" closes the game with a second press ([`Quits`]): the first one says so over the picture.
//! (Darner's `achievements/pause.rs`, GPL-3.0-or-later.) `DARNER_PAUSE_ENTRIES=0`: none; `achievements`: that one alone; without achievements
//! the other two.
//!
//! Each entry is a copy that the engine's own code makes of the Settings row, with its own memory in place of what it shares with that row and its
//! text key changed to one of ours; the engine's text lookup, looked at on its way in, answers our keys. Two callbacks of the page (pointers in
//! its table) show us its sidebar on the engine's own thread for it. When one of ours is chosen, [`first_look`] keeps the press that confirms it from
//! the game, which would open its Settings.
//!
//! Every function, pointer and table used is compared with the program's before anything is changed ([`layout_ok`]), and whatever is not as
//! expected while copying leaves the menu alone for the rest of the run. Pointers out of the game's memory go through `ReadProcessMemory`: a
//! bad one only fails.

use std::collections::HashSet;

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use darner_input::Look;

use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualProtect, VirtualQuery};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

mod trophy;

const O: Ordering = Ordering::SeqCst;

/// The image size of b99f876b.
const SIZE: usize = 0xB06_D000;
/// The pause landing page's id (at +0x188 of the page object).
const LANDING: u32 = 0xEC21_20BE;
/// The landing page's enter and exit callbacks: their pointer slots, the
/// functions there, and those functions' first bytes.
const SLOTS: [usize; 2] = [0x062F_6DA8, 0x062F_6DB0];
const TARGETS: [usize; 2] = [0x057E_5680, 0x057E_5970];
const TARGET_CODE: [&str; 2] = [
    "41 56 56 57 53 48 83 EC 38 48 89 CF 8B 89 48 01",
    "56 57 48 83 EC 38 48 8B 01 48 8D 7C 24 28 48 89",
];
/// The text lookup `(context, key, flag) -> UTF-8 text`, and the whole
/// instructions the detour moves (`push rsi; push rdi; push rbx; sub rsp, 40h`).
const TEXT: usize = 0x0375_D280;
const TEXT_CODE: &str = "56 57 53 48 83 EC 40 45 31 C9 31 F6";
const TEXT_DISPLACED: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40];
/// Read-only helpers: a page key from an id, the live view of a key, a
/// widget's container, and a focus path's key.
const RESOLVE: usize = 0x0001_9DA0;
const VIEW: usize = 0x0169_DA90;
const CONTAINER: usize = 0x0059_3240;
const PATH_KEY: usize = 0x01A3_F210;
const LOOKUPS: [(usize, &str); 4] = [
    (RESOLVE, "89 0A C3 CC CC CC CC CC CC CC CC CC CC CC CC CC"),
    (VIEW, "56 48 83 EC 30 48 8D 54 24 2C 48 8D 74 24 28 89"),
    (CONTAINER, "56 57 48 83 EC 28 48 8D 7C 24 24 48 89 CE 48 89"),
    (PATH_KEY, "56 57 48 83 EC 28 49 C7 00 00 00 00 00 48 85 D2"),
];
/// Widget code that changes the menu: clone, init, id assignment, child
/// insertion, text refresh and focus flag.
const CLONE: usize = 0x019D_49E0;
const INIT: usize = 0x0195_C2C0;
const ASSIGN_ID: usize = 0x0066_BD60;
const INSERT: usize = 0x0199_8580;
const REFRESH: usize = 0x00B8_51E0;
const SET_FOCUS: usize = 0x0230_B020;
const MUTATION: [(usize, &str); 6] = [
    (CLONE, "56 57 48 83 EC 28 49 8B 00 4C 89 C6 4C 89 4C 24"),
    (INIT, "56 48 83 EC 50 48 8D 54 24 30 48 8D 44 24 2F 4C"),
    (ASSIGN_ID, "41 57 41 56 56 57 55 53 48 83 EC 28 8B A9 34 01"),
    (INSERT, "41 57 41 56 56 57 55 53 48 83 EC 48 44 89 C3 44"),
    (REFRESH, "56 48 83 EC 20 48 89 CE E8 43 00 00 00 48 89 F1"),
    (SET_FOCUS, "56 57 55 53 48 83 EC 28 40 8A 69 40 89 D3 40 38"),
];
/// A button's clone descriptor (the third entry of the button's table).
const DESCRIPTOR: usize = 0x0067_EE90;
/// The global the clone function takes its registry from.
const CLONE_REGISTRY: usize = 0x0697_35F0;
/// Widget and behaviour tables (class identities).
const LIST: usize = 0x0631_AD00;
const BUTTON: usize = 0x0631_0470;
const TEXT_WIDGET: usize = 0x061A_2C90;
const GROUP: usize = 0x061B_9F10;
const FOCUSABLE: usize = 0x061B_9AE0;
const ICON: usize = 0x0619_DBA0;
/// The sidebar list's id, the Settings row's text key and path id.
const PANEL_ID: u32 = 0x2482_E34C;
const SETTINGS_LABEL: u32 = 0x2226_FB22;
const SETTINGS_ID: u32 = 0xFAD7_56AB;
/// The focus path of a sidebar row, up to the sidebar.
const PATH_PREFIX: [u32; 10] = [
    0x770F_1A11, 0x2CAE_0838, 0x0EFA_3D24, 0x8C61_D597, 0xBB74_F894, 0xDE87_BB8C, 0x6316_6C4B, 0xB0E3_0C26,
    0x0632_3067, PANEL_ID,
];
/// Behaviour destructors known to free only their own object.
const RESET_DTOR: usize = 0x0233_4030;
const RESET_DIRECT_DTOR: usize = 0x0233_E060;
const RESET_THUNK: usize = 0x0232_D3E0;
const RESET_LEAF: usize = 0x01B6_D2C0;
const RESET_DTOR_CODE: &str = "56 57 48 83 EC 28 89 D7 48 89 CE E8 A0 93 FF FF 85 FF 74 0D BA 48 00 00 00 48 89 F1 E8 DF 80 A6 02 48 89 F0 48 83 C4 28 5F 5E C3";
const RESET_DIRECT_CODE: &str = "56 57 48 83 EC 28 89 D7 48 89 CE E8 50 F2 82 FF 85 FF 74 0D BA 90 00 00 00 48 89 F1 E8 AF E0 A5 02 48 89 F0 48 83 C4 28 5F 5E C3";
const RESET_THUNK_CODE: &str = "E9 DB FE 83 FF";
const RESET_LEAF_CODE: &str = "48 8D 05 D9 C9 63 04 48 8D 15 6A CA 63 04 4C 8D 05 73 CA 63 04 48 89 01 48 89 51 08 48 8D 15 75 CA 63 04 4C 89 41 10 4C 8D 05 7A CA 63 04 48 89 51 18 48 8D 15 7F CA 63 04 4C 89 41 20 48 89 51 28 C3";

/// Our text keys (no text of the title's has them).
const ACH_LABEL: u32 = 0x4D52_4C41;
const MENU_LABEL: u32 = 0x4452_4E52;
const QUIT_LABEL: u32 = 0x4452_5155;
/// How many times a page is looked at before giving up on it.
const MAX_TRIES: usize = 24;

/// What a confirmed entry asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Achievements,
    DarnerMenu,
    Quit,
}

impl Entry {
    fn label(self) -> u32 {
        match self {
            Entry::Achievements => ACH_LABEL,
            Entry::DarnerMenu => MENU_LABEL,
            Entry::Quit => QUIT_LABEL,
        }
    }
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
static ORIGINAL: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static ORIGINAL_TEXT: AtomicUsize = AtomicUsize::new(0);
/// The landing page now entered (its object), `0` when none.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static TRIES: AtomicUsize = AtomicUsize::new(0);
/// Set after a failed copy: no further change to the menu this run.
static CLONE_DISABLED: AtomicBool = AtomicBool::new(false);
static SCENE: Mutex<Option<Scene>> = Mutex::new(None);
static SAID: AtomicU32 = AtomicU32::new(0);

#[derive(Clone)]
struct FocusRef {
    owner: usize,
    owner_kind: usize,
    set: usize,
    index: usize,
    behaviour: usize,
}

#[derive(Clone)]
struct Row {
    index: usize,
    label: u32,
    node: usize,
    text: usize,
    focus: Vec<FocusRef>,
}

#[derive(Clone)]
struct Scene {
    host: usize,
    panel: usize,
    group: usize,
    rows: Vec<Row>,
}

fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
    if at < 0x10000 || at.checked_add(N).is_none() {
        return None;
    }
    let mut data = [0u8; N];
    let mut got = 0usize;
    // SAFETY: a read of our own process; a bad address only fails.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const c_void, data.as_mut_ptr().cast(), N, &mut got) };
    (ok != 0 && got == N).then_some(data)
}

fn ptr(p: usize, offset: usize) -> Option<usize> {
    read::<8>(p.checked_add(offset)?).map(|x| u64::from_le_bytes(x) as usize)
}

fn word(p: usize, offset: usize) -> Option<u32> {
    read::<4>(p.checked_add(offset)?).map(u32::from_le_bytes)
}

fn half(p: usize, offset: usize) -> Option<u16> {
    read::<2>(p.checked_add(offset)?).map(u16::from_le_bytes)
}

/// The protection of `len` committed bytes at `at` in one region.
fn protection(at: usize, len: usize) -> Option<u32> {
    if at < 0x10000 || len == 0 {
        return None;
    }
    // SAFETY: plain data, filled by VirtualQuery.
    let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a query of our own address space.
    if unsafe { VirtualQuery(at as *const c_void, &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
        return None;
    }
    let start = mbi.BaseAddress as usize;
    if mbi.State != 0x1000 || mbi.Protect & 0x101 != 0 || at.checked_add(len)? > start.checked_add(mbi.RegionSize)? {
        return None;
    }
    Some(mbi.Protect)
}

fn executable(at: usize) -> bool {
    let base = BASE.load(O);
    if base != 0 {
        static CODE: std::sync::OnceLock<Vec<std::ops::Range<usize>>> = std::sync::OnceLock::new();
        if CODE.get_or_init(|| executable_ranges(base, base + SIZE)).iter().any(|r| r.contains(&at)) {
            return true;
        }
    }
    runs(at)
}

/// Whether the system says code may run at `at`. Slow in a large image: it goes over every page
/// from there to the region's end (hundreds of these made the pause menu open 0.1 to 0.3 s late).
fn runs(at: usize) -> bool {
    protection(at, 1).is_some_and(|p| matches!(p & 0xFF, 0x20 | 0x40 | 0x80))
}

/// The parts of `from..to` code may run in, asked once a region.
fn executable_ranges(from: usize, to: usize) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let mut at = from;
    while at < to {
        // SAFETY: plain data, filled by VirtualQuery.
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: a query of our own address space.
        let got = unsafe { VirtualQuery(at as *const c_void, &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>()) };
        let end = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize).min(to);
        if got == 0 || end <= at {
            break;
        }
        if mbi.State == 0x1000 && mbi.Protect & 0x101 == 0 && matches!(mbi.Protect & 0xFF, 0x20 | 0x40 | 0x80) {
            match out.last_mut() {
                Some(last) if last.end == at => last.end = end,
                _ => out.push(at..end),
            }
        }
        at = end;
    }
    out
}

/// Whether `pattern` (hex bytes) is at `at`, in executable memory.
fn code(at: usize, pattern: &str) -> bool {
    executable(at)
        && pattern
            .split_whitespace()
            .enumerate()
            .all(|(i, t)| u8::from_str_radix(t, 16).ok().is_some_and(|want| read::<1>(at + i) == Some([want])))
}

fn in_image(base: usize, p: usize) -> bool {
    p >= base && p - base < SIZE
}

/// A widget's class: its table, as an offset in the image.
fn class(base: usize, p: usize) -> Option<usize> {
    let vt = ptr(p, 0)?;
    if !in_image(base, vt) {
        return None;
    }
    let entry = ptr(vt, 0)?;
    (in_image(base, entry) && executable(entry)).then(|| vt - base)
}

fn helpers_ok(base: usize) -> bool {
    LOOKUPS.iter().chain(MUTATION.iter()).all(|&(rva, c)| code(base + rva, c))
        && [LIST, BUTTON, TEXT_WIDGET, GROUP, FOCUSABLE]
            .iter()
            .all(|rva| (0..4).all(|i| ptr(base + rva, i * 8).is_some_and(|v| in_image(base, v) && executable(v))))
        && ptr(base + BUTTON, 16) == Some(base + DESCRIPTOR)
        && executable(base + DESCRIPTOR)
}

/// Every place this module uses has the bytes b99f876b has.
fn layout_ok(base: usize, size: usize) -> bool {
    // (The Windows program is the console's with sections behind it, so it is larger.)
    size >= SIZE
        && code(base + TEXT, TEXT_CODE)
        && helpers_ok(base)
        && code(base + RESET_LEAF, RESET_LEAF_CODE)
        && (0..SLOTS.len()).all(|i| ptr(base + SLOTS[i], 0) == Some(base + TARGETS[i]) && code(base + TARGETS[i], TARGET_CODE[i]))
}

/// Puts `new` in the pointer slot at `at` if it holds `old`.
fn swap_slot(at: usize, old: usize, new: usize) -> bool {
    if !at.is_multiple_of(8) || ptr(at, 0) != Some(old) {
        return false;
    }
    let mut was = 0u32;
    // SAFETY: an aligned pointer slot of the title's image, checked above.
    unsafe {
        if VirtualProtect(at as *const c_void, 8, 0x04, &mut was) == 0 {
            return false;
        }
        let done = (*(at as *const AtomicUsize)).compare_exchange(old, new, O, O).is_ok();
        let mut ignored = 0u32;
        VirtualProtect(at as *const c_void, 8, was, &mut ignored);
        done
    }
}

/// The program was another one where the entries go, as a mod's changes would make it.
static CHANGED: AtomicBool = AtomicBool::new(false);
/// Neither "Darner menu" nor "Quit game" is wanted.
static ACHIEVEMENTS_ALONE: AtomicBool = AtomicBool::new(false);

/// Whether the entries are missing because of that. (The menu says so.)
pub(crate) fn changed_by_another() -> bool {
    CHANGED.load(O)
}

/// Puts ours in place; without it the game's menu stays as it is.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(crate) unsafe fn install(base: usize) {
    let asked = std::env::var("DARNER_PAUSE_ENTRIES").ok();
    ACHIEVEMENTS_ALONE.store(achievements_alone(asked.as_deref()), O);
    if !entries_on(asked.as_deref()) {
        return tracing::info!("pause menu entries: none (DARNER_PAUSE_ENTRIES=0)");
    }
    if !layout_ok(base, crate::scripthook::image_size(base)) {
        CHANGED.store(true, O);
        return tracing::warn!("pause menu entries: none: the program is another one here, as a mod's changes would make it");
    }
    BASE.store(base, O);
    // SAFETY: the bytes were compared; nothing runs yet.
    if let Err(e) = unsafe { darner_loader::detour(base + TEXT, &TEXT_DISPLACED, &[], text_lookup as TextFn as usize, &ORIGINAL_TEXT) } {
        return tracing::warn!("pause menu entries: none: the text lookup: {e}");
    }
    let hooks = [enter as Callback as usize, exit as Callback as usize];
    for i in 0..SLOTS.len() {
        ORIGINAL[i].store(base + TARGETS[i], O);
    }
    for i in 0..SLOTS.len() {
        if !swap_slot(base + SLOTS[i], base + TARGETS[i], hooks[i]) {
            for j in (0..i).rev() {
                swap_slot(base + SLOTS[j], hooks[j], base + TARGETS[j]);
            }
            // (The lookup stays ours: it only answers keys nobody asks for.)
            return tracing::warn!("pause menu entries: none: the page's callback {i}");
        }
    }
    ENABLED.store(true, O);
    tracing::info!("pause menu entries: ready");
}

type Callback = unsafe extern "system" fn(*mut c_void, usize, usize, usize) -> usize;
type TextFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> *const c_char;

unsafe fn forward(index: usize, p: *mut c_void, a: usize, b: usize, c: usize) -> usize {
    // SAFETY: stored before the slot was changed.
    let f: Callback = unsafe { std::mem::transmute(ORIGINAL[index].load(O)) };
    // SAFETY: the title's own callback, with its arguments.
    unsafe { f(p, a, b, c) }
}

unsafe extern "system" fn enter(p: *mut c_void, a: usize, b: usize, c: usize) -> usize {
    // SAFETY: forwarded as called.
    let result = unsafe { forward(0, p, a, b, c) };
    let page = p as usize;
    if word(page, 0x188) == Some(LANDING) {
        if ACTIVE.swap(page, O) != page {
            TRIES.store(0, O);
            if let Ok(mut s) = SCENE.try_lock() {
                *s = None;
            }
        }
        if read::<1>(page + 0x181).is_some_and(|[ready]| ready != 0) && ENABLED.load(O) {
            // SAFETY: on the title's UI thread, in its page callback.
            unsafe { inspect_page(page) };
        }
    }
    result
}

unsafe extern "system" fn exit(p: *mut c_void, a: usize, b: usize, c: usize) -> usize {
    let page = p as usize;
    if page != 0 && word(page, 0x188) == Some(LANDING) {
        let _ = ACTIVE.compare_exchange(page, 0, O, O);
    }
    // SAFETY: forwarded as called.
    unsafe { forward(1, p, a, b, c) }
}

/// Our texts in the player's language, with a nought at the end; kept for good, for every language that was chosen.
fn label_text(label: u32) -> *const c_char {
    static TEXTS: Mutex<Vec<(&str, &[CString; 3])>> = Mutex::new(Vec::new());
    let of = |key: &str| CString::new(super::text(key).replace('\0', "")).unwrap_or_default();
    let language = darner_core::i18n::language();
    let mut all = TEXTS.lock().unwrap_or_else(PoisonError::into_inner);
    let known = all.iter().find(|(of, _)| *of == language).map(|&(_, texts)| texts);
    let texts = known.unwrap_or_else(|| {
        // (The engine may hold on to them.)
        let texts: &[CString; 3] = Box::leak(Box::new(["achievements.pause_entry", "achievements.pause_menu_entry", "achievements.pause_quit_entry"].map(of)));
        all.push((language, texts));
        texts
    });
    let at = match label {
        ACH_LABEL => 0,
        MENU_LABEL => 1,
        _ => 2,
    };
    texts[at].as_ptr()
}

#[cfg(test)]
pub(crate) fn quit_label() -> String {
    // SAFETY: a text that is kept for good, with a nought at its end.
    unsafe { std::ffi::CStr::from_ptr(label_text(QUIT_LABEL)) }.to_str().unwrap().to_owned()
}

unsafe extern "system" fn text_lookup(ctx: *mut c_void, key: u32, flag: u32) -> *const c_char {
    if matches!(key, ACH_LABEL | MENU_LABEL | QUIT_LABEL) {
        return label_text(key);
    }
    // SAFETY: the detour's copy of the title's function.
    let f: TextFn = unsafe { std::mem::transmute(ORIGINAL_TEXT.load(Ordering::Relaxed)) };
    // SAFETY: the title's arguments.
    unsafe { f(ctx, key, flag) }
}

/// A widget's children (through the title's container cast; UI thread only).
unsafe fn kids(base: usize, node: usize) -> Option<Vec<usize>> {
    class(base, node)?;
    type Convert = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
    // SAFETY: checked in `layout_ok`.
    let convert: Convert = unsafe { std::mem::transmute(base + CONTAINER) };
    // SAFETY: a live widget of a known class, on the UI thread.
    let c = unsafe { convert(node as *mut c_void) } as usize;
    if c == 0 {
        return Some(Vec::new());
    }
    class(base, c)?;
    let n = word(c, 0x16C)? as usize;
    if n > 256 {
        return None;
    }
    if n == 0 {
        return Some(Vec::new());
    }
    let array = ptr(c, 0x170)?;
    (0..n).map(|i| ptr(array, i * 8).filter(|&p| p != 0)).collect()
}

/// The widgets under `root` with their classes (bounded; a malformed tree is `None`).
unsafe fn walk(base: usize, root: usize, limit: usize, depth_limit: usize) -> Option<Vec<(usize, usize)>> {
    let mut todo = vec![(root, 0usize)];
    let mut seen: Vec<(usize, usize)> = Vec::new();
    while let Some((node, depth)) = todo.pop() {
        if seen.iter().any(|&(p, _)| p == node) {
            continue;
        }
        if seen.len() >= limit || depth > depth_limit {
            return None;
        }
        let kind = class(base, node)?;
        // SAFETY: forwarded.
        let children = unsafe { kids(base, node) }?;
        if todo.len() + children.len() > limit {
            return None;
        }
        seen.push((node, kind));
        todo.extend(children.into_iter().rev().map(|p| (p, depth + 1)));
    }
    Some(seen)
}

/// The sidebar list under the live view.
unsafe fn locate_panel(base: usize, root: usize) -> Option<usize> {
    let mut todo = std::collections::VecDeque::from([(root, 0usize)]);
    let mut seen = Vec::new();
    while let Some((node, depth)) = todo.pop_front() {
        if seen.contains(&node) {
            continue;
        }
        if seen.len() >= 768 {
            return None;
        }
        seen.push(node);
        if class(base, node) == Some(LIST) && word(node, 0x134) == Some(PANEL_ID) {
            return Some(node);
        }
        if depth >= 16 {
            continue;
        }
        // SAFETY: forwarded.
        if let Some(children) = unsafe { kids(base, node) } {
            if todo.len() + children.len() > 768 {
                return None;
            }
            todo.extend(children.into_iter().map(|p| (p, depth + 1)));
        }
    }
    None
}

fn own_focus(base: usize, owner: usize, kind: usize) -> Vec<FocusRef> {
    let mut out = Vec::new();
    let Some(set) = ptr(owner, 0x78).filter(|&s| s != 0) else { return out };
    let (Some(arr), Some(n)) = (ptr(set, 0), half(set, 8)) else { return out };
    if arr == 0 || n > 64 {
        return out;
    }
    for i in 0..usize::from(n) {
        if let Some(b) = ptr(arr, 8 * i) {
            if b != 0 && ptr(b, 0) == Some(base + FOCUSABLE) {
                out.push(FocusRef { owner, owner_kind: kind, set, index: i, behaviour: b });
            }
        }
    }
    out
}

/// The landing page's sidebar rows and focus group.
unsafe fn scan(base: usize, host: usize) -> Result<Scene, &'static str> {
    if !helpers_ok(base) {
        return Err("helper code changed");
    }
    type Resolve = unsafe extern "system" fn(u32, *mut u32);
    type Lookup = unsafe extern "system" fn(u32) -> *mut c_void;
    // SAFETY: checked in `helpers_ok`.
    let (resolve, lookup): (Resolve, Lookup) = unsafe { (std::mem::transmute(base + RESOLVE), std::mem::transmute(base + VIEW)) };
    let mut key = 0;
    // SAFETY: the title's read-only lookups, on its UI thread.
    unsafe { resolve(LANDING, &mut key) };
    if key == 0 {
        return Err("page key not resolved");
    }
    // SAFETY: as above.
    let view = unsafe { lookup(key) } as usize;
    if view == 0 {
        return Err("no live view");
    }
    // SAFETY: forwarded.
    let panel = unsafe { locate_panel(base, view) }.ok_or("no sidebar")?;
    // SAFETY: forwarded.
    let children = unsafe { kids(base, panel) }.ok_or("sidebar unreadable")?;
    let mut rows = Vec::new();
    for (index, node) in children.into_iter().enumerate() {
        if class(base, node) != Some(BUTTON) {
            continue;
        }
        // SAFETY: forwarded.
        let sub = unsafe { walk(base, node, 128, 8) }.ok_or("row tree incomplete")?;
        let labels: Vec<u32> = sub.iter().filter_map(|&(p, c)| (c == TEXT_WIDGET).then(|| word(p, 0x198)).flatten()).collect();
        let label = [ACH_LABEL, MENU_LABEL, QUIT_LABEL, SETTINGS_LABEL]
            .into_iter()
            .find(|l| labels.contains(l))
            .unwrap_or_else(|| labels.first().copied().unwrap_or(0));
        let text = sub.iter().find(|&&(p, c)| c == TEXT_WIDGET && word(p, 0x198) == Some(label)).map_or(0, |&(p, _)| p);
        let focus = sub.iter().flat_map(|&(owner, kind)| own_focus(base, owner, kind)).collect();
        rows.push(Row { index, label, node, text, focus });
    }
    if rows.iter().filter(|r| r.label == SETTINGS_LABEL).count() != 1 {
        return Err("Settings row missing or twice");
    }
    let set = ptr(panel, 0x78).ok_or("no behaviour set")?;
    let values = ptr(set, 0).ok_or("no behaviour array")?;
    let n = half(set, 8).ok_or("no behaviour count")? as usize;
    if n == 0 || n > 64 {
        return Err("behaviour count out of bounds");
    }
    let groups: Vec<usize> = (0..n).filter_map(|i| ptr(values, i * 8)).filter(|&p| p != 0 && class(base, p) == Some(GROUP)).collect();
    if groups.len() != 1 {
        return Err("focus group missing or twice");
    }
    Ok(Scene { host, panel, group: groups[0], rows })
}

unsafe fn inspect_page(host: usize) {
    let base = BASE.load(O);
    let Ok(mut current) = SCENE.try_lock() else { return };
    if current.as_ref().is_some_and(|s| s.host == host) {
        return;
    }
    let attempt = TRIES.fetch_add(1, O);
    if attempt >= MAX_TRIES {
        return;
    }
    let began = std::time::Instant::now();
    // SAFETY: on the UI thread (the caller's promise).
    let mut scene = match unsafe { scan(base, host) } {
        Ok(s) => s,
        Err(why) => {
            if attempt + 1 == MAX_TRIES {
                tracing::info!(why, "pause menu entries: page not readable");
            }
            return;
        }
    };
    for &label in wanted(super::kept(), ACHIEVEMENTS_ALONE.load(O)) {
        if scene.rows.iter().any(|r| r.label == label) || CLONE_DISABLED.load(O) {
            continue;
        }
        // SAFETY: as above.
        let added = unsafe { add_entry(base, &scene, label) };
        match added.and_then(|()| unsafe { scan(base, host) }.map_err(String::from)) {
            Ok(fresh) => scene = fresh,
            Err(why) => {
                tracing::warn!(why, "pause menu entries: not added");
                CLONE_DISABLED.store(true, O);
                break;
            }
        }
    }
    if SAID.fetch_add(1, O) < 4 {
        tracing::info!(rows = scene.rows.len(), ms = began.elapsed().as_secs_f32() * 1000.0, "pause menu entries: page read");
    }
    *current = Some(scene);
}

fn row_is_live(base: usize, scene: &Scene, r: &Row) -> bool {
    let Some(count) = word(scene.panel, 0x16C) else { return false };
    let Some(arr) = ptr(scene.panel, 0x170) else { return false };
    count <= 256
        && r.index < count as usize
        && ptr(arr, r.index * 8) == Some(r.node)
        && ptr(r.node, 0) == Some(base + BUTTON)
        && r.text != 0
        && ptr(r.text, 0) == Some(base + TEXT_WIDGET)
        && word(r.text, 0x198) == Some(r.label)
}

/// A focus behaviour's flags, read twice around to refuse a torn sample.
fn sample_flag(base: usize, f: &FocusRef) -> Option<[u8; 2]> {
    if ptr(f.owner, 0) != Some(base + f.owner_kind) || ptr(f.owner, 0x78) != Some(f.set) {
        return None;
    }
    let count = half(f.set, 8)? as usize;
    if count > 64 || f.index >= count {
        return None;
    }
    let array = ptr(f.set, 0)?;
    if ptr(array, f.index * 8) != Some(f.behaviour) || ptr(f.behaviour, 0) != Some(base + FOCUSABLE) {
        return None;
    }
    let bytes = read::<2>(f.behaviour + 0x40)?;
    (ptr(f.behaviour, 0) == Some(base + FOCUSABLE) && ptr(array, f.index * 8) == Some(f.behaviour)).then_some(bytes)
}

// --- Copying the Settings row ------------------------------------------------

#[derive(Clone, Copy)]
enum Alias {
    /// Shared with the stock row: the copy is refused.
    Reject,
    /// Shared: cleared in the copy (the copy makes its own on use).
    Clear,
    /// Shared array: cleared with its count at the given offset.
    ClearArray(usize),
}

struct Owned {
    address: usize,
    owner: usize,
    offset: usize,
    value: usize,
    policy: Alias,
}

struct Tree {
    nodes: Vec<(usize, usize)>,
    identities: HashSet<usize>,
    slots: Vec<Owned>,
    keys: Vec<(usize, usize)>,
    description: Vec<usize>,
}

fn add_owned(tree: &mut Tree, p: usize, offset: usize, policy: Alias) -> Result<(), String> {
    let address = p.checked_add(offset).ok_or("overflow")?;
    let value = ptr(address, 0).ok_or_else(|| format!("field +{offset:#x} unreadable"))?;
    tree.slots.push(Owned { address, owner: p, offset, value, policy });
    Ok(())
}

fn reset_only_behaviour(base: usize, kind: usize) -> bool {
    if kind >= SIZE || !code(base + RESET_LEAF, RESET_LEAF_CODE) {
        return false;
    }
    match ptr(base + kind, 0) {
        Some(d) if d == base + RESET_DTOR => code(d, RESET_DTOR_CODE) && code(base + RESET_THUNK, RESET_THUNK_CODE),
        Some(d) if d == base + RESET_DIRECT_DTOR => code(d, RESET_DIRECT_CODE),
        _ => false,
    }
}

/// Every widget, behaviour and owned field of a row, by the audited classes.
unsafe fn inventory(base: usize, root: usize) -> Result<Tree, String> {
    use Alias::*;
    // SAFETY: forwarded.
    let nodes = unsafe { walk(base, root, 128, 8) }.ok_or("incomplete widget tree")?;
    let mut tree = Tree { nodes: nodes.clone(), identities: HashSet::new(), slots: Vec::new(), keys: Vec::new(), description: Vec::new() };
    for &(node, kind) in &nodes {
        if !tree.identities.insert(node) {
            return Err("widget twice".into());
        }
        tree.description.push(kind);
        for off in [0x78, 0x90, 0xB8, 0xE8, 0xF0, 0xF8, 0x100, 0x140] {
            add_owned(&mut tree, node, off, Reject)?;
        }
        tree.keys.push((node + 0x80, ptr(node, 0x80).ok_or("widget key unreadable")?));
        match kind {
            BUTTON | ICON => {}
            TEXT_WIDGET => {
                for off in [0x168, 0x1B8] {
                    add_owned(&mut tree, node, off, Reject)?;
                }
                for off in [0x190, 0x1B0] {
                    add_owned(&mut tree, node, off, Clear)?;
                }
            }
            0x0631_00A0 => {
                add_owned(&mut tree, node, 0x1C8, ClearArray(0x1C0))?;
                add_owned(&mut tree, node, 0x1D8, ClearArray(0x1D0))?;
            }
            0x061A_0F90 => {
                for off in [0x168, 0x170, 0x178] {
                    add_owned(&mut tree, node, off, Clear)?;
                }
            }
            0x061A_7660 => {
                for off in [0x168, 0x170] {
                    add_owned(&mut tree, node, off, Clear)?;
                }
            }
            _ => return Err(format!("widget class {kind:#x} not audited")),
        }
        type Convert = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
        // SAFETY: checked in `layout_ok`; on the UI thread.
        let convert: Convert = unsafe { std::mem::transmute(base + CONTAINER) };
        // SAFETY: a live widget of an audited class.
        let c = unsafe { convert(node as *mut c_void) } as usize;
        if c != 0 {
            if class(base, c).is_none() {
                return Err("container class unreadable".into());
            }
            for off in [0x160, 0x170, 0x1B0] {
                add_owned(&mut tree, c, off, Reject)?;
            }
        }
        let set = ptr(node, 0x78).ok_or("behaviour set unreadable")?;
        if set == 0 {
            continue;
        }
        if !tree.identities.insert(set) {
            return Err("behaviour set shared in the row".into());
        }
        add_owned(&mut tree, set, 0, Reject)?;
        let array = ptr(set, 0).ok_or("behaviour array unreadable")?;
        let count = half(set, 8).ok_or("behaviour count unreadable")? as usize;
        if count > 64 {
            return Err("behaviour count out of bounds".into());
        }
        if count == 0 {
            continue;
        }
        if array == 0 || !tree.identities.insert(array) {
            return Err("behaviour array shared or missing".into());
        }
        for i in 0..count {
            let b = ptr(array, i * 8).ok_or("behaviour unreadable")?;
            if b == 0 {
                continue;
            }
            if !tree.identities.insert(b) {
                return Err("behaviour shared in the row".into());
            }
            let k = class(base, b).ok_or("behaviour class unreadable")?;
            tree.description.push(k);
            match k {
                FOCUSABLE => {}
                k if reset_only_behaviour(base, k) => {}
                0x061B_ED90 => {
                    add_owned(&mut tree, b, 0x80, Clear)?;
                    for off in [0x60, 0x68, 0x70] {
                        add_owned(&mut tree, b, off, Reject)?;
                    }
                }
                0x061B_D1E0 => {
                    for off in [0x80, 0x1C0] {
                        add_owned(&mut tree, b, off, Clear)?;
                    }
                    add_owned(&mut tree, b, 0xB8, Reject)?;
                }
                0x061B_0380 => add_owned(&mut tree, b, 0x50, Clear)?,
                0x061A_9EF0 => add_owned(&mut tree, b, 0x70, Reject)?,
                0x061B_3B00 => add_owned(&mut tree, b, 0x150, Clear)?,
                _ => return Err(format!("behaviour class {k:#x} not audited")),
            }
        }
    }
    Ok(tree)
}

fn replace_word(at: usize, old: usize, new: usize) -> bool {
    replace(at, &(old as u64).to_le_bytes(), &(new as u64).to_le_bytes())
}

fn replace_u32(at: usize, old: u32, new: u32) -> bool {
    replace(at, &old.to_le_bytes(), &new.to_le_bytes())
}

fn replace(at: usize, old: &[u8], new: &[u8]) -> bool {
    let mut now = [0u8; 8];
    let now = &mut now[..old.len()];
    let mut got = 0usize;
    // SAFETY: reads and writes of our own process (heap objects of the title's
    // widgets); a bad address only fails.
    unsafe {
        if ReadProcessMemory(GetCurrentProcess(), at as *const c_void, now.as_mut_ptr().cast(), old.len(), &mut got) == 0
            || now != old
        {
            return false;
        }
        let mut written = 0usize;
        WriteProcessMemory(GetCurrentProcess(), at as *const c_void, new.as_ptr().cast(), new.len(), &mut written) != 0
            && written == new.len()
    }
}

/// Clears in the copy what it shares with the stock row; refuses a copy that
/// shares anything not known to be safe to clear.
fn separate(base: usize, stock: &Tree, copy: &Tree) -> Result<usize, String> {
    use Alias::*;
    if stock.description != copy.description || stock.nodes.len() != copy.nodes.len() {
        return Err("copy differs from the stock row".into());
    }
    if !stock.identities.is_disjoint(&copy.identities) {
        return Err("copy shares an object with the stock row".into());
    }
    let mut owned = stock.identities.clone();
    owned.extend(stock.slots.iter().filter_map(|f| (f.value != 0).then_some(f.value)));
    let mut edits: Vec<(usize, usize)> = Vec::new();
    for f in &copy.slots {
        if f.value == 0 || !owned.contains(&f.value) {
            continue;
        }
        match f.policy {
            Reject => {
                let owner = ptr(f.owner, 0).filter(|&p| in_image(base, p)).map(|p| p - base);
                return Err(format!("copy shares a protected field +{:#x} (class {owner:x?})", f.offset));
            }
            Clear => edits.push((f.address, f.value)),
            ClearArray(count_at) => {
                let object = f.address.checked_sub(count_at + 8).ok_or("bad array field")?;
                let count_addr = object.checked_add(count_at).ok_or("bad count field")?;
                edits.push((count_addr, ptr(count_addr, 0).ok_or("array count unreadable")?));
                edits.push((f.address, f.value));
            }
        }
    }
    let stock_keys: HashSet<usize> = stock.keys.iter().map(|k| k.1).filter(|&v| v != 0).collect();
    edits.extend(copy.keys.iter().filter(|&&(_, k)| k != 0 && stock_keys.contains(&k)).copied());
    edits.sort_unstable_by_key(|e| e.0);
    edits.dedup_by_key(|e| e.0);
    if edits.iter().any(|&(at, old)| ptr(at, 0) != Some(old)) {
        return Err("copy changed before it was separated".into());
    }
    if !edits.iter().all(|&(at, old)| replace_word(at, old, 0)) {
        return Err("a separating write failed".into());
    }
    Ok(edits.len())
}

/// Adds one copy of the Settings row, labelled `label`, before the Settings row.
unsafe fn add_entry(base: usize, scene: &Scene, label: u32) -> Result<(), String> {
    if !helpers_ok(base) {
        return Err("helper code changed".into());
    }
    let stock = scene.rows.iter().find(|r| r.label == SETTINGS_LABEL).ok_or("no Settings row")?;
    if !row_is_live(base, scene, stock) || word(stock.node, 0x134) != Some(SETTINGS_ID) {
        return Err("Settings row not as b99f876b has it".into());
    }
    // SAFETY: forwarded (UI thread).
    let before = unsafe { kids(base, scene.panel) }.ok_or("sidebar unreadable")?;
    if before.is_empty() || before.len() > 64 || word(scene.panel, 0x16C) != Some(before.len() as u32) {
        return Err("sidebar count out of bounds".into());
    }
    if scene.rows.iter().any(|r| before.get(r.index) != Some(&r.node) || !row_is_live(base, scene, r)) {
        return Err("sidebar does not match its rows".into());
    }
    // SAFETY: forwarded.
    let stock_tree = unsafe { inventory(base, stock.node) }?;
    let registry = ptr(base + CLONE_REGISTRY, 0).ok_or("clone registry unreadable")?;
    if registry == 0 || ptr(registry, 0).is_none() {
        return Err("clone registry not ready".into());
    }
    type Descriptor = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
    type CloneFn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void, *mut c_void) -> u8;
    type Init = unsafe extern "system" fn(*mut c_void);
    type Assign = unsafe extern "system" fn(*mut c_void, *mut c_void, u32);
    type Insert = unsafe extern "system" fn(*mut c_void, *mut c_void, i32) -> u8;
    type Refresh = unsafe extern "system" fn(*mut c_void) -> u8;
    type SetFocus = unsafe extern "system" fn(*mut c_void, u8) -> u8;
    // SAFETY: every one checked in `helpers_ok`; called on the UI thread with
    // the arguments the title passes them.
    unsafe {
        let descriptor: Descriptor = std::mem::transmute(base + DESCRIPTOR);
        let clone_fn: CloneFn = std::mem::transmute(base + CLONE);
        let init: Init = std::mem::transmute(base + INIT);
        let desc = descriptor(stock.node as *mut c_void);
        if desc.is_null() {
            return Err("no clone descriptor".into());
        }
        let mut clone = std::ptr::null_mut();
        let made = clone_fn(stock.node as *mut c_void, desc, &mut clone, registry as *mut c_void);
        let c = clone as usize;
        // A failed copy is left alone (not destroyed): its ownership is not known.
        if made == 0 || c == 0 || stock_tree.identities.contains(&c) {
            return Err("clone failed".into());
        }
        if class(base, c) != Some(BUTTON) {
            return Err("copy of another class".into());
        }
        let pre = walk(base, c, 128, 8).ok_or("copy unreadable")?;
        if pre.iter().any(|&(p, _)| stock_tree.identities.contains(&p)) {
            return Err("copy shares a widget before init".into());
        }
        // The Achievements entry shows a trophy, not the gear ([`trophy`]).
        if label == ACH_LABEL {
            trophy::retarget(base, &pre, &stock_tree.identities);
        }
        init(clone);
        let copy_tree = inventory(base, c)?;
        let separated = separate(base, &stock_tree, &copy_tree)?;
        let rebuilt = inventory(base, c)?;
        let mut stock_owned = stock_tree.identities.clone();
        stock_owned.extend(stock_tree.slots.iter().filter_map(|f| (f.value != 0).then_some(f.value)));
        if !stock_tree.identities.is_disjoint(&rebuilt.identities)
            || rebuilt.slots.iter().any(|f| f.value != 0 && stock_owned.contains(&f.value))
        {
            return Err("copy still shares with the stock row".into());
        }
        let texts: Vec<usize> = copy_tree
            .nodes
            .iter()
            .filter_map(|&(p, k)| (k == TEXT_WIDGET && word(p, 0x198) == Some(SETTINGS_LABEL)).then_some(p))
            .collect();
        let [text] = texts[..] else {
            return Err("copy's label not found once".into());
        };
        if ptr(text, 0x190) != Some(0) {
            return Err("copy has its own text buffer".into());
        }
        if !replace_u32(text + 0x198, SETTINGS_LABEL, label) {
            return Err("label write failed".into());
        }
        let assign: Assign = std::mem::transmute(base + ASSIGN_ID);
        let insert: Insert = std::mem::transmute(base + INSERT);
        let refresh: Refresh = std::mem::transmute(base + REFRESH);
        let set_focus: SetFocus = std::mem::transmute(base + SET_FOCUS);
        if class(base, scene.panel) != Some(LIST) || word(scene.panel, 0x134) != Some(PANEL_ID) {
            return Err("sidebar changed".into());
        }
        let after = kids(base, scene.panel).ok_or("sidebar unreadable")?;
        let count = word(scene.panel, 0x16C).ok_or("sidebar count unreadable")?;
        if before != after || count as usize != after.len() || after.contains(&c) || scene.rows.iter().any(|r| !row_is_live(base, scene, r)) {
            return Err("sidebar changed before the insert".into());
        }
        let slot = stock.index;
        assign(scene.panel as *mut c_void, clone, count);
        let id = word(c, 0x134).ok_or("copy id unreadable")?;
        if id == 0 || scene.rows.iter().any(|r| word(r.node, 0x134) == Some(id)) {
            return Err("copy id not unique".into());
        }
        if insert(scene.panel as *mut c_void, clone, slot as i32) == 0 {
            return Err("insert failed".into());
        }
        let mut expected = before.clone();
        expected.insert(slot, c);
        if kids(base, scene.panel).as_ref() != Some(&expected) || word(scene.panel, 0x16C) != Some(count + 1) {
            return Err("insert left another order".into());
        }
        let _ = refresh(text as *mut c_void);
        for &(p, k) in &copy_tree.nodes {
            for f in own_focus(base, p, k) {
                if sample_flag(base, &f).is_some_and(|v| v[0] != 0) {
                    let _ = set_focus(f.behaviour as *mut c_void, 0);
                }
            }
        }
        tracing::info!(label = format_args!("{label:#010x}"), slot, separated, "pause menu entries: entry added");
    }
    Ok(())
}

// --- Confirm -------------------------------------------------------------------

/// The id of the selected sidebar row, from the focus group's path.
fn selected_id(base: usize, scene: &Scene) -> Option<u32> {
    if ptr(scene.group, 0) != Some(base + GROUP) {
        return None;
    }
    let path = ptr(scene.group, 0x78)?;
    if ptr(scene.group, 0x80) != Some(11) {
        return None;
    }
    if PATH_PREFIX.iter().enumerate().any(|(i, v)| word(path, i * 4) != Some(*v)) {
        return None;
    }
    let id = word(path, 40)?;
    (ptr(scene.group, 0x78) == Some(path) && ptr(scene.group, 0x80) == Some(11)).then_some(id)
}

/// The one row whose focus flag is up (`None` for none, more than one, or an unreadable flag).
fn focused_row(base: usize, scene: &Scene) -> Option<usize> {
    let mut selected = None;
    for r in &scene.rows {
        if !row_is_live(base, scene, r) || r.focus.is_empty() {
            return None;
        }
        let mut up = false;
        for f in &r.focus {
            up |= sample_flag(base, f)?[0] != 0;
        }
        if up {
            if selected.is_some() {
                return None;
            }
            selected = Some(r.index);
        }
    }
    selected
}

/// Whether the landing page's list still holds its focus group, once (the page
/// is still up: the enter and exit callbacks only bracket a short part of its life).
fn group_still_owned(base: usize, scene: &Scene) -> bool {
    if ptr(scene.panel, 0) != Some(base + LIST) || word(scene.panel, 0x134) != Some(PANEL_ID) || ptr(scene.group, 0) != Some(base + GROUP) {
        return false;
    }
    let Some(set) = ptr(scene.panel, 0x78) else { return false };
    let Some(array) = ptr(set, 0) else { return false };
    let Some(n) = half(set, 8) else { return false };
    if n == 0 || n > 64 {
        return false;
    }
    let mut unique = 0;
    for i in 0..n as usize {
        let Some(p) = ptr(array, i * 8) else { return false };
        if p == scene.group {
            unique += 1;
        }
    }
    unique == 1 && ptr(scene.panel, 0x78) == Some(set) && ptr(set, 0) == Some(array)
}

/// Which of our entries is selected on the landing page that is up now, or why none is.
fn selected_entry() -> Result<Entry, &'static str> {
    if !ENABLED.load(O) {
        return Err("entries off");
    }
    let base = BASE.load(O);
    let scene = SCENE.try_lock().map_err(|_| "page busy")?.as_ref().ok_or("no page read")?.clone();
    if word(scene.host, 0x188) != Some(LANDING) {
        return Err("not the landing page");
    }
    if !group_still_owned(base, &scene) {
        return Err("page gone");
    }
    let id = selected_id(base, &scene).ok_or("selection unreadable")?;
    let row = scene.rows.iter().find(|r| word(r.node, 0x134) == Some(id)).ok_or("selected row not found")?;
    let entry = [Entry::Achievements, Entry::DarnerMenu, Entry::Quit].into_iter().find(|e| e.label() == row.label).ok_or("not our row")?;
    if scene.rows.iter().filter(|r| word(r.node, 0x134) == Some(id)).count() != 1 {
        return Err("row id not unique");
    }
    if !row_is_live(base, &scene, row) {
        return Err("row not live");
    }
    if focused_row(base, &scene) != Some(row.index) {
        return Err("focus differs");
    }
    if selected_id(base, &scene) != Some(id) {
        return Err("selection moved");
    }
    Ok(entry)
}

/// The entry that is chosen, for a press that confirms.
fn confirm() -> Option<Entry> {
    static SAID: AtomicUsize = AtomicUsize::new(0);
    match selected_entry() {
        Ok(entry) => {
            tracing::info!("pause menu entries: {entry:?} is confirmed");
            Some(entry)
        }
        Err(why) => {
            // (The first presses of a run, wherever they are, say why they were not ours.)
            if SAID.fetch_add(1, O) < 24 {
                tracing::info!("pause menu entries: a press is the game's: {why}");
            }
            None
        }
    }
}

/// "Quit game" was pressed once, then.
#[derive(Default)]
struct Quits(Option<Instant>);

impl Quits {
    /// A second press counts as long as the first one's words are seen, but not at once: a button can bounce, and a player can press twice in haste.
    const FROM: Duration = Duration::from_millis(400);
    const TO: Duration = Duration::from_secs(6);

    /// "Quit game" is pressed: whether that closes the game.
    fn press(&mut self, now: Instant) -> bool {
        let since = self.0.map(|at| now.saturating_duration_since(at));
        if since.is_some_and(|since| since < Self::FROM) {
            return false;
        }
        let closes = since.is_some_and(|since| since <= Self::TO);
        self.0 = (!closes).then_some(now);
        closes
    }
}

/// What comes when a press of ours is let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    Nothing,
    /// The settings' menu opens over the pause menu, so that the world stays still.
    Menu,
}

struct First {
    confirmed: bool,
    /// A press of ours is held still, and this comes once it is let go.
    after: Option<After>,
    quits: Quits,
}

impl First {
    /// A press of ours goes on: none if there is none, else what comes once it is let go. All of it is kept from the game: TrueKeys reads the pad and
    /// the keys by itself, and a game that gets the rest of the press opens its Settings, whose row ours are copies of.
    fn still(&mut self, held: bool) -> Option<Option<After>> {
        self.after?;
        Some(if held { None } else { self.after.take() })
    }

    /// Whether a press that confirms begins with this frame. Every frame counts, the ones without a press too: else a run would have one press only.
    fn is_new(&mut self, confirms: bool) -> bool {
        !std::mem::replace(&mut self.confirmed, confirms) && confirms
    }
}

/// A frame's input before the game has it ([`darner_input::Host::first_look`]): a press that confirms one of our entries is ours.
pub(crate) fn first_look(confirms: bool, held: bool) -> Look {
    static FIRST: Mutex<First> = Mutex::new(First { confirmed: false, after: None, quits: Quits(None) });
    let mut first = FIRST.lock().unwrap_or_else(PoisonError::into_inner);
    let new = first.is_new(confirms);
    if let Some(let_go) = first.still(held) {
        if let_go == Some(After::Menu) {
            crate::panels::open_menu();
        }
        return Look::Ours;
    }
    if !new || !ENABLED.load(Ordering::Relaxed) || crate::panels::open() {
        return Look::Games;
    }
    let entry = confirm();
    if entry != Some(Entry::Quit) {
        first.quits = Quits(None);
    }
    match entry {
        Some(Entry::Achievements) => super::page::open(),
        Some(Entry::DarnerMenu) => first.after = Some(After::Menu),
        Some(Entry::Quit) => {
            first.after = Some(After::Nothing);
            let before = first.quits.0;
            if first.quits.press(Instant::now()) {
                crate::system::ending::end("the pause menu's Quit game");
            } else if first.quits.0 != before {
                crate::panels::notice(super::text("achievements.pause_quit_entry"), super::text("achievements.pause_quit_again"));
            }
        }
        None => return Look::Games,
    }
    Look::Ours
}

fn entries_on(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some("0" | "off" | "false"))
}

fn achievements_alone(value: Option<&str>) -> bool {
    value.map(str::trim) == Some("achievements")
}

/// Our entries, by whether achievements are `kept` and whether theirs is wanted `alone`.
fn wanted(kept: bool, alone: bool) -> &'static [u32] {
    match (kept, alone) {
        (true, false) => &[ACH_LABEL, MENU_LABEL, QUIT_LABEL],
        (false, false) => &[MENU_LABEL, QUIT_LABEL],
        (true, true) => &[ACH_LABEL],
        (false, true) => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_press_that_confirms_is_looked_at_once() {
        let mut first = First { confirmed: false, after: None, quits: Quits(None) };
        let frames = [false, true, true, false, false, true, false, true, true];
        assert_eq!(frames.map(|confirms| first.is_new(confirms)), [false, true, false, false, false, true, false, true, false]);
    }

    #[test]
    fn all_of_a_press_of_ours_is_kept_from_the_game() {
        for after in [After::Menu, After::Nothing] {
            let mut first = First { confirmed: true, after: Some(after), quits: Quits(None) };
            assert_eq!([first.still(true), first.still(true)], [Some(None); 2], "held");
            assert_eq!(first.still(false), Some(Some(after)), "let go");
            assert_eq!([first.still(false), first.still(true)], [None; 2], "the next press is looked at again");
        }
    }

    #[test]
    fn the_pause_menu_entries_are_on_unless_switched_off() {
        assert!(entries_on(None));
        assert!(entries_on(Some("1")));
        assert!(!entries_on(Some(" 0 ")));
        assert!(!entries_on(Some("off")));
    }

    #[test]
    fn the_achievements_entry_can_stand_alone() {
        assert!(entries_on(Some("achievements")) && achievements_alone(Some(" achievements ")));
        assert!(!achievements_alone(None) && !achievements_alone(Some("1")) && !achievements_alone(Some("0")));
        assert_eq!(wanted(true, true), [ACH_LABEL]);
        assert_eq!(wanted(true, false), [ACH_LABEL, MENU_LABEL, QUIT_LABEL]);
        // Without achievements nothing of ours is left then.
        assert!(wanted(false, true).is_empty());
        assert_eq!(wanted(false, false), [MENU_LABEL, QUIT_LABEL]);
    }

    #[test]
    fn the_code_ranges_say_what_the_system_says() {
        let at = the_code_ranges_say_what_the_system_says as fn() as usize;
        let near = at & !0xFFFF;
        let ranges = executable_ranges(near, near + 0x20000);
        assert!(runs(at) && ranges.iter().any(|r| r.contains(&at)));
        assert!(ranges.windows(2).all(|w| w[0].end < w[1].start));
        // none of a page of data
        let data = [0u8; 16];
        let page = data.as_ptr() as usize & !0xFFF;
        assert!(!runs(page) && executable_ranges(page, page + 0x1000).is_empty());
    }

    #[test]
    fn the_second_press_of_quit_game_closes_it_while_the_first_ones_words_are_seen() {
        let (t, mut quits) = (Instant::now(), Quits::default());
        let at = |ms| t + Duration::from_millis(ms);
        assert!(!quits.press(at(0)));
        assert!(!quits.press(at(100)), "the same press, bounced");
        assert!(quits.press(at(2_000)));
        assert!(!quits.press(at(3_000)), "it begins anew");
        assert!(!quits.press(at(9_100)), "too late: the words are gone, and come again");
        assert!(quits.press(at(9_600)));
    }
}
