//! The console-only instructions at the places a known build's hook table names
//! (`darner_game::hooks`, `console_places`), replaced before any thread of the title runs
//! ([`replace_known`]): a `clzero` loop by a jump to the same loop with plain stores, and SSE4a
//! `insertq` / `extrq` with immediates by a jump to the same operation in SSE2. The wait pair
//! is replaced where it stands, `monitorx` by a `nop` and `mwaitx` by a `pause`: the title looks
//! at the memory again after each, and an `mwaitx` may end at any time. Each place's bytes are
//! compared with the table's first; nothing is written at one that differs.
//!
//! Nothing is replaced that this CPU runs ([`replaces`]): on an AMD CPU with all of them the
//! title's own instructions are the best implementation and never fault.
//!
//! Every place that still faults is done by the trap-and-emulate handler (`console_insn`), as
//! before; this module logs each such place in the title's image once ([`note_place`]), so that
//! the table can be completed, and sends a fault at a replaced place on only through the
//! replacement recorded there while its bytes are still there ([`resume`]).
//!
//! On by default; `DARNER_PATCH_CLZERO=0` changes not one byte.

use crate::{ConsoleKind, ConsolePlace};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use windows_sys::Win32::System::Diagnostics::Debug::CONTEXT;

const CONTINUE_EXECUTION: i32 = -1;

/// A console-only instruction of a table place, decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Insn {
    /// SSE4a `insertq xmm(dst), xmm(src), len, idx`.
    Insertq { dst: u8, src: u8, len: u8, idx: u8 },
    /// SSE4a `extrq xmm(dst), len, idx`.
    Extrq { dst: u8, len: u8, idx: u8 },
    /// `clzero; add rax, 40h; cmp rax, reg; jb` back to the `clzero`.
    ClzeroLoop,
    /// `monitorx`.
    Monitorx,
    /// `mwaitx`.
    Mwaitx,
}

/// What this CPU has of the console's instructions.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Cpu {
    /// SSE4a (`extrq`, `insertq`): CPUID 0x80000001 ECX bit 6.
    sse4a: bool,
    /// CLZERO: CPUID 0x80000008 EBX bit 0.
    clzero: bool,
    /// `monitorx`, `mwaitx`: CPUID 0x80000001 ECX bit 29.
    monitorx: bool,
}

impl Cpu {
    fn this() -> Cpu {
        use std::arch::x86_64::__cpuid;
        static CPU: std::sync::OnceLock<Cpu> = std::sync::OnceLock::new();
        *CPU.get_or_init(|| {
            let ext = __cpuid(0x8000_0000).eax;
            let e1 = if ext >= 0x8000_0001 { __cpuid(0x8000_0001).ecx } else { 0 };
            let e8 = if ext >= 0x8000_0008 { __cpuid(0x8000_0008).ebx } else { 0 };
            Cpu {
                sse4a: e1 & (1 << 6) != 0,
                clzero: e8 & 1 != 0,
                monitorx: e1 & (1 << 29) != 0,
            }
        })
    }
}

/// Whether a place of `kind` is replaced on `cpu`: only where the CPU lacks the instruction
/// (where it has it, the title's code never faults there and stays exactly as it is).
fn replaces(kind: ConsoleKind, cpu: Cpu) -> bool {
    match kind {
        ConsoleKind::Insertq | ConsoleKind::Extrq => !cpu.sse4a,
        ConsoleKind::ClzeroLoop => !cpu.clzero,
        ConsoleKind::Monitorx | ConsoleKind::Mwaitx => !cpu.monitorx,
    }
}

/// `jmp rel32` at `at` to `to`, if it reaches.
fn jump(at: usize, to: usize) -> Option<[u8; 5]> {
    let rel = i32::try_from(to as i64 - (at as i64 + 5)).ok()?;
    let [a, b, c, d] = rel.to_le_bytes();
    Some([0xe9, a, b, c, d])
}

/// The `clzero` loop of 12 bytes at `at` with plain stores, as code at `stub`: every register
/// and the flags come out as the loop leaves them. `cmp` is its `cmp rax, reg` (3 bytes, the
/// register not `rax`), `None` for another form. (The scratch register is saved on the stack
/// and back before the compare, whose register it may be.) A line that may not be written
/// faults in this code as the title's own store would, and a write-watch guard over it opens
/// it as it does for any store.
fn clzero_stub(at: usize, stub: usize, cmp: [u8; 3]) -> Option<Vec<u8>> {
    if !matches!(cmp[0], 0x48 | 0x4c) || cmp[1] != 0x39 || cmp[2] & 0xc7 != 0xc0 || (cmp[0] == 0x48 && cmp[2] == 0xc0) {
        return None;
    }
    let mut code = vec![
        0x51, // push rcx
        0x48, 0x89, 0xc1, // mov rcx, rax
        0x48, 0x83, 0xe1, 0xc0, // and rcx, -64
    ];
    for k in 0..8 {
        code.extend([0x48, 0xc7, 0x41, k * 8, 0, 0, 0, 0]); // mov qword [rcx + 8k], 0
    }
    code.push(0x59); // pop rcx
    code.extend([0x48, 0x83, 0xc0, 0x40]); // add rax, 0x40
    code.extend(cmp);
    let back = -(code.len() as i64 + 2);
    code.extend([0x72, i8::try_from(back).ok()? as u8]); // jb the start
    let end = stub + code.len();
    code.extend(jump(end, at + 12)?);
    Some(code)
}

/// `op xmm(reg), xmm(rm)` with `prefix`.
fn xmm_rr(prefix: u8, op: &[u8], reg: u8, rm: u8) -> Vec<u8> {
    let rex = 0x40 | (reg >> 3 & 1) << 2 | (rm >> 3 & 1);
    let mut code = vec![prefix];
    if rex != 0x40 {
        code.push(rex);
    }
    code.push(0x0f);
    code.extend(op);
    code.push(0xc0 | (reg & 7) << 3 | (rm & 7));
    code
}

/// `op xmm(reg), [rsp]` with `prefix`.
fn xmm_rsp(prefix: u8, op: u8, reg: u8) -> Vec<u8> {
    let mut code = vec![prefix];
    if reg >= 8 {
        code.push(0x44);
    }
    code.extend([0x0f, op, 0x04 | (reg & 7) << 3, 0x24]);
    code
}

/// SSE4a `extrq` / `insertq` with immediate length and index as SSE2 code at `stub`, then a
/// jump back past the `len` bytes of the instruction at `at`: the low quadword as the
/// emulation gives it (`console_insn::extrq` / `insertq`), the high one zeroed, as the
/// emulation does. Registers other than the destination and the flags come out unchanged
/// (`insertq` borrows a third XMM register, kept on the stack meanwhile).
fn sse4a_stub(at: usize, len: usize, what: Insn, stub: usize) -> Option<Vec<u8>> {
    let ones = |l: u8| match l & 63 {
        0 => u64::MAX,
        l => (1u64 << l) - 1,
    };
    // (instruction end, constant index) of each `pand xmm, [rip + constant]`.
    let mut fix = Vec::new();
    let mut code = Vec::new();
    let pand_const = |code: &mut Vec<u8>, fix: &mut Vec<(usize, usize)>, reg: u8, k: usize| {
        code.push(0x66);
        if reg >= 8 {
            code.push(0x44);
        }
        code.extend([0x0f, 0xdb, 0x05 | (reg & 7) << 3, 0, 0, 0, 0]);
        fix.push((code.len(), k));
    };
    let consts: Vec<u64> = match what {
        Insn::Extrq { dst, len: l, idx } => {
            let mut shift = xmm_rr(0x66, &[0x73], 2, dst); // psrlq dst, idx
            shift.push(idx & 63);
            code.extend(shift);
            pand_const(&mut code, &mut fix, dst, 0);
            vec![ones(l)]
        }
        Insn::Insertq { dst, src, len: l, idx } => {
            let idx = idx & 63;
            let field = ones(l) << idx;
            let t = (0..16).find(|&r| r != dst && r != src)?;
            code.extend([0x48, 0x8d, 0x64, 0x24, 0xf0]); // lea rsp, [rsp - 16]
            code.extend(xmm_rsp(0xf3, 0x7f, t)); // movdqu [rsp], t
            code.extend(xmm_rr(0x66, &[0x6f], t, src)); // movdqa t, src
            pand_const(&mut code, &mut fix, t, 0);
            let mut shift = xmm_rr(0x66, &[0x73], 6, t); // psllq t, idx
            shift.push(idx);
            code.extend(shift);
            pand_const(&mut code, &mut fix, dst, 1);
            code.extend(xmm_rr(0x66, &[0xeb], dst, t)); // por dst, t
            code.extend(xmm_rsp(0xf3, 0x6f, t)); // movdqu t, [rsp]
            code.extend([0x48, 0x8d, 0x64, 0x24, 0x10]); // lea rsp, [rsp + 16]
            vec![ones(l), !field]
        }
        _ => return None,
    };
    code.extend(jump(stub + code.len(), at + len)?);
    // The constants 16-aligned (`pand` from memory wants it; the stub starts 16-aligned).
    code.resize(code.len().next_multiple_of(16), 0xcc);
    let base = code.len();
    for c in &consts {
        code.extend(c.to_le_bytes());
        code.extend(0u64.to_le_bytes());
    }
    for (end, k) in fix {
        let rel = i32::try_from(base + 16 * k - end).ok()?;
        code[end - 4..end].copy_from_slice(&rel.to_le_bytes());
    }
    Some(code)
}

/// Replaces the SSE4a instruction at `at`, whose `len` bytes are `code`, by a jump to its
/// [`sse4a_stub`]: whether it did.
///
/// # Safety
/// `at` is in the title's code, which stays mapped, and no thread runs there.
unsafe fn patch_sse4a(at: usize, code: &[u8], what: Insn) -> bool {
    let len = code.len();
    if !(5..=8).contains(&len) || (at & 15) + len > 16 {
        return false;
    }
    let Some(stub) = put_stub(at, |stub| sse4a_stub(at, len, what, stub)) else {
        return false;
    };
    let Some(jump) = jump(at, stub) else { return false };
    let mut new = [0x90u8; 8];
    new[..5].copy_from_slice(&jump);
    // SAFETY: the title's code; the stub does what the instruction does.
    unsafe { patch(at, code, &new[..len], stub) }
}

/// `nop dword ptr [rax]`, for a `monitorx`: like it, it changes no register and no flag.
const FOR_MONITORX: [u8; 3] = [0x0f, 0x1f, 0x00];
/// `pause; nop`, for an `mwaitx`: a wait that ends at once, as the trap handler's does.
const FOR_MWAITX: [u8; 3] = [0xf3, 0x90, 0x90];

/// Replaces the wait instruction at `at`, whose bytes are `code`, by `new` where it stands:
/// whether it did.
///
/// # Safety
/// `at` is in the title's code, which stays mapped, and no thread runs there.
unsafe fn patch_wait(at: usize, code: &[u8], new: [u8; 3]) -> bool {
    // SAFETY: the title's code; `new` does for the title what the instruction does, and a late
    // fault goes on at the place itself. (`patch` refuses another length.)
    unsafe { patch(at, code, &new, at) }
}

/// Room for stubs near the title's code: every region we reserved, with the bytes used in it.
/// A region that cannot reach a later `at` is kept, not freed or overwritten: code already
/// jumps to its stubs. Another region is reserved near that address instead.
static STUBS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
const STUBS_LEN: usize = 64 << 10;

/// Writes the stub `body` builds for its address into a [`STUBS`] region within reach of a
/// `jmp rel32` at `at` (a new region when none is): where it is. ([`patch_clzero`] does the
/// same with its own loop.)
fn put_stub(at: usize, body: impl FnOnce(usize) -> Option<Vec<u8>>) -> Option<usize> {
    let reach = |place: usize| jump(at, place).is_some() && jump(at, place + STUBS_LEN).is_some();
    let mut stubs = STUBS.lock().unwrap_or_else(|e| e.into_inner());
    let room = match stubs.iter().position(|&(place, used)| reach(place) && used + 256 <= STUBS_LEN) {
        Some(i) => i,
        None => {
            stubs.push((near(at)?, 0));
            stubs.len() - 1
        }
    };
    let (place, used) = &mut stubs[room];
    let stub = *place + *used;
    let body = body(stub)?;
    if *used + body.len() > STUBS_LEN {
        return None;
    }
    // SAFETY: inside the memory made for it, which nothing runs yet.
    unsafe { std::ptr::copy_nonoverlapping(body.as_ptr(), stub as *mut u8, body.len()) };
    if !flush_code(stub, body.len()) {
        return None;
    }
    *used += body.len().next_multiple_of(16);
    Some(stub)
}

/// Memory for code within reach of a `jmp rel32` at `at`.
fn near(at: usize) -> Option<usize> {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc};
    let at = at & !0xffff;
    (0x10_0000..0x7000_0000)
        .step_by(0x10_0000)
        .flat_map(|d| [at.checked_sub(d), at.checked_add(d)])
        .flatten()
        .find_map(|place| {
            // SAFETY: reserves free memory at that address or fails.
            let got = unsafe {
                VirtualAlloc(place as *const _, STUBS_LEN, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE)
            } as usize;
            (got != 0).then_some(got)
        })
}

/// Replaces the `clzero` loop at `at`, whose 12 bytes are `code`: whether it did. The jump
/// takes the `clzero` and the first two bytes of the `add`; the `cmp` and the `jb` stay where
/// they are, so code that enters the loop at its condition still finds them (and the `jb`
/// leads to the jump).
///
/// # Safety
/// `at` is in the title's code, which stays mapped, and no thread runs there.
unsafe fn patch_clzero(at: usize, code: &[u8]) -> bool {
    let &[a, b, c, d, e, _, _, x, y, z, 0x72, 0xf4] = code else {
        return false;
    };
    // (a form the stub has, before any room is taken: a loop of another form takes none)
    if (at & 15) + 5 > 16 || clzero_stub(at, at, [x, y, z]).is_none() {
        return false;
    }
    let cmp = [x, y, z];
    let mut stubs = STUBS.lock().unwrap_or_else(|e| e.into_inner());
    // A region made for code elsewhere may be out of `jmp rel32` reach. Keep it for the code
    // that already uses it and find one that reaches this loop, reserving one if needed.
    let mut chosen = None;
    for (i, (place, used)) in stubs.iter().enumerate() {
        if *used >= STUBS_LEN {
            continue;
        }
        let stub = *place + *used;
        let Some(body) = clzero_stub(at, stub, cmp) else { continue };
        if body.len() > STUBS_LEN - *used {
            continue;
        }
        let Some(jump) = jump(at, stub) else { continue };
        chosen = Some((i, body, jump));
        break;
    }
    if chosen.is_none() {
        let Some(place) = near(at) else {
            return false;
        };
        let pair = (clzero_stub(at, place, cmp), jump(at, place));
        stubs.push((place, 0));
        let (Some(body), Some(jump)) = pair else {
            return false;
        };
        chosen = Some((stubs.len() - 1, body, jump));
    }
    let Some((i, body, jump)) = chosen else {
        return false;
    };
    let (place, used) = &mut stubs[i];
    let stub = *place + *used;
    // SAFETY: inside the memory made for it, which nothing runs yet.
    unsafe { std::ptr::copy_nonoverlapping(body.as_ptr(), stub as *mut u8, body.len()) };
    if !flush_code(stub, body.len()) {
        return false;
    }
    *used += body.len().next_multiple_of(16);
    // SAFETY: the title's code; the loop's stub is ready.
    unsafe { patch(at, &[a, b, c, d, e], &jump, stub) }
}

/// The aligned 16 bytes `word` around address `at` with the bytes at `at` replaced; `None`
/// where they do not all lie in those 16.
fn with_patch(word: u128, at: usize, patch: &[u8]) -> Option<u128> {
    let offset = at & 15;
    if offset + patch.len() > 16 {
        return None;
    }
    let mut bytes = word.to_le_bytes();
    bytes[offset..offset + patch.len()].copy_from_slice(patch);
    Some(u128::from_le_bytes(bytes))
}

/// What was written at a place, and where a thread that faults there goes on.
struct Replacement {
    bytes: Box<[u8]>,
    resume: usize,
}

/// The places replaced. Serialises changing code protection, publishing replacements, and
/// reading the bytes of a late fault ([`resume`]).
static PATCHING: Mutex<BTreeMap<usize, Replacement>> = Mutex::new(BTreeMap::new());

thread_local! {
    /// Set while this thread holds [`PATCHING`] in [`patch`]: a fault then is not ours and must
    /// not wait for the lock the thread holds.
    static WRITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn flush_code(at: usize, len: usize) -> bool {
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: a cache flush for the current process; the address is not a Rust reference.
    unsafe { FlushInstructionCache(GetCurrentProcess(), at as *const _, len) != 0 }
}

/// Replaces the bytes at `at`, which are `was`, by `new`, in one store that other threads
/// see whole: whether they are replaced now (not where they cross 16 aligned bytes, where the
/// bytes there are not `was`, or where the page cannot be written).
///
/// # Safety
/// `at` is in code that stays mapped, and `new` and `resume` do for it what `was` does.
/// Any stub at `resume` has already been written and flushed.
unsafe fn patch(at: usize, was: &[u8], new: &[u8], resume: usize) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    use windows_sys::Win32::System::Memory::{PAGE_EXECUTE_READWRITE, VirtualProtect};
    let len = new.len();
    if len != was.len() || (at & 15) + len > 16 || !std::is_x86_feature_detected!("cmpxchg16b") {
        return false;
    }
    let mut installed = PATCHING.lock().unwrap_or_else(|e| e.into_inner());
    struct Writing;
    impl Drop for Writing {
        fn drop(&mut self) {
            WRITING.set(false);
        }
    }
    WRITING.set(true);
    let _writing = Writing;
    let word = (at & !15) as *mut u128;
    let here = (at & 15)..(at & 15) + len;
    let mut old = 0u32;
    // SAFETY: the aligned 16 bytes around the instruction lie in one page of mapped code, made
    // writable for the store and put back; the processor has the instruction (asked above).
    unsafe {
        if VirtualProtect(word.cast(), 16, PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return false;
        }
        // What is there (zeros are replaced by zeros).
        let mut now = std::arch::x86_64::cmpxchg16b(word, 0, 0, SeqCst, SeqCst);
        let done = loop {
            let bytes = &now.to_le_bytes()[here.clone()];
            let Some(next) = (bytes == was).then(|| with_patch(now, at, new)).flatten() else {
                break false;
            };
            let there = std::arch::x86_64::cmpxchg16b(word, now, next, SeqCst, SeqCst);
            if there == now {
                break true;
            }
            now = there;
        };
        VirtualProtect(word.cast(), 16, old, &mut old);
        if !done {
            return false;
        }
    }
    // Even if the flush fails, the bytes were written and late faults must recognise them.
    let _ = flush_code(at, len);
    installed.insert(at, Replacement { bytes: new.into(), resume });
    true
}

/// An illegal instruction at a place this module replaced, which the handler did not take as
/// a console instruction: a thread that fetched the old instruction before the replacement was
/// in place. Goes on through the replacement recorded there (its stub, or the place again for
/// one replaced in place) while the place still holds what was written; else 0. A fault on a
/// thread that is writing a replacement is not ours (it holds the lock).
///
/// # Safety
/// `ctx` is the faulting thread's context, from the exception being dispatched.
pub(crate) unsafe fn resume(ctx: &mut CONTEXT) -> i32 {
    if WRITING.get() {
        return 0;
    }
    let rip = ctx.Rip as usize;
    let installed = PATCHING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(replacement) = installed.get(&rip) else { return 0 };
    let n = replacement.bytes.len();
    // At most 16 bytes from `rip` and never past them: the replacement lies inside its aligned
    // 16, in the page of the instruction that faulted.
    let mut now = [0u8; 16];
    // SAFETY: `n` bytes at `rip`, which `patch` wrote inside one aligned 16 in mapped code; the
    // lock excludes our own writes.
    unsafe { std::ptr::copy_nonoverlapping(rip as *const u8, now.as_mut_ptr(), n) };
    if now[..n] != *replacement.bytes {
        return 0;
    }
    ctx.Rip = replacement.resume as u64;
    CONTINUE_EXECUTION
}

/// Whether the places of the build's table are replaced once the image is mapped and before
/// any thread of the title runs ([`replace_known`]). Then no thread can be inside one while
/// it changes. On by default (it acts only where this CPU lacks the instruction);
/// `DARNER_PATCH_CLZERO=0` changes not one byte.
fn patches_at_load() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        !std::env::var_os("DARNER_PATCH_CLZERO").is_some_and(|v| v == "0" || v == "off")
    })
}

/// The title's image (base, size), from [`replace_known`]: a fault inside it is logged by its
/// offset ([`note_place`]).
static TITLE: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();

/// Places in the title's code already logged by [`note_place`] (a set of addresses, open
/// addressing with relaxed atomics), and the lines written.
static PLACES_SEEN: [AtomicUsize; 512] = [const { AtomicUsize::new(0) }; 512];
static PLACES_LOGGED: AtomicUsize = AtomicUsize::new(0);
const MOST_PLACES_LOGGED: usize = 256;

/// The instruction a table place of `kind` holds at `at`, if `bytes` are that kind's form and
/// nothing more. Decoded as the trap handler decodes it (`console_insn::classify`).
fn place_insn(kind: ConsoleKind, bytes: &[u8], at: usize) -> Option<Insn> {
    use crate::console_insn::{Field, Op, classify};
    let decoded = classify(bytes, at as u64);
    if decoded.short || decoded.next != at as u64 + bytes.len() as u64 {
        return None;
    }
    let small = |n: usize| u8::try_from(n).ok();
    let what = match (decoded.op?, kind) {
        (Op::Insertq { dst, src, field: Field::Immediate { len, index } }, ConsoleKind::Insertq) => {
            Insn::Insertq { dst: small(dst)?, src: small(src)?, len, idx: index }
        }
        (Op::Extrq { dst, field: Field::Immediate { len, index } }, ConsoleKind::Extrq) => {
            Insn::Extrq { dst: small(dst)?, len, idx: index }
        }
        (Op::ZeroLoop { .. }, ConsoleKind::ClzeroLoop) if bytes.len() == 12 => Insn::ClzeroLoop,
        (Op::Monitorx, ConsoleKind::Monitorx) => Insn::Monitorx,
        (Op::Mwaitx, ConsoleKind::Mwaitx) => Insn::Mwaitx,
        _ => return None,
    };
    Some(what)
}

/// The slot of [`Replaced::replaced`] counting `kind`.
fn slot(kind: ConsoleKind) -> usize {
    match kind {
        ConsoleKind::Insertq => 0,
        ConsoleKind::Extrq => 1,
        ConsoleKind::ClzeroLoop => 2,
        ConsoleKind::Monitorx => 3,
        ConsoleKind::Mwaitx => 4,
    }
}

/// Logs the first fault at `at` in the title's code (`name` its kind, `code` its bytes, the
/// whole loop for a `clzero` loop): one line per place, at most [`MOST_PLACES_LOGGED`] a run,
/// never one per execution. Places outside the image, and every fault before
/// [`replace_known`] gave the image, are not. Called by the trap handler for each instruction
/// it emulates.
pub(crate) fn note_place(at: usize, name: &str, code: &[u8]) {
    let Some(&(base, size)) = TITLE.get() else { return };
    if !(base..base + size).contains(&at) || PLACES_LOGGED.load(Relaxed) >= MOST_PLACES_LOGGED {
        return;
    }
    let mut i = (at ^ at >> 9) % PLACES_SEEN.len();
    let mut new = false;
    for _ in 0..PLACES_SEEN.len() {
        let slot = &PLACES_SEEN[i];
        // (a load first: the same place faults again and again, on many threads)
        match slot.load(Relaxed) {
            there if there == at => return,
            0 => match slot.compare_exchange(0, at, Relaxed, Relaxed) {
                Ok(_) => {
                    new = true;
                    break;
                }
                Err(there) if there == at => return,
                Err(_) => i = (i + 1) % PLACES_SEEN.len(),
            },
            _ => i = (i + 1) % PLACES_SEEN.len(),
        }
    }
    // (not new: the set is full, which the cap on lines keeps from happening)
    if new && PLACES_LOGGED.fetch_add(1, Relaxed) < MOST_PLACES_LOGGED {
        let bytes: Vec<String> = code.iter().map(|b| format!("{b:02x}")).collect();
        tracing::info!("console instruction not in the table: {name} at title+{:#x} bytes {}", at - base, bytes.join(" "));
    }
}

/// What [`replace_known`] did with a build's table.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Replaced {
    /// Places replaced, by kind: `insertq`, `extrq`, `clzero` loop, `monitorx`, `mwaitx`.
    pub replaced: [usize; 5],
    /// Places whose bytes in the image (or whose kind) were not the table's: nothing written.
    pub mismatched: usize,
    /// Places that matched but were left as they are: the replacement does not fit (it would
    /// cross 16 aligned bytes, or no stub room is in reach).
    pub kept: usize,
    /// Places that matched and were left as they are because this CPU runs them ([`replaces`]).
    pub native: usize,
}

/// Replaces the console-only instructions at the `places` of the title's image (`base`, `size`
/// bytes), unless switched off ([`patches_at_load`]): each one whose bytes there are the
/// table's gets its replacement ([`patch_sse4a`], [`patch_clzero`], [`patch_wait`]), and nothing is written at
/// one whose bytes differ, nor at one this CPU runs ([`replaces`]). Also gives this module the
/// image, so that places still faulting are logged ([`note_place`]). Info lines say what this
/// CPU has and what was done.
///
/// # Safety
/// `base..base + size` is the title's mapped image, which stays mapped, and no thread runs
/// its code yet.
pub unsafe fn replace_known(places: &[ConsolePlace], base: usize, size: usize) -> Replaced {
    let _ = TITLE.set((base, size));
    let cpu = Cpu::this();
    let yes = |b: bool| if b { "yes" } else { "no" };
    tracing::info!("this CPU: sse4a {}, clzero {}, monitorx {}", yes(cpu.sse4a), yes(cpu.clzero), yes(cpu.monitorx));
    if !patches_at_load() {
        tracing::info!(
            "console instructions at known places: none replaced at load (DARNER_PATCH_CLZERO=0), {} in the table",
            places.len()
        );
        return Replaced::default();
    }
    // SAFETY: as this function's contract.
    let done = unsafe { replace_places(places, base, size, cpu) };
    let [insertq, extrq, loops, monitorx, mwaitx] = done.replaced;
    tracing::info!(
        "console instructions replaced at load: insertq {insertq}, extrq {extrq}, clzero loop {loops}, \
         monitorx {monitorx}, mwaitx {mwaitx}; \
         not matching {}, matching but kept {}, left as they are, this CPU runs them: {} (of {} in the table)",
        done.mismatched,
        done.kept,
        done.native,
        places.len()
    );
    done
}

/// [`replace_known`]'s work, without its switch, image and lines, for `cpu`.
///
/// # Safety
/// As [`replace_known`].
unsafe fn replace_places(places: &[ConsolePlace], base: usize, size: usize, cpu: Cpu) -> Replaced {
    let mut done = Replaced::default();
    for place in places {
        let len = place.bytes.len();
        let at = base.wrapping_add(place.rva);
        let inside = len > 0 && place.rva.checked_add(len).is_some_and(|end| end <= size);
        // SAFETY: `len` bytes inside the mapped image, found readable first.
        let matches = inside
            && readable(at, len)
            && unsafe { std::slice::from_raw_parts(at as *const u8, len) } == place.bytes;
        let (true, Some(what)) = (matches, place_insn(place.kind, place.bytes, at)) else {
            tracing::warn!("console place at title+{:#x} ({:?}): not the table's bytes, left as it is", place.rva, place.kind);
            done.mismatched += 1;
            continue;
        };
        if !replaces(place.kind, cpu) {
            done.native += 1;
            continue;
        }
        // Each: the title's code, which stays mapped and which no thread runs yet; each
        // replacement does what the instruction does, and `patch` compares the bytes again in
        // the store that replaces them.
        let replaced = match place.kind {
            // SAFETY: as above.
            ConsoleKind::Insertq | ConsoleKind::Extrq => unsafe { patch_sse4a(at, place.bytes, what) },
            // SAFETY: as above.
            ConsoleKind::ClzeroLoop => len == 12 && unsafe { patch_clzero(at, place.bytes) },
            // SAFETY: as above.
            ConsoleKind::Monitorx => unsafe { patch_wait(at, place.bytes, FOR_MONITORX) },
            // SAFETY: as above.
            ConsoleKind::Mwaitx => unsafe { patch_wait(at, place.bytes, FOR_MWAITX) },
        };
        if replaced {
            done.replaced[slot(place.kind)] += 1;
        } else {
            done.kept += 1;
        }
    }
    done
}

fn readable(va: usize, bytes: usize) -> bool {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
    };
    // SAFETY: plain data filled in by the query.
    let mut m: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a valid out pointer of the right size.
    let found = unsafe { VirtualQuery(va as *const _, &mut m, size_of_val(&m)) } != 0;
    found
        && m.State == MEM_COMMIT
        && m.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0
        && m.BaseAddress as usize + m.RegionSize >= va + bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console_insn::{emulate, extrq, insertq};

    /// A place replaced at load where a thread faults all the same (one that fetched the old
    /// instruction first) goes on through the replacement recorded there, its stub. The same
    /// bytes at a place not recorded, and other bytes at a recorded place, are not ours.
    #[test]
    fn late_faults_resume_only_through_the_exact_installed_replacement() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        if !std::is_x86_feature_detected!("cmpxchg16b") {
            return;
        }
        // (instruction, its kind)
        let cases: &[(&[u8], ConsoleKind)] = &[
            (&[0xf2, 0x0f, 0x78, 0xc2, 3, 5], ConsoleKind::Insertq),
            (&[0x66, 0x0f, 0x78, 0xc3, 7, 9], ConsoleKind::Extrq),
            (&[0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xd0, 0x72, 0xf4], ConsoleKind::ClzeroLoop),
        ];
        // SAFETY: the test owns the code page.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(page, 0);
            for (i, &(insn, kind)) in cases.iter().enumerate() {
                let rva = 0x600 + 32 * i;
                let site = page + rva;
                let untracked = site + 16;
                std::ptr::copy_nonoverlapping(insn.as_ptr(), site as *mut u8, insn.len());
                let table = [ConsolePlace { rva, kind, bytes: insn }];
                let done = replace_places(&table, page, 4096, Cpu::default());
                assert_eq!(done.replaced[slot(kind)], 1, "{insn:02x?}");

                let patch_len = if insn.len() == 12 { 5 } else { insn.len() };
                let bytes = std::slice::from_raw_parts(site as *const u8, patch_len).to_vec();
                assert_eq!(bytes[0], 0xe9);
                let rel = i32::from_le_bytes(bytes[1..5].try_into().unwrap());
                let resume = (site as u64 + 5).wrapping_add_signed(i64::from(rel));
                let mut late: CONTEXT = std::mem::zeroed();
                late.Rip = site as u64;
                assert_eq!(emulate(&mut late), CONTINUE_EXECUTION, "{insn:02x?}");
                assert_eq!(late.Rip, resume);

                std::ptr::copy_nonoverlapping(bytes.as_ptr(), untracked as *mut u8, bytes.len());
                late.Rip = untracked as u64;
                assert_eq!(emulate(&mut late), 0, "same replacement bytes at an untracked site");
                ((site + patch_len - 1) as *mut u8).write(0xcc);
                late.Rip = site as u64;
                assert_eq!(emulate(&mut late), 0, "different bytes at a tracked site");
                PATCHING.lock().unwrap_or_else(|e| e.into_inner()).remove(&site);
            }
            VirtualFree(page as *mut _, 0, MEM_RELEASE);
        }
    }

    /// A fault on a thread that is writing a replacement (it holds the lock) is not ours.
    #[test]
    fn a_fault_while_writing_does_not_wait_for_the_lock() {
        let mut ctx: CONTEXT = unsafe { std::mem::zeroed() };
        ctx.Rip = 0x1000;
        let _held = PATCHING.lock().unwrap_or_else(|e| e.into_inner());
        WRITING.set(true);
        // SAFETY: returns before the lock and before any read.
        let r = unsafe { resume(&mut ctx) };
        WRITING.set(false);
        assert_eq!(r, 0);
    }

    #[test]
    fn replacements_stay_inside_sixteen_aligned_bytes() {
        let word = u128::from_le_bytes([1, 2, 3, 4, 5, 6, 7, 0x0f, 0x01, 0xfb, 11, 12, 13, 14, 15, 16]);
        let new = with_patch(word, 0x1007, &[0xf3, 0x90, 0x90]).unwrap();
        assert_eq!(new.to_le_bytes(), [1, 2, 3, 4, 5, 6, 7, 0xf3, 0x90, 0x90, 11, 12, 13, 14, 15, 16]);
        assert!(with_patch(word, 0x100d, &[0; 3]).is_some());
        assert!(with_patch(word, 0x100e, &[0; 3]).is_none(), "crosses into the next sixteen");
    }

    /// A replaced `clzero` loop over a line that is committed but write-protected, as the
    /// write watch guards title memory: its plain stores fault into the guard's handler, which
    /// opens the page, and the loop zeroes it (the trap handler refuses such a line).
    #[test]
    fn a_replaced_clzero_loop_on_a_guarded_line_goes_through_the_guard() {
        use windows_sys::Win32::Foundation::STATUS_ACCESS_VIOLATION;
        use windows_sys::Win32::System::Diagnostics::Debug::{
            AddVectoredExceptionHandler, EXCEPTION_POINTERS, RemoveVectoredExceptionHandler,
        };
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READONLY, PAGE_READWRITE, VirtualAlloc,
            VirtualFree, VirtualProtect,
        };
        /// The page the stand-in guard opens, and how often it did.
        static GUARDED: AtomicUsize = AtomicUsize::new(0);
        static OPENED: AtomicUsize = AtomicUsize::new(0);
        /// As the write watch's handler: a write to the guarded page opens it.
        unsafe extern "system" fn guard(info: *mut EXCEPTION_POINTERS) -> i32 {
            // SAFETY: Windows hands the handler a valid record.
            let record = unsafe { &*(*info).ExceptionRecord };
            let page = GUARDED.load(Relaxed);
            let at = record.ExceptionInformation[1];
            if record.ExceptionCode == STATUS_ACCESS_VIOLATION && page != 0 && (page..page + 4096).contains(&at) {
                let mut old = 0;
                // SAFETY: the test's own page.
                unsafe { VirtualProtect(page as *const _, 4096, PAGE_READWRITE, &mut old) };
                OPENED.fetch_add(1, Relaxed);
                return CONTINUE_EXECUTION;
            }
            0
        }
        if !std::is_x86_feature_detected!("cmpxchg16b") {
            return;
        }
        // SAFETY: memory and code of our own; the handler only acts on the guarded page.
        unsafe {
            let code = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) as usize;
            assert!(code != 0 && page != 0);
            // fn(start, end): mov rax, rcx; the loop against rdx at 16; what rax became.
            let mut f = vec![0x48, 0x89, 0xc8];
            f.resize(16, 0x90);
            let lp = [0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xd0, 0x72, 0xf4];
            f.extend(lp);
            f.push(0xc3);
            std::ptr::copy_nonoverlapping(f.as_ptr(), code as *mut u8, f.len());
            let table = [ConsolePlace { rva: 16, kind: ConsoleKind::ClzeroLoop, bytes: Vec::leak(lp.to_vec()) }];
            let done = replace_places(&table, code, 4096, Cpu::default());
            assert_eq!(done.replaced, [0, 0, 1, 0, 0]);

            std::ptr::write_bytes(page as *mut u8, 0xaa, 4096);
            let mut old = 0;
            assert_ne!(VirtualProtect(page as *const _, 4096, PAGE_READONLY, &mut old), 0);
            GUARDED.store(page, Relaxed);
            let handler = AddVectoredExceptionHandler(1, Some(guard));
            assert!(!handler.is_null());
            let opened = OPENED.load(Relaxed);
            let run: extern "system" fn(usize, usize) -> usize = std::mem::transmute(code);
            assert_eq!(run(page + 64, page + 192), page + 192);
            RemoveVectoredExceptionHandler(handler);
            GUARDED.store(0, Relaxed);
            assert!(OPENED.load(Relaxed) > opened, "through the guard");
            let bytes = std::slice::from_raw_parts(page as *const u8, 4096);
            assert!(bytes[64..192].iter().all(|&b| b == 0));
            assert!(bytes[..64].iter().chain(&bytes[192..]).all(|&b| b == 0xaa));
            PATCHING.lock().unwrap_or_else(|e| e.into_inner()).remove(&(code + 16));
            VirtualFree(page as *mut _, 0, MEM_RELEASE);
            VirtualFree(code as *mut _, 0, MEM_RELEASE);
        }
    }

    /// `clzero` loops run as plain stores: the lines they name are zero and no other byte,
    /// and the pointer, the scratch register and the flags come out as from the loop.
    #[test]
    fn a_clzero_loop_becomes_plain_stores() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        if !std::is_x86_feature_detected!("cmpxchg16b") {
            return;
        }
        // Against rdx (rm rax, reg rdx), against rcx, the scratch register, and against r8.
        for (cmp, by) in [([0x48, 0x39, 0xd0], 2), ([0x48, 0x39, 0xc8], 1), ([0x4c, 0x39, 0xc0], 8)] {
            // SAFETY: memory of our own, written and run inside it.
            unsafe {
                let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
                assert_ne!(page, 0);
                // A function of (start, end): the start in rax, the end in its register, the
                // loop at 16, and what rax became.
                let mut code = vec![0x48, 0x89, 0xc8]; // mov rax, rcx
                match by {
                    1 => code.extend([0x48, 0x89, 0xd1]), // mov rcx, rdx
                    8 => code.extend([0x49, 0x89, 0xd0]), // mov r8, rdx
                    _ => {}
                }
                code.resize(16, 0x90);
                let mut lp = vec![0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40];
                lp.extend(cmp);
                lp.extend([0x72, 0xf4]);
                code.extend(&lp);
                code.push(0xc3);
                std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
                let table = [ConsolePlace { rva: 16, kind: ConsoleKind::ClzeroLoop, bytes: Vec::leak(lp.clone()) }];
                let done = replace_places(&table, page, 4096, Cpu::default());
                assert_eq!(done.replaced, [0, 0, 1, 0, 0], "{cmp:02x?}");
                assert_eq!(*((page + 16) as *const u8), 0xe9, "a jump");
                let mut block = vec![0xaau8; 64 * 8 + 64];
                let base = block.as_mut_ptr() as usize;
                let first = base.next_multiple_of(64);
                let run: extern "system" fn(usize, usize) -> usize = std::mem::transmute(page);
                // From inside a line to inside the third: whole lines, one past the end.
                assert_eq!(run(first + 8, first + 130), first + 8 + 128);
                let at = first - base;
                assert!(block[at..at + 128].iter().all(|&b| b == 0));
                assert!(block[..at].iter().chain(&block[at + 128..]).all(|&b| b == 0xaa));
                // An end at the start: one line.
                block.fill(0xaa);
                assert_eq!(run(first, first), first + 64);
                assert!(block[at..at + 64].iter().all(|&b| b == 0) && block[at + 64] == 0xaa);
                PATCHING.lock().unwrap_or_else(|e| e.into_inner()).remove(&(page + 16));
                VirtualFree(page as *mut _, 0, MEM_RELEASE);
            }
        }
        assert!(clzero_stub(0x1000, 0x2000, [0x48, 0x39, 0xc0]).is_none(), "against rax itself");
    }

    /// `extrq` / `insertq` with immediates replaced by SSE2: the result is the emulation's, and
    /// the borrowed register and the others come out as they went in.
    #[test]
    fn an_sse4a_instruction_becomes_sse2() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        if !std::is_x86_feature_detected!("cmpxchg16b") {
            return;
        }
        let (a, b, c) = ([0x0123_4567_89ab_cdefu64, 0x1111_2222_3333_4444], [0xfedc_ba98_7654_3210u64, 0x5555_6666_7777_8888], [7u64, 9]);
        // (instruction, its kind, xmm0 then xmm1 then xmm2 expected after it)
        let cases: [([u8; 6], ConsoleKind, [[u64; 2]; 3]); 6] = [
            ([0xf2, 0x0f, 0x78, 0xc1, 16, 16], ConsoleKind::Insertq, [[insertq(a[0], b[0], 16, 16), 0], b, c]),
            ([0xf2, 0x0f, 0x78, 0xc8, 8, 4], ConsoleKind::Insertq, [a, [insertq(b[0], a[0], 8, 4), 0], c]),
            ([0xf2, 0x0f, 0x78, 0xc0, 4, 60], ConsoleKind::Insertq, [[insertq(a[0], a[0], 4, 60), 0], b, c]),
            ([0xf2, 0x0f, 0x78, 0xc1, 0, 0], ConsoleKind::Insertq, [[b[0], 0], b, c]),
            ([0x66, 0x0f, 0x78, 0xc0, 12, 8], ConsoleKind::Extrq, [[extrq(a[0], 12, 8), 0], b, c]),
            ([0x66, 0x0f, 0x78, 0xc1, 0, 3], ConsoleKind::Extrq, [a, [extrq(b[0], 0, 3), 0], c]),
        ];
        for (insn, kind, want) in cases {
            // SAFETY: memory of our own, written and run inside it.
            unsafe {
                let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
                assert_ne!(page, 0);
                // fn(xmm0 at rcx, xmm1 at rdx, xmm2 at r8): loads them, the instruction at 16,
                // stores them back.
                let mut code = vec![0xf3, 0x0f, 0x6f, 0x01, 0xf3, 0x0f, 0x6f, 0x0a, 0xf3, 0x41, 0x0f, 0x6f, 0x10];
                code.resize(16, 0x90);
                code.extend(insn);
                code.extend([0xf3, 0x0f, 0x7f, 0x01, 0xf3, 0x0f, 0x7f, 0x0a, 0xf3, 0x41, 0x0f, 0x7f, 0x10, 0xc3]);
                std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
                let table = [ConsolePlace { rva: 16, kind, bytes: Vec::leak(insn.to_vec()) }];
                let done = replace_places(&table, page, 4096, Cpu::default());
                assert_eq!(done.replaced[slot(kind)], 1, "{insn:02x?}");
                assert_eq!(*((page + 16) as *const u8), 0xe9, "a jump");
                let (mut x0, mut x1, mut x2) = (a, b, c);
                let run: extern "system" fn(*mut [u64; 2], *mut [u64; 2], *mut [u64; 2]) = std::mem::transmute(page);
                run(&mut x0, &mut x1, &mut x2);
                assert_eq!([x0, x1, x2], want, "{insn:02x?}");
                PATCHING.lock().unwrap_or_else(|e| e.into_inner()).remove(&(page + 16));
                VirtualFree(page as *mut _, 0, MEM_RELEASE);
            }
        }
        assert!(jump(0x1000, 0x9000_0000_0000).is_none(), "out of reach");
    }

    /// The places of a table replaced before anything runs them ([`replace_places`]): an
    /// `insertq` (without and with REX, as the title's) runs without a fault, giving what the
    /// emulation of the same bytes gives, and the place has its record. A place whose bytes or kind differ from the table's is left as it
    /// is.
    #[test]
    fn known_places_are_replaced_before_they_run() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        if !std::is_x86_feature_detected!("cmpxchg16b") {
            return; // nothing is replaced without it
        }
        /// `movdqu xmm(reg), [base]` (`op` 6f) or `movdqu [base], xmm(reg)` (7f), base a
        /// register below r8, or r8 with `disp8`.
        fn movdqu(op: u8, reg: u8, base: u8, disp8: Option<u8>) -> Vec<u8> {
            let rex = 0x40 | (reg >> 3 & 1) << 2 | (base >> 3 & 1);
            let mut code = vec![0xf3];
            if rex != 0x40 {
                code.push(rex);
            }
            code.extend([0x0f, op, (disp8.is_some() as u8) << 6 | (reg & 7) << 3 | (base & 7)]);
            code.extend(disp8);
            code
        }
        let (a, b) = ([0x0123_4567_89ab_cdefu64, 0x1111_2222_3333_4444], [0xfedc_ba98_7654_3210u64, 0x5555_6666_7777_8888]);
        // (instruction, destination, source): the forms of two of the title's places.
        let cases: [(&[u8], u8, u8); 2] =
            [(&[0xf2, 0x0f, 0x78, 0xc1, 0x10, 0x10], 0, 1), (&[0xf2, 0x44, 0x0f, 0x78, 0xcf, 0x08, 0x00], 9, 7)];
        for (insn, dst, src) in cases {
            // SAFETY: memory of our own, written and run inside it; xmm7 and xmm9, which the
            // caller keeps, are saved at r8 and put back.
            unsafe {
                let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
                assert_ne!(page, 0);
                // fn(destination at rcx, source at rdx, room for two at r8): the instruction at
                // 32.
                let mut code = movdqu(0x7f, 7, 8, None);
                code.extend(movdqu(0x7f, 9, 8, Some(16)));
                code.extend(movdqu(0x6f, dst, 1, None));
                code.extend(movdqu(0x6f, src, 2, None));
                code.resize(32, 0x90);
                code.extend(insn);
                code.extend(movdqu(0x7f, dst, 1, None));
                code.extend(movdqu(0x7f, src, 2, None));
                code.extend(movdqu(0x6f, 7, 8, None));
                code.extend(movdqu(0x6f, 9, 8, Some(16)));
                code.push(0xc3);
                std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
                // What the emulation gives for the same bytes, elsewhere in the page.
                let elsewhere = page + 0x800;
                std::ptr::copy_nonoverlapping(insn.as_ptr(), elsewhere as *mut u8, insn.len());
                let mut context: CONTEXT = std::mem::zeroed();
                context.Rip = elsewhere as u64;
                {
                    let x = &mut context.Anonymous.FltSave.XmmRegisters;
                    (x[dst as usize].Low, x[dst as usize].High) = (a[0], a[1] as i64);
                    (x[src as usize].Low, x[src as usize].High) = (b[0], b[1] as i64);
                }
                assert_eq!(emulate(&mut context), CONTINUE_EXECUTION);
                let x = &context.Anonymous.FltSave.XmmRegisters;
                let want = [[x[dst as usize].Low, x[dst as usize].High as u64], [x[src as usize].Low, x[src as usize].High as u64]];
                assert_eq!(want, [[insertq(a[0], b[0], insn[insn.len() - 2], insn[insn.len() - 1]), 0], b]);

                let table = [ConsolePlace { rva: 32, kind: ConsoleKind::Insertq, bytes: insn }];
                // (a CPU that lacks SSE4a and CLZERO: what an Intel CPU gets)
                let done = replace_places(&table, page, 4096, Cpu::default());
                assert_eq!(done, Replaced { replaced: [1, 0, 0, 0, 0], ..Replaced::default() });
                assert_eq!(*((page + 32) as *const u8), 0xe9, "a jump");
                assert!(PATCHING.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&(page + 32)), "the record");
                // No fault: nothing here handles one, and the test would end.
                let (mut x, mut y, mut saved) = (a, b, [[0u64; 2]; 2]);
                let run: extern "system" fn(*mut [u64; 2], *mut [u64; 2], *mut [[u64; 2]; 2]) = std::mem::transmute(page);
                run(&mut x, &mut y, &mut saved);
                assert_eq!([x, y], want, "{insn:02x?}");
                PATCHING.lock().unwrap_or_else(|e| e.into_inner()).remove(&(page + 32));
                VirtualFree(page as *mut _, 0, MEM_RELEASE);
            }
        }

        // Bytes that are not the table's, a kind that is not the bytes', a place past the
        // image: nothing written, nothing recorded.
        // SAFETY: memory of our own.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(page, 0);
            let code = [0xf2, 0x0f, 0x78, 0xc1, 0x10, 0x10, 0x66, 0x0f, 0x78, 0xc0, 0x08, 0x10, 0xc3];
            std::ptr::copy_nonoverlapping(code.as_ptr(), (page + 16) as *mut u8, code.len());
            let table = [
                ConsolePlace { rva: 16, kind: ConsoleKind::Insertq, bytes: &[0xf2, 0x0f, 0x78, 0xc1, 0x08, 0x10] },
                ConsolePlace { rva: 22, kind: ConsoleKind::Insertq, bytes: &[0x66, 0x0f, 0x78, 0xc0, 0x08, 0x10] },
                ConsolePlace { rva: 4094, kind: ConsoleKind::Extrq, bytes: &[0x66, 0x0f, 0x78, 0xc0, 0x08, 0x10] },
            ];
            // (other tests leave records at addresses of pages they freed, which this page may
            // have now: the records here are compared before and after)
            let records = || {
                let installed = PATCHING.lock().unwrap_or_else(|e| e.into_inner());
                [16, 22].map(|at| installed.get(&(page + at)).map(|r| (r.bytes.clone(), r.resume)))
            };
            let before = records();
            let done = replace_places(&table, page, 4096, Cpu::default());
            assert_eq!(done, Replaced { mismatched: 3, ..Replaced::default() });
            assert_eq!(std::slice::from_raw_parts((page + 16) as *const u8, code.len()), code);
            assert_eq!(records(), before);
            VirtualFree(page as *mut _, 0, MEM_RELEASE);
        }
    }

    /// `clzero` loops more than 2 GiB apart (in two images, say) are each replaced: the room
    /// for the stubs is found near each loop, not only near the first one replaced.
    #[test]
    fn clzero_loops_far_apart_are_each_replaced() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        /// Memory at the highest free address (winnt.h).
        const MEM_TOP_DOWN: u32 = 0x0010_0000;
        if !std::is_x86_feature_detected!("cmpxchg16b") {
            return; // nothing is replaced without it
        }
        // A function of (start, end): mov rax, rcx; the loop against rdx at 16; what rax became.
        let mut code = vec![0x48, 0x89, 0xc8];
        code.resize(16, 0x90);
        code.extend([0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xd0, 0x72, 0xf4, 0xc3]);
        // SAFETY: memory of our own, written and run inside it.
        unsafe {
            let low = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            let high =
                VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE | MEM_TOP_DOWN, PAGE_EXECUTE_READWRITE) as usize;
            assert!(low != 0 && high != 0);
            assert!(high.abs_diff(low) > 1 << 32, "{low:#x} and {high:#x} are within reach of each other");
            for page in [high, low] {
                std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
                assert!(patch_clzero(page + 16, &code[16..28]), "the loop at {:#x}", page + 16);
                assert_eq!(*((page + 16) as *const u8), 0xe9, "a jump at {:#x}", page + 16);
                let mut block = vec![0xaau8; 64 * 4];
                let base = block.as_mut_ptr() as usize;
                let first = base.next_multiple_of(64);
                let run: extern "system" fn(usize, usize) -> usize = std::mem::transmute(page);
                assert_eq!(run(first, first + 128), first + 128);
                let at = first - base;
                assert!(block[at..at + 128].iter().all(|&b| b == 0));
                assert!(block[..at].iter().chain(&block[at + 128..]).all(|&b| b == 0xaa));
                PATCHING.lock().unwrap_or_else(|e| e.into_inner()).remove(&(page + 16));
            }
            VirtualFree(low as *mut _, 0, MEM_RELEASE);
            VirtualFree(high as *mut _, 0, MEM_RELEASE);
        }
    }

    /// A loop of a form the stub lacks takes no room: here `cmp rax, rax`.
    #[test]
    fn a_loop_the_stub_cannot_take_reserves_no_room() {
        let code = [0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xc0, 0x72, 0xf4];
        let page = [0u8; 64];
        let at = (page.as_ptr() as usize).next_multiple_of(16);
        assert_eq!(place_insn(ConsoleKind::ClzeroLoop, &code, at), None, "not a loop the table takes");
        let regions = || STUBS.lock().unwrap_or_else(|e| e.into_inner()).len();
        let before = regions();
        for _ in 0..50 {
            // SAFETY: nothing is written at `at` for a loop that is not replaced.
            assert!(!unsafe { patch_clzero(at, &code) });
        }
        // (other tests may reserve a region or two meanwhile)
        let more = regions() - before;
        assert!(more < 10, "{more} regions reserved for a loop that was not replaced");
    }

    /// The gate over made-up CPUs: an AMD one with SSE4a and CLZERO gets nothing replaced (and
    /// not one byte written), an Intel one everything.
    #[test]
    fn the_cpu_decides_what_is_replaced() {
        use ConsoleKind::*;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        let kinds = [Insertq, Extrq, ClzeroLoop, Monitorx, Mwaitx];
        let amd = Cpu { sse4a: true, clzero: true, monitorx: true };
        let intel = Cpu::default();
        assert!(kinds.iter().all(|&k| !replaces(k, amd)));
        assert!(kinds.iter().all(|&k| replaces(k, intel)));
        // An AMD CPU without CLZERO (before Zen): only the loops.
        let older = Cpu { clzero: false, ..amd };
        assert_eq!(kinds.map(|k| replaces(k, older)), [false, false, true, false, false]);

        let insertq: &[u8] = &[0xf2, 0x0f, 0x78, 0xc1, 0x10, 0x10];
        let lp: &[u8] = &[0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x48, 0x39, 0xd0, 0x72, 0xf4];
        // SAFETY: memory of our own, inside the page, which nothing runs.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(page, 0);
            std::ptr::copy_nonoverlapping(insertq.as_ptr(), (page + 0x100) as *mut u8, insertq.len());
            std::ptr::copy_nonoverlapping(lp.as_ptr(), (page + 0x120) as *mut u8, lp.len());
            let table = [
                ConsolePlace { rva: 0x100, kind: Insertq, bytes: insertq },
                ConsolePlace { rva: 0x120, kind: ClzeroLoop, bytes: lp },
            ];
            let before = std::slice::from_raw_parts(page as *const u8, 4096).to_vec();
            let done = replace_places(&table, page, 4096, amd);
            assert_eq!(done, Replaced { native: 2, ..Replaced::default() });
            assert!(std::slice::from_raw_parts(page as *const u8, 4096) == &before[..], "not one byte written");
            VirtualFree(page as *mut _, 0, MEM_RELEASE);
        }
    }

    /// The build table's entries decode as their kinds (the forms `place_insn` takes).
    #[test]
    fn the_title_forms_decode_as_their_kinds() {
        let at = 0x1_4000_0000;
        let insertq = [0xf2, 0x44, 0x0f, 0x78, 0xcf, 0x08, 0x00];
        assert_eq!(place_insn(ConsoleKind::Insertq, &insertq, at), Some(Insn::Insertq { dst: 9, src: 7, len: 8, idx: 0 }));
        assert_eq!(place_insn(ConsoleKind::Extrq, &insertq, at), None);
        let lp = [0x0f, 0x01, 0xfc, 0x48, 0x83, 0xc0, 0x40, 0x4c, 0x39, 0xd0, 0x72, 0xf4];
        assert_eq!(place_insn(ConsoleKind::ClzeroLoop, &lp, at), Some(Insn::ClzeroLoop));
        assert_eq!(place_insn(ConsoleKind::Extrq, &[0x66, 0x0f, 0x78, 0xc0, 0x08, 0x10], at), Some(Insn::Extrq { dst: 0, len: 8, idx: 16 }));
        assert_eq!(place_insn(ConsoleKind::Insertq, &[0xf2, 0x0f, 0x78, 0xc1, 0x10, 0x10, 0x90], at), None, "more than the instruction");
        assert_eq!(place_insn(ConsoleKind::ClzeroLoop, &[0x0f, 0x01, 0xfa], at), None, "a monitorx");
        assert_eq!(place_insn(ConsoleKind::Monitorx, &[0x0f, 0x01, 0xfa], at), Some(Insn::Monitorx));
        assert_eq!(place_insn(ConsoleKind::Mwaitx, &[0x0f, 0x01, 0xfb], at), Some(Insn::Mwaitx));
        assert_eq!(place_insn(ConsoleKind::Mwaitx, &[0x0f, 0x01, 0xfa], at), None, "a monitorx");
    }

    /// The title's wait, `monitorx; look; mwaitx; look`, runs with the pair replaced where it
    /// stands: every register but the one it reads into comes out as it went in, and a thread
    /// that faults late at the place goes on there.
    #[test]
    fn the_wait_pair_is_replaced_where_it_stands() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
        };
        if !std::is_x86_feature_detected!("cmpxchg16b") {
            return;
        }
        // fn(at): mov rax, rcx; monitorx; mov ecx, 2; mwaitx; mov rax, [rax]; ret
        let code: &[u8] =
            &[0x48, 0x89, 0xc8, 0x0f, 0x01, 0xfa, 0xb9, 2, 0, 0, 0, 0x0f, 0x01, 0xfb, 0x48, 0x8b, 0x00, 0xc3];
        let table = [
            ConsolePlace { rva: 3, kind: ConsoleKind::Monitorx, bytes: &[0x0f, 0x01, 0xfa] },
            ConsolePlace { rva: 11, kind: ConsoleKind::Mwaitx, bytes: &[0x0f, 0x01, 0xfb] },
        ];
        // SAFETY: the test owns the code page and runs it only once it is replaced.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) as usize;
            assert_ne!(page, 0);
            std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            let done = replace_places(&table, page, 4096, Cpu::default());
            assert_eq!(done, Replaced { replaced: [0, 0, 0, 1, 1], ..Replaced::default() });
            let now = std::slice::from_raw_parts(page as *const u8, code.len());
            assert_eq!(now[3..6], FOR_MONITORX);
            assert_eq!(now[11..14], FOR_MWAITX);
            assert!((0..code.len()).all(|i| (3..6).contains(&i) || (11..14).contains(&i) || now[i] == code[i]));
            let wait: extern "system" fn(*const u64) -> u64 = std::mem::transmute(page);
            assert_eq!(wait(&0x1234_5678_9abc), 0x1234_5678_9abc);
            for place in &table {
                let mut late: CONTEXT = std::mem::zeroed();
                late.Rip = (page + place.rva) as u64;
                assert_eq!(emulate(&mut late), CONTINUE_EXECUTION);
                assert_eq!(late.Rip, (page + place.rva) as u64);
                PATCHING.lock().unwrap_or_else(|e| e.into_inner()).remove(&(page + place.rva));
            }
            VirtualFree(page as *mut _, 0, MEM_RELEASE);
        }
    }
}
