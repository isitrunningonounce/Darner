//! How much of the card's memory the game may take, and what goes beside it when that is not enough (`docs/PC_RENDER.md`, "A limit for the card's
//! memory").
//!
//! Windows says what it gives us of the card. The player may want the game to stay under less ([`set_most`]). And with [`set_beside`] the textures of the
//! files go into ordinary memory where the card would come nearer than a tenth to that: the card reads them there over the bus, which is slow, but
//! what it draws into and its structures for rays keep their places. (Without it Windows chooses what goes, and brings it back late.)
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::{D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

/// Bytes the player lets the game have (0: what Windows gives).
static MOST: AtomicU64 = AtomicU64::new(0);
static BESIDE: AtomicBool = AtomicBool::new(false);
/// So much stays free under the limit at the least.
const FREE: u64 = 512 << 20;
/// The card's memory is short when less than this is free of what Windows gives us.
pub(super) const SHORT: u64 = 768 << 20;
/// What stays free beyond that where there is enough to spare it: nothing up to [`SMALL`], then as much as there is beyond that, up to this. (On a 12 GB
/// card, six flights each: 7 waits of 20 ms and more for the card's memory with it, 44 without, for 13 to 15 % more read from the drive.)
const SPARED: u64 = 768 << 20;
/// Of so much that Windows gives, or less, nothing is spared: textures would go that are wanted again soon.
const SMALL: u64 = 9 << 30;
/// The most `DARNER_CARD_RESERVE_MB` may ask for in place of [`SHORT`], in MiB.
const RESERVE_MOST: u64 = 4096;
/// So much of the PC's memory, and of what Windows can promise of it, is left to others.
const OTHERS: u64 = 2 << 30;

/// The game is to stay under so many MiB of the card's memory; none: under what Windows gives it. Counts at once.
pub(crate) fn set_most(mib: Option<u64>) {
    let bytes = mib.unwrap_or(0) << 20;
    if MOST.swap(bytes, Relaxed) != bytes {
        tracing::info!("PC renderer: the card's memory: {}", mib.map_or("as much as Windows gives".into(), |mib| format!("{mib} MiB at the most")));
    }
}

/// Textures of the files go into ordinary memory when the card's comes near its limit. Counts at once.
pub(crate) fn set_beside(on: bool) {
    if BESIDE.swap(on, Relaxed) != on {
        tracing::info!("PC renderer: textures go beside the card when its memory comes near the limit: {}", if on { "yes" } else { "no" });
    }
}

pub(crate) fn beside() -> bool {
    BESIDE.load(Relaxed)
}

/// Of so many bytes that there are, those the game may have.
pub(crate) fn of(bytes: u64) -> u64 {
    match MOST.load(Relaxed) {
        0 => bytes,
        most => bytes.min(most),
    }
}

/// Of so many bytes that Windows gives, those that whoever keeps some of the card free counts on. On a large card, or with `DARNER_CARD_RESERVE_MB`, it is
/// less: the card is short sooner by that ([`SHORT`]), and textures nobody shows leave as much more (`files.rs`). (What Windows gives is no promise. Close to it Windows
/// first puts away memory of ours or of other programs, and whoever makes a heap waits for that, up to 126 ms.)
pub(super) fn room(bytes: u64) -> u64 {
    of(bytes.saturating_sub(more(bytes)))
}

/// Bytes that something of ours is about to take in one piece, and is to find free ([`ask`]).
static WANTED: AtomicU64 = AtomicU64::new(0);

/// So much is to become free soon, on top of the usual (0: no more). Whoever fills the card leaves it alone, and textures nobody shows make room.
pub(super) fn ask(bytes: u64) {
    WANTED.store(bytes, Relaxed);
}

/// What stays free beyond [`SHORT`] of so many bytes that Windows gives: what `DARNER_CARD_RESERVE_MB` asks for, else [`spared`]; and what is asked for now ([`ask`]).
pub(super) fn more(bytes: u64) -> u64 {
    static ASKED: OnceLock<Option<u64>> = OnceLock::new();
    let asked = *ASKED.get_or_init(|| {
        let said = std::env::var("DARNER_CARD_RESERVE_MB").ok().filter(|said| !said.trim().is_empty())?;
        let more = beyond(&said);
        if more.is_none() {
            tracing::warn!("DARNER_CARD_RESERVE_MB={said}: it has to be a number from {} to {RESERVE_MOST}; it goes by the card", SHORT >> 20);
        }
        more
    });
    asked.unwrap_or_else(|| spared(bytes)) + WANTED.load(Relaxed)
}

/// What a card spares by itself. (It grows with what Windows gives, so that nothing jumps when another program takes some of the card.)
fn spared(bytes: u64) -> u64 {
    bytes.saturating_sub(SMALL).min(SPARED)
}

/// How much more than [`SHORT`] so many MiB are; none: that is no number we take.
fn beyond(said: &str) -> Option<u64> {
    let mib = said.trim().parse::<u64>().ok()?;
    (SHORT >> 20..=RESERVE_MOST).contains(&mib).then(|| (mib << 20) - SHORT)
}

/// What is left until textures go beside the card (below nought: what is over), with `used` bytes of a limit of `room`.
pub(super) fn left([used, room]: [u64; 2]) -> i64 {
    let line = room.saturating_sub((room / 10).max(FREE));
    line as i64 - used as i64
}

/// Memory of the PC's own that only the card uses.
pub(super) fn ordinary() -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        ..Default::default()
    }
}

/// Whether the PC has so many bytes of its memory for the card, with enough left for everybody else.
pub(super) fn ordinary_has(bytes: u64) -> bool {
    // SAFETY: a plain question with a structure that says how large it is.
    let said = unsafe {
        let mut all: MEMORYSTATUSEX = std::mem::zeroed();
        all.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut all) != 0).then_some(all)
    };
    said.is_some_and(|all| all.ullAvailPhys.min(all.ullAvailPageFile) >= bytes + OTHERS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_may_stay_free_and_never_less() {
        assert_eq!(["768", " 1600 ", "4096"].map(beyond), [Some(0), Some(832 << 20), Some(3328 << 20)]);
        assert_eq!(["767", "4097", "0", "-1", "", "1.5", "1600 MB"].map(beyond), [None; 7]);
        // (Tests run without the variable.)
        assert_eq!(room(8 << 30), of(8 << 30));
        assert_eq!(room(12 << 30), of((12 << 30) - SPARED));
    }

    #[test]
    fn a_large_card_spares_more_and_a_small_one_nothing() {
        const MIB: u64 = 1 << 20;
        assert_eq!([0, 7100, 9216, 9361, 9984, 10338, 15209, 23000].map(|mib| spared(mib * MIB) / MIB), [0, 0, 0, 145, 768, 768, 768, 768]);
        // What may be filled never falls while Windows gives more.
        let filled: Vec<u64> = (0..=16 << 10).step_by(64).map(|mib| mib * MIB - spared(mib * MIB)).collect();
        assert!(filled.is_sorted());
    }

    #[test]
    fn a_tenth_stays_free_and_half_a_gigabyte_at_the_least() {
        const GIB: u64 = 1 << 30;
        assert_eq!(left([4 * GIB, 10 * GIB]), 5 * GIB as i64);
        assert_eq!(left([4 * GIB, 4 * GIB]), -(FREE as i64));
        assert_eq!(left([GIB, 0]), -(GIB as i64));
    }
}
