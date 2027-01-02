//! The engine's own asynchronous compute beside eight recording threads: by default on NVIDIA's cards with more than 8 GB and with ray tracing.
//! `DARNER_PARALLEL_COMPUTE=0`, or the row "Asynchronous compute" on Off, leaves it out; `1`, or On, takes it on smaller cards of NVIDIA's too.
//!
//! With it each recording thread has a second context, for the card's compute queues. The build counts on five such threads and the render
//! thread, so with more ([`super::threads`]) it was turned off. What it has a fixed number of, and what is done about each:
//!
//! * **Rows of a texture's state record**: one for each context, twelve, an entry of eight bytes for each part of the texture in each. The size
//!   is worked out with one `lea r, [r + 2 r]` wherever it is needed (the allocation, the clearing, and five places that look for the clear
//!   value behind the rows): `[r + 4 r]` makes it twenty. The build's twelve stay the graphics contexts', the compute contexts get the ones
//!   behind them ([`context_made`]). So what else goes by twelve and is the graphics contexts' alone stays as it is: the arrays of what is drawn
//!   at once.
//! * **Six arrays by the row** which both kinds of context use, or may: moved to memory of ours, with room for all rows.
//! * **The record's twelve words at +0x50**, one for each context: the number of its list the texture was last noted in. A thirteenth would lie
//!   on the record's count. All six instructions that use them take a table of ours ([`WORDS`]).
//! * **The compute contexts' numbers**, a bit of a byte for each, six of them set: as many as there are threads. A context's number and five is
//!   its queue's number, which stands in the top byte of everything that is waited for: two places ask whether it is one of the six.
//!   From 11 on the build's numbers are its recording threads', and a place of a thread's own is worked out from them; for 5 to 10 that is none
//!   (-1). A compute context has none whatever its number ([`NO_PLACE`]).
//! * **By the queue's number**: what was sent last (moved), and the queue object's rings, six in a block of their own ([`queue_made`]).
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicUsize, Ordering::*};

/// The build's rows, and those there are with this.
const BUILT_ROWS: usize = 12;
const ROWS: usize = 20;
/// The first compute queue's number.
const FIRST: u8 = 5;

/// `lea r, [r + 2 r]` of the rows' size: where its last byte is, that byte as it is and as it is to be.
const SIZES: [(usize, &[u8], &[u8]); 7] = [
    (0x48_D84C, &[0x8D, 0x04, 0x40], &[0x8D, 0x04, 0x80]),
    (0x48_D9B4, &[0x4B, 0x8D, 0x14, 0x40], &[0x4B, 0x8D, 0x14, 0x80]),
    (0x16_4EA3, &[0x48, 0x8D, 0x14, 0x52], &[0x48, 0x8D, 0x14, 0x92]),
    (0x193_E0A5, &[0x48, 0x8D, 0x0C, 0x49], &[0x48, 0x8D, 0x0C, 0x89]),
    (0x193_E0DA, &[0x48, 0x8D, 0x0C, 0x49], &[0x48, 0x8D, 0x0C, 0x89]),
    (0x50A_62BA, &[0x48, 0x8D, 0x0C, 0x49], &[0x48, 0x8D, 0x0C, 0x89]),
    (0x50A_6468, &[0x48, 0x8D, 0x0C, 0x49], &[0x48, 0x8D, 0x0C, 0x89]),
];

/// `lea ecx, [rax - 11]; cmp ecx, -7`: whether a queue's number is one of 5 to 10.
const CHECKS: [usize; 2] = [0x4DA_D00A, 0x4FB_0A5D];

/// An array of the build's: where it is, the length for all rows or queues, what fills it, and the 32-bit displacements of the
/// instructions that address it (each ends with its instruction).
struct Moved {
    rva: usize,
    len: usize,
    fill: u8,
    uses: &'static [usize],
}

const MOVED: [Moved; 7] = [
    // The number of the list a context last did it for, and what it was: 0x80 bytes each.
    Moved { rva: 0x75E_8F34, len: ROWS * 4, fill: 0, uses: &[0x4E3_D990, 0x4E3_DB64, 0x52A_0B16, 0x6B_622F, 0x4FA_2E1F] },
    Moved { rva: 0x75E_8F80, len: ROWS * 0x80, fill: 0, uses: &[0x4E3_D997, 0x4E3_DB6B, 0x52A_0B20, 0x6B_623C, 0x4FA_2E29] },
    // What was made of it then, 0x1E0 bytes each. (Behind the build's twelve lie pointers of its own.)
    Moved { rva: 0x75E_9580, len: ROWS * 0x1E0, fill: 0, uses: &[0x4E3_DAAA, 0x4E3_DC73, 0x52A_0F12, 0x6B_65CE, 0x4FA_31E9] },
    // What a context set aside to have it back later, 0x288 bytes each.
    Moved { rva: 0x766_3CF0, len: ROWS * 0x288, fill: 0, uses: &[0x53F_9FBA, 0x53F_A0AA] },
    // An object for each context, made at its first use, and what is to run when the context goes.
    Moved { rva: 0x75E_7EC0, len: ROWS * 8, fill: 0, uses: &[0x249_0D40, 0x4E6_B0A0] },
    Moved { rva: 0x75E_7F20, len: ROWS * 8, fill: 0, uses: &[0x249_0D5D, 0x4E6_B100] },
    // What was sent last to each queue. (The build fills its eleven with ones when it begins; nobody but these two looks at them.)
    Moved { rva: 0x75D_F050, len: 16 * 8, fill: 0xFF, uses: &[0x4FB_3B36, 0x9_4521] },
];

/// In what begins a compute context's list: the call that makes a thread's place of its number, and `mov eax, -1` for it.
const NO_PLACE: (usize, [u8; 5], [u8; 5]) = (0x555_E629, [0xE8, 0xB2, 0xBD, 0x92, 0xFF], [0xB8, 0xFF, 0xFF, 0xFF, 0xFF]);

/// `mov byte [numbers], 0x3F`: a bit for each compute context's number.
const NUMBERS: (usize, [u8; 7]) = (0x247_1140, [0xC6, 0x05, 0xCE, 0x6A, 0x17, 0x05, 0x3F]);
/// The call of `context_row(ctx)` in the constructor of a compute context, that function, and the word of rows nobody has.
const ROW_TAKEN: (usize, [u8; 5]) = (0x1BD_0875, [0xE8, 0x76, 0xD0, 0xF7, 0xFF]);
const TAKE_ROW: usize = 0x1B4_D8F0;
const FREE_ROWS: usize = 0x75E_7EB8;
/// In a context: its row.
const ROW: usize = 0x1_2190;

/// In the queue object: its rings' block, the number of the first, how many. A ring's length.
const RINGS: usize = 0x18;
const RINGS_FIRST: usize = 0x20;
const RINGS_COUNT: usize = 0x24;
const RING: usize = 0x210;
const BUILT_RINGS: u32 = 6;

static BASE: AtomicUsize = AtomicUsize::new(0);
static THREADS: AtomicUsize = AtomicUsize::new(0);
static MADE: AtomicU32 = AtomicU32::new(0);

/// For each texture (by the number at +0x12 of it) and row: the number of the context's list it was last noted in.
static WORDS: AtomicUsize = AtomicUsize::new(0);
const WORDS_EACH: usize = 32;

/// The instructions that use a record's words, and what does the same with [`WORDS`]. None of them hands flags on.
const WORD_USES: [(usize, [u8; 5], unsafe extern "C" fn()); 6] = [
    (0x4DB_D748, [0x41, 0x8B, 0x5C, 0xAD, 0x50], larp_word_load_first),
    (0x4DB_D7F2, [0x41, 0x89, 0x74, 0xAD, 0x50], larp_word_store_first),
    (0x4DB_E4EA, [0x47, 0x8B, 0x6C, 0xBE, 0x50], larp_word_load_second),
    (0x4DB_E584, [0x43, 0x89, 0x6C, 0xBE, 0x50], larp_word_store_second),
    (0x153_31EE, [0x41, 0x89, 0x54, 0x82, 0x50], larp_word_mark_r8),
    (0x153_3215, [0x41, 0x89, 0x54, 0x80, 0x50], larp_word_mark_r9),
];

unsafe extern "C" {
    fn larp_word_load_first();
    fn larp_word_store_first();
    fn larp_word_load_second();
    fn larp_word_store_second();
    fn larp_word_mark_r8();
    fn larp_word_mark_r9();
}

// Each keeps every register but the one the title's instruction loads. The texture, the row and the value are where the title's code has them there:
// first: r15, rbp, ebx or esi; second: rdi, r15, r13d or ebp; mark: the texture of the list's entry r8 or r9, rax, edx.
std::arch::global_asm!(
    "
    .globl larp_word_load_first
larp_word_load_first:
    push rax
    movzx eax, word ptr [r15 + 0x12]
    shl rax, 5
    add rax, rbp
    mov rbx, qword ptr [rip + {words}]
    mov ebx, dword ptr [rbx + rax*4]
    pop rax
    ret
    .globl larp_word_store_first
larp_word_store_first:
    push rax
    push rcx
    movzx eax, word ptr [r15 + 0x12]
    shl rax, 5
    add rax, rbp
    mov rcx, qword ptr [rip + {words}]
    mov dword ptr [rcx + rax*4], esi
    pop rcx
    pop rax
    ret
    .globl larp_word_load_second
larp_word_load_second:
    push rax
    movzx eax, word ptr [rdi + 0x12]
    shl rax, 5
    add rax, r15
    mov r13, qword ptr [rip + {words}]
    mov r13d, dword ptr [r13 + rax*4]
    pop rax
    ret
    .globl larp_word_store_second
larp_word_store_second:
    push rax
    push rcx
    movzx eax, word ptr [rdi + 0x12]
    shl rax, 5
    add rax, r15
    mov rcx, qword ptr [rip + {words}]
    mov dword ptr [rcx + rax*4], ebp
    pop rcx
    pop rax
    ret
    .globl larp_word_mark_r8
larp_word_mark_r8:
    push rax
    push rcx
    mov rcx, qword ptr [r8 + 8]
    movzx ecx, word ptr [rcx + 0x12]
    shl rcx, 5
    add rax, rcx
    mov rcx, qword ptr [rip + {words}]
    mov dword ptr [rcx + rax*4], edx
    pop rcx
    pop rax
    ret
    .globl larp_word_mark_r9
larp_word_mark_r9:
    push rax
    push rcx
    mov rcx, qword ptr [r9 + 8]
    movzx ecx, word ptr [rcx + 0x12]
    shl rcx, 5
    add rax, rcx
    mov rcx, qword ptr [rip + {words}]
    mov dword ptr [rcx + rax*4], edx
    pop rcx
    pop rax
    ret
    ",
    words = sym WORDS,
);

/// Whether it is on: the card that draws is NVIDIA's, rays find something, and the card has more than 8 GB, unless the player says yes or no. It was
/// measured on those cards alone (1.0 to 1.5 ms less for a frame at 2560x1440 on two PCs, for up to 170 MiB more of the card's memory); on others the
/// engine's switch for its compute queue stays off, and whatever relies on that queue being idle there can go on doing so. Without rays
/// the light estimate (`render/estimate.rs`) stands in for them, whose passes behind the engine's programs share their buffers: on one queue they
/// come one after the other. The card and the settings have to be there ([`crate::render::rays`]).
pub(super) fn asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        // (Path tracing needs one queue, whatever the variable says.)
        let variable = std::env::var("DARNER_PARALLEL_COMPUTE").ok().filter(|_| !crate::render::vipt::holds());
        let said = said(variable.as_deref(), crate::settings::async_compute());
        let fits = crate::render::card_is_nvidias() && crate::render::rays();
        let memory = crate::render::limit::of(crate::render::card_memory());
        let on = is_for(said, fits, memory);
        if !on && said == Some(true) {
            tracing::info!("parallel compute: only on NVIDIA's cards and with ray tracing, so it stays off");
        } else if !on && said == Some(false) && fits {
            tracing::info!("parallel compute: off, as the settings say");
        } else if said.is_none() {
            // (So that a player's log tells whether the row on Off changes anything.)
            tracing::info!("parallel compute: {} by default, NVIDIA's card with ray tracing: {fits}, {} MiB", if on { "on" } else { "off" }, memory >> 20);
        }
        on
    })
}

/// What the player says: the variable, or else the row.
fn said(variable: Option<&str>, row: Option<bool>) -> Option<bool> {
    match variable.map(str::trim) {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => row,
    }
}

/// `fits`: the card and the settings are those it was made for. `memory`: the card's, in bytes (0: nobody knows).
fn is_for(said: Option<bool>, fits: bool, memory: u64) -> bool {
    /// (Cards of 8 GB say a little less or more than that.)
    const SMALL: u64 = (8 * 1024 + 512) << 20;
    fits && said.unwrap_or(memory > SMALL)
}

/// The bytes of all rows of a state record for one part of its texture. Behind the rows of all parts lies the clear value.
#[inline]
pub(crate) fn rows_size() -> usize {
    8 * if BASE.load(Relaxed) == 0 { BUILT_ROWS } else { ROWS }
}

/// Makes room for `threads` compute contexts. Nothing is changed when one place is not as it should be.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(super) unsafe fn install(base: usize, threads: usize) -> Result<(), String> {
    if !(1..=8).contains(&threads) {
        return Err(format!("no room for {threads} compute contexts"));
    }
    let mut all: Vec<(usize, Vec<u8>, Vec<u8>)> = SIZES.iter().map(|&(rva, old, new)| (rva, old.to_vec(), new.to_vec())).collect();
    let (last, count) = (FIRST + threads as u8 - 1, threads as u8);
    for rva in CHECKS {
        all.push((rva, vec![0x8D, 0x48, 0xF5, 0x83, 0xF9, 0xF9], vec![0x8D, 0x48, (last + 1).wrapping_neg(), 0x83, 0xF9, (count + 1).wrapping_neg()]));
    }
    all.push((NO_PLACE.0, NO_PLACE.1.to_vec(), NO_PLACE.2.to_vec()));
    let mut numbers = NUMBERS.1.to_vec();
    numbers[6] = ((1u32 << threads) - 1) as u8;
    all.push((NUMBERS.0, NUMBERS.1.to_vec(), numbers));
    for m in &MOVED {
        let home = darner_loader::near_data(base + m.rva, m.len).map_err(|e| e.to_string())?;
        // SAFETY: that many bytes of ours.
        unsafe { std::ptr::write_bytes(home as *mut u8, m.fill, m.len) };
        for &at in m.uses {
            let to = |target: usize| i32::try_from(target as i64 - (base + at + 4) as i64).map(|d| d.to_le_bytes().to_vec());
            let (old, new) = (to(base + m.rva), to(home));
            all.push((at, old.map_err(|e| e.to_string())?, new.map_err(|_| format!("title+{at:#x} does not reach"))?));
        }
    }
    for (rva, old, _) in WORD_USES {
        // SAFETY: code of the image, by contract.
        if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, old.len()) } != old {
            return Err(format!("title+{rva:#x} is not what it should be"));
        }
    }
    for (rva, old, _) in all.iter().map(|(a, b, c)| (*a, b.as_slice(), c)).chain([(ROW_TAKEN.0, ROW_TAKEN.1.as_slice(), &Vec::new())]) {
        // SAFETY: code of the image, by contract.
        if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, old.len()) } != old {
            return Err(format!("title+{rva:#x} is not what it should be"));
        }
    }
    // SAFETY (all): by contract, and the bytes were just compared.
    unsafe { darner_loader::call_site(base + ROW_TAKEN.0, &ROW_TAKEN.1, context_made as *const () as usize) }.map_err(|e| e.to_string())?;
    // (Never freed; the system gives only the pages that are used.)
    WORDS.store(Box::leak(vec![0u32; (1 << 16) * WORDS_EACH].into_boxed_slice()).as_ptr() as usize, Release);
    for (rva, old, routine) in WORD_USES {
        // `jmp [rip]` and the routine's address: the title's call of the stub goes on into the routine, which returns to the title.
        let mut stub = vec![0xFF, 0x25, 0, 0, 0, 0];
        stub.extend((routine as usize as u64).to_le_bytes());
        unsafe { darner_loader::call_stub(base + rva, &old, &stub) }.map_err(|e| format!("title+{rva:#x}: {e}"))?;
    }
    BASE.store(base, Relaxed);
    THREADS.store(threads, Relaxed);
    for (rva, old, new) in &all {
        // (One that fails here leaves the image half changed: the caller's error ends the start.)
        unsafe { darner_loader::patch(base + rva, old, new) }.map_err(|e| format!("title+{rva:#x}: {e}"))?;
    }
    Ok(())
}

/// In place of the call that gives a compute context its row: that call, then the row goes back and it has one behind the build's.
extern "system" fn context_made(ctx: usize) -> usize {
    let base = BASE.load(Relaxed);
    // SAFETY: the function the title's call names, with its argument; the row it stored, and the word it took it from.
    unsafe {
        let take: extern "system" fn(usize) -> usize = std::mem::transmute(base + TAKE_ROW);
        let result = take(ctx);
        let (row, n) = ((ctx + ROW) as *mut u32, MADE.fetch_add(1, Relaxed));
        if (n as usize) < ROWS - BUILT_ROWS && row.read() < BUILT_ROWS as u32 {
            (*((base + FREE_ROWS) as *const AtomicU16)).fetch_or(1 << row.read(), AcqRel);
            row.write(BUILT_ROWS as u32 + n);
            tracing::info!("parallel compute: context {n} has row {}", BUILT_ROWS as u32 + n);
        } else {
            tracing::warn!("parallel compute: a context too many ({n}); it keeps row {}", row.read());
        }
        result
    }
}

/// Behind the constructor of the queue object (`this`): rings for all numbers. `allocate`: the title's own, for it frees them.
///
/// # Safety
/// `this` was just made and nobody else knows it.
pub(super) unsafe fn queue_made(this: usize, allocate: extern "system" fn(usize) -> usize) {
    // SAFETY: as this function's contract. (No threads: nobody asked for it.)
    unsafe { rings_for(THREADS.load(Relaxed) as u32, this, allocate) }
}

/// # Safety
/// As [`queue_made`].
unsafe fn rings_for(threads: u32, this: usize, allocate: extern "system" fn(usize) -> usize) {
    if threads <= BUILT_RINGS {
        return;
    }
    // SAFETY: the object as its constructor left it; the new block is as long as is written.
    unsafe {
        let (rings, count) = ((this + RINGS) as *mut usize, (this + RINGS_COUNT) as *mut u32);
        if ((this + RINGS_FIRST) as *const u8).read() != FIRST || count.read() != BUILT_RINGS {
            tracing::warn!("parallel compute: the queue's rings are not what they should be");
            return;
        }
        let (old, new) = (rings.read(), allocate(threads as usize * RING));
        for n in 0..threads as usize {
            // (All are alike when they are new.)
            std::ptr::copy_nonoverlapping((old + n.min(BUILT_RINGS as usize - 1) * RING) as *const u8, (new + n * RING) as *mut u8, RING);
        }
        rings.write(new);
        count.write(threads);
        tracing::info!("parallel compute: {threads} rings");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the processor makes of `lea ecx, [rax - a]; cmp ecx, b; ja`.
    fn taken(number: u8, a: u8, b: u8) -> bool {
        u32::from(number).wrapping_add_signed(i32::from(a as i8)) > i32::from(b as i8) as u32
    }

    #[test]
    fn large_cards_have_it_unless_the_player_says_no() {
        const GB: u64 = 1 << 30;
        assert!(is_for(None, true, 12 * GB) && is_for(None, true, 10 * GB));
        assert!(!is_for(None, true, 8 * GB) && !is_for(None, true, 8188 << 20) && !is_for(None, true, 0), "small, or nobody knows");
        assert!(!is_for(None, false, 24 * GB) && !is_for(Some(true), false, 24 * GB), "another maker's card, or no rays");
        assert!(is_for(Some(true), true, 8 * GB) && !is_for(Some(false), true, 24 * GB));
        assert_eq!([said(Some(" 1 "), Some(false)), said(Some("0"), Some(true)), said(Some(""), Some(false)), said(None, Some(true)), said(None, None)], [Some(true), Some(false), Some(false), Some(true), None]);
    }

    #[test]
    fn the_checks_take_just_the_queues_there_are() {
        assert!((0..=255).all(|n| taken(n, 0xF5, 0xF9) == (5..=10).contains(&n)), "the build's");
        for threads in 1..=8u8 {
            let last = FIRST + threads - 1;
            assert!((0..=255).all(|n| taken(n, (last + 1).wrapping_neg(), (threads + 1).wrapping_neg()) == (FIRST..=last).contains(&n)), "{threads}");
        }
    }

    #[test]
    fn the_sizes_are_those_of_twenty_rows() {
        for (_, old, new) in SIZES {
            let (o, n) = (old[old.len() - 1], new[new.len() - 1]);
            assert_eq!(old[..old.len() - 1], new[..new.len() - 1]);
            // The same register twice, and only the factor is another: 2 before, 4 now.
            assert_eq!((o >> 6, n >> 6, o & 0x3F, o & 7), (1, 2, n & 0x3F, o >> 3 & 7));
        }
        assert_eq!((3 * 32 / 8, 5 * 32 / 8), (BUILT_ROWS, ROWS));
        assert_eq!(rows_size(), 0x60);
    }

    #[test]
    fn the_replaced_call_names_the_function_called() {
        let (at, old) = ROW_TAKEN;
        assert_eq!((at + 5).wrapping_add_signed(i32::from_le_bytes(old[1..].try_into().unwrap()) as isize), TAKE_ROW);
        let (at, old, _) = NO_PLACE;
        assert_eq!((at + 5).wrapping_add_signed(i32::from_le_bytes(old[1..].try_into().unwrap()) as isize), 0x4E8_A3E0);
    }

    #[test]
    fn a_texture_has_a_word_for_each_row() {
        let table = Box::leak(vec![0u32; 3 * WORDS_EACH].into_boxed_slice());
        let mut texture = [0u16; 16];
        texture[9] = 2;
        let entry = [0usize, texture.as_ptr() as usize];
        WORDS.store(table.as_mut_ptr() as usize, Relaxed);
        // SAFETY: the registers are as the routines say, the memory is this test's; they keep all else.
        unsafe {
            let (kept_a, kept_c): (u64, u64);
            std::arch::asm!("call {f}", f = sym larp_word_mark_r8, inout("rax") 19u64 => kept_a, inout("rcx") 5u64 => kept_c, in("rdx") 77u64, in("r8") entry.as_ptr());
            assert_eq!((kept_a, kept_c), (19, 5));
            std::arch::asm!("call {f}", f = sym larp_word_mark_r9, in("rax") 12u64, in("rcx") 5u64, in("rdx") 78u64, in("r9") entry.as_ptr());
            let read: u64;
            std::arch::asm!("call {f}", f = sym larp_word_load_second, in("rdi") texture.as_ptr(), in("r15") 19u64, out("r13") read);
            assert_eq!(read, 77);
            let read: u64;
            std::arch::asm!("push rbx", "push rbp", "mov rbp, 12", "call {f}", "mov {o}, rbx", "pop rbp", "pop rbx", f = sym larp_word_load_first, o = out(reg) read, in("r15") texture.as_ptr());
            assert_eq!(read, 78);
            std::arch::asm!("push rsi", "push rbp", "mov rbp, 3", "mov esi, 79", "call {f}", "pop rbp", "pop rsi", f = sym larp_word_store_first, in("r15") texture.as_ptr());
            std::arch::asm!("push rbp", "mov ebp, 80", "call {f}", "pop rbp", f = sym larp_word_store_second, in("rdi") texture.as_ptr(), in("r15") 4u64);
        }
        let set: Vec<_> = table.iter().enumerate().filter(|(_, v)| **v != 0).map(|(i, v)| (i - 2 * WORDS_EACH, *v)).collect();
        assert_eq!(set, [(3, 79), (4, 80), (12, 78), (19, 77)]);
        assert!(ROWS <= WORDS_EACH);
    }

    #[test]
    fn a_queue_gets_rings_for_all_threads() {
        extern "system" fn allocate(size: usize) -> usize {
            Box::leak(vec![0u64; size.div_ceil(8)].into_boxed_slice()).as_ptr() as usize
        }
        let old = allocate(6 * RING);
        let this = allocate(0x40);
        // SAFETY: blocks of this test.
        unsafe {
            for n in 0..6 { ((old + n * RING + 0x200) as *mut u64).write(7) }
            ((this + RINGS) as *mut usize).write(old);
            ((this + RINGS_FIRST) as *mut u8).write(FIRST);
            ((this + RINGS_COUNT) as *mut u32).write(6);
            rings_for(0, this, allocate);
            assert_eq!(((this + RINGS) as *const usize).read(), old, "nobody asked for it");
            rings_for(8, this, allocate);
            let new = ((this + RINGS) as *const usize).read();
            assert!(new != old && ((this + RINGS_COUNT) as *const u32).read() == 8);
            assert!((0..8).all(|n| ((new + n * RING + 0x200) as *const u64).read() == 7));
        }
    }
}
