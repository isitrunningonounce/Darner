//! Textures of ours that nobody writes any more (`docs/PC_RENDER.md`, "Textures nobody writes").
//!
//! A texture the game draws into has memory from the first time something is done with it until the engine gives it up, and it gives up few: what the map,
//! a photograph, a scope or a lamp in some room once needed stays. A player's card had 1268 MiB of them after five minutes and 1794 after an hour and a
//! half. The log says how many are old, of which sizes, and how much of that is surely no part of the picture any more ([`over_with`]).
//!
//! In some starts the engine makes the pictures of a frame twice while it loads, draws one frame into the first set and keeps it: 250 MiB at 2560x1440,
//! 500 at 3840x2160. (Found by Baphomet's agent.)
//!
//! When there is not enough of the card's memory for everybody, Windows puts away what counts least, and what was ever drawn into counts more than all the
//! rest by itself: so the textures of the files went, which the picture is made of, and the forgotten ones stayed. What is surely over with counts least
//! instead. Nothing of it is lost, and it counts as before from the moment something is done with it again.
//!
//! The pause menu and the map are drawn into pictures of their own: four of 3840x2160 and one for depth, 190 MiB, at whatever resolution the game runs.
//! The engine makes them when one is opened first and keeps them. On a player's card with 8 GB (issue 1482), full before that, the card took 27 ms for a
//! frame before the menu and 55 after it. They wait for a player's hand and not for the world, so they go beside a tight card soon ([`AFTER_MENU`]).
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

/// Nobody wrote it for so many frames: two minutes at thirty a second. (Frames and not a clock: while the game stands still, nothing grows old.)
pub(super) const OLD: u32 = 3600;
/// A picture of the frame's size that is none of the frame's is over with sooner: the frame's own are written in every one.
pub(super) const OLD_PICTURE: u32 = 1200;
/// A picture made for a menu ([`Used::of_menu`]) is over with so long after the last frame that wrote it, once the menu is closed.
pub(super) const AFTER_MENU: u32 = 120;
/// After so many frames they are looked for again.
const EVERY: u32 = 600;
/// Written lately: within so many.
const LATELY: u32 = 600;
/// A size so many were written in lately is one of the frame's pictures, from this width on; what is square is as a rule a map of shadows or of the world.
const PICTURES: usize = 8;
const WIDE: u64 = 640;

/// Whether the card is full is looked at after so many frames, and it is when less than so much is left of what Windows gives us: what is made then
/// lies outside, and Windows leaves it there.
const LOOK: u32 = 30;
const LEFT: u64 = 256 << 20;
/// So many bytes go beside the card at a time, and so many textures.
const AT_A_TIME: u64 = 32 << 20;
const FEW: usize = 16;

/// Frames since the start.
static NOW: AtomicU32 = AtomicU32::new(0);

/// A frame ended. Its number, when it is time to look for old ones.
pub(super) fn frame() -> Option<u32> {
    let now = NOW.fetch_add(1, Relaxed) + 1;
    now.is_multiple_of(EVERY).then_some(now)
}

/// How much room the card needs when [`LOOK`] frames have passed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Need {
    /// Less than `limit::SHORT` (768 MiB) is free: only what is surely [`over_with`] goes beside the card.
    Short(u32),
    /// Less than [`LEFT`] (256 MiB) is free: [`over_with`] goes first, then anything nobody wrote for [`OLD`].
    Full(u32),
}

impl Need {
    pub(super) fn now(self) -> u32 {
        match self {
            Need::Short(now) | Need::Full(now) => now,
        }
    }
}

/// Whether any go beside the card at all (`DARNER_BESIDE=0`: none do, to tell whether a fault comes of it).
fn goes_beside() -> bool {
    static GOES: OnceLock<bool> = OnceLock::new();
    *GOES.get_or_init(|| {
        let goes = goes_beside_for(std::env::var("DARNER_BESIDE").ok().as_deref());
        if !goes {
            tracing::info!("PC renderer: no texture goes beside the card, by DARNER_BESIDE=0");
        }
        goes
    })
}

fn goes_beside_for(asked: Option<&str>) -> bool {
    asked.map(str::trim) != Some("0")
}

/// The frame's number and how tight the card is, when it is time to look.
pub(super) fn need() -> Option<Need> {
    let now = NOW.load(Relaxed);
    if !now.is_multiple_of(LOOK) || !goes_beside() {
        return None;
    }
    let [used, room] = super::card::memory_to_fill()?;
    if used + LEFT > room {
        Some(Need::Full(now))
    } else if used + super::limit::SHORT > room {
        Some(Need::Short(now))
    } else {
        None
    }
}

/// A size as the one it is counted with: the second set of pictures is rounded up to 32, 3840x2176 beside a frame of 3840x2160.
fn rounded(size: [u64; 2]) -> [u64; 2] {
    size.map(|n| n.next_multiple_of(32))
}

/// When something was last done with a texture.
pub(super) struct Used {
    last: AtomicU32,
    /// It counts least.
    least: AtomicBool,
    /// It was made while the game was paused.
    menu: bool,
}

impl Used {
    /// `menu`: the game is paused ([`darner_input::paused`]).
    pub(super) fn now(menu: bool) -> Used {
        Used { last: AtomicU32::new(NOW.load(Relaxed)), least: AtomicBool::new(false), menu }
    }

    /// The same for one that takes its place, beside the card or on it again. (Beside it, it counts least until something is done with it.)
    pub(super) fn of_another(other: &Used, beside: bool) -> Used {
        Used { last: AtomicU32::new(other.last()), least: AtomicBool::new(beside), menu: other.menu }
    }

    /// Whether it is a picture a menu is drawn into, by its size: as wide as a screen, and not square as maps of shadows are, which are read without being
    /// written (the world may be loaded from a menu).
    pub(super) fn of_menu(&self, size: [u64; 2]) -> bool {
        self.menu && size[0] >= WIDE && size[0] != size[1]
    }

    /// Something is written into it, or copied out of it. `true`: it counted least until now.
    #[inline]
    pub(super) fn again(&self) -> bool {
        let now = NOW.load(Relaxed);
        if self.last.load(Relaxed) != now {
            self.last.store(now, Relaxed);
        }
        self.least.load(Relaxed) && self.least.swap(false, Relaxed)
    }

    pub(super) fn last(&self) -> u32 {
        self.last.load(Relaxed)
    }

    pub(super) fn is_least(&self) -> bool {
        self.least.load(Relaxed)
    }

    /// It counts least from here on. `false`: it does so already.
    pub(super) fn goes_first(&self) -> bool {
        !self.least.swap(true, Relaxed)
    }

    #[cfg(test)]
    pub(super) fn was(&self, frame: u32) {
        self.last.store(frame, Relaxed);
    }
}

pub(super) fn is_old(last: u32, now: u32) -> bool {
    now.saturating_sub(last) >= OLD
}

/// A texture: where the engine has it in its memory (0: nobody knows), how much it takes there, its size, and when it was last written.
#[derive(Clone, Copy, Debug)]
pub(super) struct Lies {
    pub(super) at: u64,
    pub(super) bytes: u64,
    pub(super) size: [u64; 2],
    pub(super) last: u32,
}

/// Which of these are no part of the picture any more:
///
/// * nobody wrote it for [`OLD`], and another was written since in the same memory of the engine's, so on the console nothing of it is left;
/// * nobody wrote it for [`OLD_PICTURE`], it is as large as the pictures a frame is made of ([`rounded`]), and is none of them. (One that is still shown, behind a
///   menu, is read once a frame.)
///
/// All others may be read without being written: maps of shadows and of the world are.
pub(super) fn over_with(all: &[Lies], now: u32) -> Vec<bool> {
    let mut sizes: Vec<([u64; 2], usize)> = Vec::new();
    for l in all.iter().filter(|l| l.size[0] >= WIDE && l.size[0] != l.size[1] && now.saturating_sub(l.last) < LATELY) {
        match sizes.iter_mut().find(|(size, _)| *size == rounded(l.size)) {
            Some((_, n)) => *n += 1,
            None => sizes.push((rounded(l.size), 1)),
        }
    }
    let picture = |l: &Lies| l.size[0] != l.size[1] && sizes.iter().any(|&(size, n)| size == rounded(l.size) && n >= PICTURES);
    let over = |l: &Lies| l.at != 0 && all.iter().any(|o| o.last > l.last && o.at != 0 && o.at < l.at.saturating_add(l.bytes) && l.at < o.at.saturating_add(o.bytes));
    all.iter().map(|l| (now.saturating_sub(l.last) >= OLD_PICTURE && picture(l)) || (is_old(l.last, now) && over(l))).collect()
}

/// What comes before all the rest when the card has not enough (`DARNER_KEEP_ON_CARD`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Keeps {
    Nothing,
    /// Pictures of up to 16 MiB that the card writes.
    Small,
    /// Those of up to 64 MiB, and the memory of the engine's buffers: what is drawn lies there.
    More,
}

fn keeps(said: Option<&str>) -> Keeps {
    match said.map(str::trim) {
        Some("1") => Keeps::Small,
        Some("2") => Keeps::More,
        _ => Keeps::Nothing,
    }
}

fn asked() -> Keeps {
    static ASKED: OnceLock<Keeps> = OnceLock::new();
    *ASKED.get_or_init(|| keeps(std::env::var("DARNER_KEEP_ON_CARD").ok().as_deref()))
}

/// Whether a texture of so many bytes with these flags comes before all the rest: the card writes it, and it is not large. Windows ranks what is drawn
/// into by its size, so the small ones are the first of them to go, and reading them over the bus costs as much.
pub(super) fn goes_last(bytes: u64, flags: u32) -> bool {
    comes_first(asked(), bytes, flags)
}

/// Whether the memory of the engine's buffers comes before all the rest, too.
pub(super) fn buffers_go_last() -> bool {
    asked() == Keeps::More
}

fn comes_first(keeps: Keeps, bytes: u64, flags: u32) -> bool {
    const WRITTEN: i32 = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0 | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0 | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0;
    let most = match keeps {
        Keeps::Nothing => return false,
        Keeps::Small => 16 << 20,
        Keeps::More => 64 << 20,
    };
    flags & WRITTEN as u32 != 0 && bytes <= most
}

/// These count most.
pub(super) fn count_most(these: &[&ID3D12Resource]) {
    rank(these, D3D12_RESIDENCY_PRIORITY_MAXIMUM);
}

/// One of those that may go beside the card: its bytes, when it was last written, how often it came back from there,
/// and whether [`over_with`] says it is surely no part of the picture any more.
#[derive(Clone, Copy, Debug)]
pub(super) struct Idle {
    pub(super) bytes: u64,
    pub(super) last: u32,
    pub(super) back: u32,
    pub(super) over: bool,
    /// A menu's ([`Used::of_menu`]), and none is open.
    pub(super) menu: bool,
}

/// Which of these go beside the card now: under [`Need::Short`], only what is [`over_with`]; under [`Need::Full`],
/// [`over_with`] first and then any remaining textures nobody wrote for [`OLD`], the largest first within each group.
/// Everything waits at least [`OLD`] frames (and twice as long each time it came back) so biome- or mode-specific
/// frame-sized targets do not bounce across the bus after brief pauses. A menu's pictures are over with [`AFTER_MENU`], however often they came back:
/// each time a player opened one.
pub(super) fn go_beside(all: &[Idle], need: Need) -> Vec<usize> {
    let (now, only_over) = (need.now(), matches!(need, Need::Short(_)));
    let mut old: Vec<usize> = (0..all.len())
        .filter(|&i| {
            let t = all[i];
            let waits = if t.menu { AFTER_MENU } else { OLD << t.back.min(8) };
            (!only_over || t.over || t.menu) && now.saturating_sub(t.last) >= waits
        })
        .collect();
    old.sort_by_key(|&i| (std::cmp::Reverse(all[i].over || all[i].menu), std::cmp::Reverse(all[i].bytes)));
    let mut bytes = 0;
    old.retain(|&i| {
        let goes = bytes == 0 || bytes + all[i].bytes <= AT_A_TIME;
        bytes += if goes { all[i].bytes } else { 0 };
        goes
    });
    old.truncate(FEW);
    old
}

/// These count least when the card has not enough for everybody, or as much as others that are drawn into.
pub(super) fn count(these: &[&ID3D12Resource], least: bool) {
    rank(these, if least { D3D12_RESIDENCY_PRIORITY_MINIMUM } else { D3D12_RESIDENCY_PRIORITY_HIGH });
}

fn rank(these: &[&ID3D12Resource], how: D3D12_RESIDENCY_PRIORITY) {
    let Some(one) = these.first() else { return };
    let how = vec![how; these.len()];
    let all: Vec<Option<ID3D12Pageable>> = these.iter().map(|r| r.cast().ok()).collect();
    let mut device: Option<ID3D12Device1> = None;
    // SAFETY: live textures with memory of their own; both lists live for the call. (If it fails they count as they did.)
    unsafe {
        if one.GetDevice(&mut device).is_ok()
            && let Some(device) = device
        {
            let _ = device.SetResidencyPriority(all.len() as u32, all.as_ptr(), how.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW_IS: u32 = 10 * OLD;

    fn lies(at: u64, size: [u64; 2], ago: u32) -> Lies {
        Lies { at, bytes: size[0] * size[1] * 4, size, last: NOW_IS - ago }
    }

    #[test]
    fn pictures_the_card_writes_come_first_on_trial() {
        assert_eq!([None, Some("0"), Some(" 1 "), Some("2"), Some("3")].map(keeps), [Keeps::Nothing, Keeps::Nothing, Keeps::Small, Keeps::More, Keeps::Nothing]);
        const MIB: u64 = 1 << 20;
        let [target, depth, unordered] = [1, 2, 4];
        for flags in [target, depth, unordered, target | unordered] {
            let first = |keeps| [MIB / 16, 16 * MIB, 17 * MIB, 64 * MIB, 65 * MIB].map(|bytes| comes_first(keeps, bytes, flags));
            assert_eq!(first(Keeps::Nothing), [false; 5]);
            assert_eq!(first(Keeps::Small), [true, true, false, false, false]);
            assert_eq!(first(Keeps::More), [true, true, true, true, false]);
        }
        // What is only read (8: no shader reads it).
        assert!(!comes_first(Keeps::More, MIB, 0) && !comes_first(Keeps::More, MIB, 8));
    }

    #[test]
    fn what_another_was_written_over_is_over_with() {
        let map = [1024, 1024];
        let all = [
            lies(0x1000_0000, map, OLD),
            // Written later, into the end of it.
            lies(0x1000_0000 + (4 << 20) - 0x1000, map, 5),
            // Behind both: nobody wrote there since.
            lies(0x1100_0000, map, 5 * OLD),
            // Written over by one that is old by now as well: that one is the last there and may be read.
            lies(0x1200_0000, map, 3 * OLD),
            lies(0x1200_0000, map, 2 * OLD),
            // Not old enough, and one whose place nobody knows.
            lies(0x1000_0000, map, OLD - 1),
            lies(0, map, 5 * OLD),
        ];
        assert_eq!(over_with(&all, NOW_IS), [true, false, false, true, false, false, false]);
    }

    #[test]
    fn an_old_picture_as_large_as_the_frames_is_over_with() {
        let (frame, other, map) = ([2560, 1440], [1920, 1080], [2048, 2048]);
        let mut all: Vec<Lies> = (0..PICTURES as u64).flat_map(|i| [lies(0, frame, 1), lies(0, map, 1), lies(0x10_0000 * i, [64, 32], 1)]).collect();
        // (Of the other size too few are written for it to be one of the frame's.)
        all.extend((1..PICTURES).map(|_| lies(0, other, 1)));
        let n = all.len();
        all.extend([lies(0, frame, OLD_PICTURE), lies(0, frame, OLD_PICTURE - 1), lies(0, map, 9 * OLD), lies(0, other, 9 * OLD), lies(0, [64, 32], 9 * OLD)]);
        let found = over_with(&all, NOW_IS);
        assert!(!found[..n].contains(&true));
        assert_eq!(found[n..], [true, false, false, false, false]);
    }

    #[test]
    fn the_second_set_is_a_little_larger_than_the_frame() {
        for (frame, set, other) in [([3840, 2160], [3840, 2176], [3840, 2208]), ([1920, 1080], [1920, 1088], [1920, 1024]), ([2560, 1440], [2560, 1440], [2560, 1472])] {
            let mut all = vec![lies(0, frame, 1); PICTURES];
            all.extend([lies(0, set, OLD_PICTURE), lies(0, set, 1), lies(0, other, OLD_PICTURE)]);
            assert_eq!(over_with(&all, NOW_IS)[PICTURES..], [true, false, false], "{frame:?}");
        }
    }

    /// The card is full: the largest nobody wrote for long go beside it, no more at a time than a frame has room for, and one that came back stays longer.
    #[test]
    fn the_largest_old_ones_go_beside_the_card_a_few_at_a_time() {
        const MIB: u64 = 1 << 20;
        let idle = |mib: u64, ago: u32, back: u32| Idle { bytes: mib * MIB, last: NOW_IS - ago, back, over: false, menu: false };
        let full = Need::Full(NOW_IS);
        let all = [idle(8, OLD, 0), idle(60, OLD - 1, 0), idle(16, 2 * OLD, 0), idle(12, OLD, 0), idle(20, OLD, 1), idle(1, 9 * OLD, 0)];
        assert_eq!(go_beside(&all, full), [2, 3, 5], "32 MiB at a time, and what is written or came back lately stays");
        assert_eq!(go_beside(&[idle(20, 2 * OLD, 1), idle(20, 2 * OLD, 2), idle(20, 4 * OLD, 2)], full), [0]);
        assert_eq!(go_beside(&[idle(127, OLD, 0), idle(1, OLD, 0)], full), [0], "one goes however large it is");
        assert_eq!(go_beside(&[idle(1, OLD, 0); 40], full).len(), 16);
        assert!(go_beside(&all[1..2], full).is_empty());
    }

    #[test]
    fn only_a_zero_keeps_all_on_the_card() {
        assert!(goes_beside_for(None) && goes_beside_for(Some("1")) && goes_beside_for(Some("")));
        assert!(!goes_beside_for(Some("0")) && !goes_beside_for(Some(" 0 ")));
    }

    #[test]
    fn over_with_goes_first_and_leaves_early_when_memory_is_short() {
        const MIB: u64 = 1 << 20;
        let idle = |mib: u64, ago: u32, back: u32, over: bool| Idle { bytes: mib * MIB, last: NOW_IS - ago, back, over, menu: false };
        let all = [
            idle(28, 5 * OLD, 0, false),    // large static map (not over_with)
            idle(10, OLD, 0, true),         // over_with texture eligible at OLD
            idle(16, OLD - 1, 0, true),     // over_with but younger than OLD: stays to avoid short-pause bounce
            idle(12, 2 * OLD, 0, true),     // larger over_with texture
            idle(14, OLD, 1, true),         // over_with that returned once: needs 2 * OLD
            idle(14, 2 * OLD, 1, true),     // over_with that returned once and waited 2 * OLD
        ];
        // Short (< 768 MiB): only over_with (>= OLD) leaves, largest first within AT_A_TIME (32 MiB).
        assert_eq!(go_beside(&all, Need::Short(NOW_IS)), [5, 3], "14 + 12 MiB over_with; static map stays");
        // Full (< 256 MiB): over_with still goes ahead of larger non-over_with static maps.
        assert_eq!(go_beside(&all, Need::Full(NOW_IS)), [5, 3], "over_with fills budget before 28 MiB static map");
        // With smaller over_with (10 MiB) + 28 MiB static map, over_with goes first and 28 MiB does not fit alongside it.
        assert_eq!(go_beside(&[all[0], all[1]], Need::Full(NOW_IS)), [1]);
        // Non-over_with never moves under Short, even if very old.
        assert!(go_beside(&[all[0]], Need::Short(NOW_IS)).is_empty());
        assert_eq!(go_beside(&[all[0]], Need::Full(NOW_IS)), [0]);
    }

    /// The pictures of the pause menu leave a card that is short of memory soon after it is closed, and each time.
    #[test]
    fn a_menus_pictures_go_beside_the_card_soon() {
        const MIB: u64 = 1 << 20;
        let idle = |mib: u64, ago: u32, back: u32, menu: bool| Idle { bytes: mib * MIB, last: NOW_IS - ago, back, over: false, menu };
        let all = [idle(63, AFTER_MENU, 0, true), idle(31, AFTER_MENU, 5, true), idle(31, AFTER_MENU - 1, 0, true), idle(90, 9 * OLD, 0, false), idle(31, AFTER_MENU, 0, false)];
        for need in [Need::Short(NOW_IS), Need::Full(NOW_IS)] {
            assert_eq!(go_beside(&all, need), [0], "{need:?}: the largest of them alone, before what may be read");
            assert_eq!(go_beside(&all[1..], need), [0], "{need:?}: it does not matter how often it came back");
        }
        let used = Used::now(true);
        assert_eq!([[3840, 2160], [2048, 2048], [512, 384]].map(|size| used.of_menu(size)), [true, false, false]);
        assert!(Used::of_another(&used, true).of_menu([3840, 2160]) && !Used::now(false).of_menu([3840, 2160]));
    }

    #[test]
    fn it_counts_as_before_once_something_is_done_with_it() {
        let used = Used::now(false);
        assert!(!used.again() && !used.is_least());
        assert!(used.goes_first() && !used.goes_first() && used.is_least());
        assert!(used.again() && !used.again() && !used.is_least());
    }
}
