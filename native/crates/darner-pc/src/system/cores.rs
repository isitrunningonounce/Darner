//! A processor made of several pieces, each with a cache of its own (docs/PC_SYSTEM.md, "Threads").
//!
//! What threads share goes the long way round when they stand on different pieces (the two chiplets of a Ryzen 9), and Windows spreads the game's many
//! threads over all of them. On the player's word (the menu's row `cores`, `DARNER_CORES=ccd`) the process keeps to one: that with the largest cache,
//! the first where they are alike. It is a wish: Windows still goes elsewhere when it has to. What works behind the game, making pipelines and
//! reading files, stays free ([`anywhere`]), so that it takes nothing from the game while the other piece idles.
//!
//! The same on a processor with fast and slow cores (Intel's from the 12th generation on): there it keeps to the fast ones, which Windows else mixes
//! with the slow.
//!
//! Never by itself: players of the same processor measured both, fewer long frames and more of them. The rule of which piece is Darner's
//! (`darner-hle` `placement.rs`), as is the variable's name.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::SystemInformation::*;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, SetProcessDefaultCpuSets, SetThreadSelectedCpuSets};

/// The fewest cores of a piece the game is kept to: the console gives it seven, and six with two threads each have carried it.
const LEAST: usize = 6;

/// A processor as Windows counts them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct One {
    id: u32,
    group: u16,
    number: u8,
    core: u8,
    /// Which last cache it stands under; counted in its group.
    cache: u8,
    /// The lower, the slower (all alike on most).
    class: u8,
}

/// A cache of the third level: its group, the processors under it, and its bytes.
type Cache = (u16, u64, u32);

struct Pieces {
    /// The names Windows has for the processors of the piece the game is kept to.
    best: Vec<u32>,
    all: Vec<u32>,
    said: String,
}

/// The fast cores of a processor that has slow ones too, if they could carry the game alone. (Some have three kinds: only the fastest counts.)
fn fast(all: &[One]) -> Option<Pieces> {
    let fastest = all.iter().map(|one| one.class).max()?;
    let of: Vec<_> = all.iter().filter(|one| one.class == fastest).collect();
    let cores = |of: &mut dyn Iterator<Item = &One>| of.map(|one| (one.group, one.core)).collect::<BTreeSet<_>>().len();
    let (fast, whole) = (cores(&mut of.iter().copied()), cores(&mut all.iter()));
    if fast < LEAST || of.len() == all.len() {
        return None;
    }
    let said = format!("the {fast} fast cores of {whole}: {} processors", of.len());
    Some(Pieces { best: of.iter().map(|one| one.id).collect(), all: all.iter().map(|one| one.id).collect(), said })
}

/// The piece the game is kept to; none where there are not two that could carry it.
fn best(all: &[One], caches: &[Cache]) -> Option<Pieces> {
    let mut pieces: BTreeMap<(u16, u8), Vec<One>> = BTreeMap::new();
    for one in all {
        pieces.entry((one.group, one.cache)).or_default().push(*one);
    }
    if let Some(fast) = fast(all) {
        return Some(fast);
    }
    pieces.retain(|_, of| of.iter().map(|one| one.core).collect::<BTreeSet<_>>().len() >= LEAST);
    if pieces.len() < 2 {
        return None;
    }
    let under = |one: &One| caches.iter().filter(|c| c.0 == one.group && one.number < 64 && c.1 >> one.number & 1 != 0).map(|c| c.2).max().unwrap_or(0);
    let bytes = |of: &[One]| of.iter().map(under).max().unwrap_or(0);
    // (Of several that are the largest, the first: they come in order.)
    let most = pieces.values().map(|of| bytes(of)).max()?;
    let of = pieces.values().find(|of| bytes(of) == most)?;
    let (first, last) = (of.iter().map(|one| one.number).min()?, of.iter().map(|one| one.number).max()?);
    let said = format!("one of {} pieces, with {} MiB of cache: {} processors, {first} to {last}", pieces.len(), most >> 20, of.len());
    Some(Pieces { best: of.iter().map(|one| one.id).collect(), all: all.iter().map(|one| one.id).collect(), said })
}

/// Reads what Windows writes as entries that begin with, or say behind another word, how long they are. `ask` fills the room and says how much it takes.
fn entries(size_at: usize, ask: impl Fn(*mut u8, u32, &mut u32) -> i32) -> Vec<Vec<u8>> {
    let mut bytes = 0u32;
    ask(std::ptr::null_mut(), 0, &mut bytes);
    // (As words of eight bytes: the entries hold some.)
    let mut room = vec![0u64; (bytes as usize).div_ceil(8)];
    if bytes == 0 || ask(room.as_mut_ptr().cast(), bytes, &mut bytes) == 0 {
        return Vec::new();
    }
    let text: Vec<u8> = room.iter().flat_map(|word| word.to_le_bytes()).take(bytes as usize).collect();
    let mut rest = &text[..];
    let mut found = Vec::new();
    while let Some(size) = rest.get(size_at..size_at + 4).map(|s| number(s) as usize).filter(|&size| size >= 8 && size <= rest.len()) {
        found.push(rest[..size].to_vec());
        rest = &rest[size..];
    }
    found
}

fn number(bytes: &[u8]) -> u64 {
    bytes.iter().rev().fold(0, |all, &byte| all << 8 | u64::from(byte))
}

/// This computer's processors.
fn processors() -> Vec<One> {
    // SAFETY: Windows writes as much as it is told there is room for.
    let ask = |at: *mut u8, room, bytes: &mut u32| unsafe { GetSystemCpuSetInformation(at.cast(), room, bytes, GetCurrentProcess(), 0) };
    // `SYSTEM_CPU_SET_INFORMATION`: size, kind (0), then its name, group, number, core and last cache.
    let of = |e: &Vec<u8>| One { id: number(&e[8..12]) as u32, group: number(&e[12..14]) as u16, number: e[14], core: e[15], cache: e[16], class: e[18] };
    entries(0, ask).iter().filter(|e| e.len() >= 19 && number(&e[4..8]) == 0).map(of).collect()
}

/// Its caches of the third level.
fn caches() -> Vec<Cache> {
    // SAFETY: as above.
    let ask = |at: *mut u8, _, bytes: &mut u32| unsafe { GetLogicalProcessorInformationEx(RelationCache, at.cast(), bytes) };
    // `CACHE_RELATIONSHIP` behind the kind and the size: its level, its bytes, then its processors and their group.
    let of = |e: &Vec<u8>| (number(&e[48..50]) as u16, number(&e[40..48]), number(&e[12..16]) as u32);
    entries(4, ask).iter().filter(|e| e.len() >= 50 && e[8] == 3).map(of).collect()
}

fn pieces() -> Option<&'static Pieces> {
    static PIECES: OnceLock<Option<Pieces>> = OnceLock::new();
    // (Wine places its threads as Linux does, and not all of its versions know these calls.)
    PIECES.get_or_init(|| if crate::panels::on_wine() { None } else { best(&processors(), &caches()) }).as_ref()
}

/// Whether this processor has pieces to choose from.
pub(crate) fn there() -> bool {
    pieces().is_some()
}

/// From now on the process keeps to one piece, or no longer.
pub(crate) fn keep(on: bool) {
    let Some(pieces) = pieces() else {
        if on {
            tracing::info!("threads: this processor has no two pieces with a cache each, of {LEAST} cores or more: nothing is chosen");
        }
        return;
    };
    // SAFETY: a wish for this process, with names Windows gave; none takes the wish back.
    let done = unsafe {
        if on {
            SetProcessDefaultCpuSets(GetCurrentProcess(), pieces.best.as_ptr(), pieces.best.len() as u32)
        } else {
            SetProcessDefaultCpuSets(GetCurrentProcess(), std::ptr::null(), 0)
        }
    } != 0;
    match (done, on) {
        (true, true) => tracing::info!("threads: the game keeps to {}", pieces.said),
        (true, false) => tracing::info!("threads: Windows chooses among all processors"),
        (false, _) => tracing::warn!("threads: Windows does not take the wish for processors: {}", std::io::Error::last_os_error()),
    }
}

/// This thread works behind the game: it goes where there is room, whatever [`keep`] says.
pub(crate) fn anywhere() {
    if let Some(pieces) = pieces() {
        // SAFETY: a wish for this thread, with names Windows gave.
        unsafe { SetThreadSelectedCpuSets(GetCurrentThread(), pieces.all.as_ptr(), pieces.all.len() as u32) };
    }
}

/// The processors that others' work beside the game is kept to: whole cores, an eighth of all the PC has, the slowest first, then those of a piece that is
/// not the game's, then the last ones. (A core's second thread takes from the first, however low it ranks: spread over all cores that work slows them all.)
/// None where there are too few cores to set one apart.
fn beside(all: &[One], games: &[u32]) -> Vec<One> {
    let mut cores: BTreeMap<(u16, u8), Vec<One>> = BTreeMap::new();
    for one in all {
        cores.entry((one.group, one.core)).or_default().push(*one);
    }
    if cores.len() < LEAST {
        return Vec::new();
    }
    let mut cores: Vec<_> = cores.into_iter().collect();
    cores.sort_by_key(|(name, of)| (of[0].class, games.contains(&of[0].id), std::cmp::Reverse(*name)));
    let mut few = Vec::new();
    for (_, of) in cores {
        few.extend(of);
        if few.len() >= all.len() / 8 {
            break;
        }
    }
    few
}

/// Keeps a thread of somebody else's to the few processors for such work from now on. How many those are; none where nothing is set apart.
///
/// # Safety
/// A thread's handle that may be told so.
pub(crate) unsafe fn set_apart(thread: HANDLE) -> Option<usize> {
    static FEW: OnceLock<Vec<u32>> = OnceLock::new();
    let few = FEW.get_or_init(|| {
        if crate::panels::on_wine() {
            return Vec::new();
        }
        beside(&processors(), pieces().map_or(&[], |pieces| &pieces.best)).iter().map(|one| one.id).collect()
    });
    if few.is_empty() {
        return None;
    }
    // SAFETY: a wish for the caller's thread, with names Windows gave.
    let done = unsafe { SetThreadSelectedCpuSets(thread, few.as_ptr(), few.len() as u32) };
    (done != 0).then_some(few.len())
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Threading::GetProcessDefaultCpuSets;

    use super::*;

    #[test]
    fn of_fast_and_slow_cores_the_fast_ones_are_the_games() {
        let of = |fast: usize, slow: usize| {
            let one = |id: usize, core: usize, class| One { id: id as u32, group: 0, number: id as u8, core: core as u8, cache: 0, class };
            let mut all: Vec<_> = (0..fast * 2).map(|n| one(n, n / 2, 1)).collect();
            all.extend((0..slow).map(|n| one(fast * 2 + n, fast + n, 0)));
            best(&all, &[(0, !0, 25 << 20)]).map(|pieces| (pieces.best, pieces.all.len(), pieces.said))
        };
        assert_eq!(of(8, 4), Some(((0..16).collect(), 20, "the 8 fast cores of 12: 16 processors".into())));
        // Too few fast ones to carry it, and none that are slow.
        assert_eq!((of(4, 8), of(8, 0)), (None, None));
    }

    /// `pieces` pieces of `cores` cores with `threads` threads each, and their caches in MiB.
    fn made(cores: usize, threads: usize, sizes: &[u32]) -> (Vec<One>, Vec<Cache>) {
        let each = cores * threads;
        let one = |n: usize| One { id: 256 + n as u32, group: 0, number: n as u8, core: (n / threads * threads) as u8, cache: (n / each * each) as u8, class: 0 };
        let under = |(i, mib): (usize, &u32)| (0, ((1u64 << each) - 1) << (i * each), mib << 20);
        ((0..each * sizes.len()).map(one).collect(), sizes.iter().enumerate().map(under).collect())
    }

    fn numbers(cores: usize, threads: usize, sizes: &[u32]) -> Option<(u32, usize)> {
        let (all, caches) = made(cores, threads, sizes);
        let best = best(&all, &caches)?;
        assert_eq!(best.all.len(), all.len());
        Some((best.best[0] - 256, best.best.len()))
    }

    #[test]
    fn the_piece_with_the_largest_cache_is_the_games() {
        // Two alike: the first. One with more cache: that one, wherever it is.
        assert_eq!(numbers(8, 2, &[32, 32]), Some((0, 16)));
        assert_eq!(numbers(8, 2, &[96, 32]), Some((0, 16)));
        assert_eq!(numbers(8, 2, &[32, 96]), Some((16, 16)));
        assert_eq!(numbers(6, 2, &[32, 32]), Some((0, 12)));
        assert_eq!(numbers(8, 1, &[32, 32]), Some((0, 8)));
    }

    #[test]
    fn a_processor_of_one_piece_or_of_small_ones_has_no_choice() {
        assert_eq!(numbers(8, 2, &[96]), None);
        assert_eq!(numbers(4, 2, &[16, 16]), None);
        assert_eq!(numbers(4, 2, &[16, 16, 16, 16]), None);
        // A large piece beside a small one (cores that save power, under a cache of their own) is no choice either.
        let (mut all, caches) = made(8, 2, &[32]);
        all.extend((16..18).map(|n| One { id: 256 + n, group: 0, number: n as u8, core: n as u8, cache: 16, class: 0 }));
        assert!(best(&all, &caches).is_none() && best(&[], &[]).is_none());
    }

    #[test]
    fn work_beside_the_game_gets_whole_cores_at_the_end() {
        let few = |all: &[One], games: &[u32]| beside(all, games).iter().map(|one| one.number).collect::<Vec<_>>();
        let of = |cores, threads, sizes: &[u32]| made(cores, threads, sizes).0;
        assert_eq!(few(&of(8, 2, &[32]), &[]), [14, 15]);
        assert_eq!(few(&of(6, 2, &[32]), &[]), [10, 11]);
        assert_eq!(few(&of(8, 1, &[32]), &[]), [7]);
        assert_eq!(few(&of(4, 2, &[8]), &[]), [0u8; 0], "none to spare");
        // Two pieces: that which is not the game's.
        let two = of(8, 2, &[32, 96]);
        assert_eq!(few(&two, &[]), [30, 31, 28, 29]);
        let second: Vec<u32> = two[16..].iter().map(|one| one.id).collect();
        assert_eq!(few(&two, &second), [14, 15, 12, 13]);
        // Slow cores before fast ones, wherever they stand.
        let mut mixed = of(8, 2, &[32]);
        mixed[4..].iter_mut().for_each(|one| one.class = 1);
        assert_eq!(few(&mixed, &[]), [2, 3]);
    }

    #[test]
    fn windows_says_which_processors_there_are() {
        if crate::panels::on_wine() {
            return;
        }
        let (all, caches) = (processors(), caches());
        assert!(all.len() >= std::thread::available_parallelism().unwrap().get());
        assert_eq!(all.iter().map(|one| one.id).collect::<BTreeSet<_>>().len(), all.len());
        // Each stands under some cache of the third level, where the processor has any.
        let under = |one: &One| caches.iter().any(|c| c.0 == one.group && c.2 > 0 && c.1 >> one.number & 1 != 0);
        assert!(caches.is_empty() || all.iter().any(under), "{all:?} {caches:?}");
    }

    #[test]
    fn the_wish_is_taken_and_taken_back() {
        if crate::panels::on_wine() {
            return;
        }
        let ids: Vec<u32> = processors().iter().map(|one| one.id).collect();
        // SAFETY: plain wishes and questions about this process and this thread; the first names every processor, so that no other test is slower.
        unsafe {
            let of = || {
                let (mut now, mut many) = ([0u32; 1024], 0u32);
                assert!(GetProcessDefaultCpuSets(GetCurrentProcess(), now.as_mut_ptr(), now.len() as u32, &mut many) != 0);
                many as usize
            };
            assert!(SetProcessDefaultCpuSets(GetCurrentProcess(), ids.as_ptr(), ids.len() as u32) != 0);
            assert_eq!(of(), ids.len());
            assert!(SetThreadSelectedCpuSets(GetCurrentThread(), ids.as_ptr(), ids.len() as u32) != 0);
            assert!(SetProcessDefaultCpuSets(GetCurrentProcess(), std::ptr::null(), 0) != 0);
            assert_eq!(of(), 0);
        }
        // (On a processor of one piece both change nothing.)
        keep(false);
        anywhere();
    }
}
