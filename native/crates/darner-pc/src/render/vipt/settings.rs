//! What the player chooses, and what the programs are told of it. The numbers are VIPT 0.4.1's: its four profiles, and for all else the values it
//! begins with.
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

/// How much a profile spends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Profile {
    pub(crate) name: &'static str,
    /// Paths for each pixel and frame, and how often each goes on.
    pub(in crate::render) samples: u32,
    pub(in crate::render) bounces: u32,
    /// Lamps asked at each place that light comes to.
    pub(in crate::render) picks: u32,
    /// Every other pixel sends no new path while it still knows a way.
    pub(in crate::render) half: bool,
    /// Cells of the light cache that get new light in a frame, in thousands.
    pub(in crate::render) cells: u32,
    /// How far the light of lamps and the sun's shade are looked for, in metres.
    pub(in crate::render) reach: f32,
}

pub(crate) const PROFILES: [Profile; 4] = [
    Profile { name: "Light", samples: 1, bounces: 3, picks: 1, half: true, cells: 32, reach: 1200.0 },
    Profile { name: "Normal", samples: 1, bounces: 6, picks: 1, half: false, cells: 48, reach: 2000.0 },
    Profile { name: "High", samples: 2, bounces: 6, picks: 2, half: false, cells: 96, reach: 2500.0 },
    Profile { name: "Max", samples: 4, bounces: 8, picks: 4, half: false, cells: 128, reach: 3500.0 },
];
const NORMAL: u8 = 1;

static SHADOWS: AtomicBool = AtomicBool::new(true);

pub(crate) fn ask_shadows(on: bool) {
    SHADOWS.store(on, Relaxed);
}

pub(super) fn shadows() -> bool {
    SHADOWS.load(Relaxed)
}

static NIGHT_ONLY: AtomicBool = AtomicBool::new(false);

pub(crate) fn ask_night_only(on: bool) {
    // A previous unscheduled sample may be from the title screen.
    if on && !night_only() {
        super::clock_missing();
    }
    NIGHT_ONLY.store(on, Relaxed);
}

pub(crate) fn night_only() -> bool {
    NIGHT_ONLY.load(Relaxed)
}

static ON: AtomicBool = AtomicBool::new(false);
static PROFILE: AtomicU8 = AtomicU8::new(NORMAL);
/// The left half of the picture keeps the engine's light, to compare.
static SPLIT: AtomicBool = AtomicBool::new(false);
/// It has been on since the start: from then on its keys count.
static SEEN: AtomicBool = AtomicBool::new(false);
/// What turns it off next is its key ([`off_for_now`]), and: that is how it is off.
static KEY: AtomicBool = AtomicBool::new(false);
static FOR_NOW: AtomicBool = AtomicBool::new(false);
/// A key turned it on, and the player has not been told yet what came of it.
static OWED: AtomicBool = AtomicBool::new(false);

/// It was on when the game started: what it cannot run beside stays off in this run.
static HOLDS: AtomicBool = AtomicBool::new(false);

/// At the start, before the engine's queues and phases are set up. It needs one queue and whole phases, so with it on the engine's compute queue
/// and the split of the lighting stay off, whatever is chosen for them. What is chosen is not touched: it counts again at a start without this.
pub(crate) fn begins(on: bool) {
    if !HOLDS.swap(on, Relaxed) && on {
        tracing::info!("VIPT: on at the start, so asynchronous compute and the split of the lighting stay off in this run");
    }
}

pub(crate) fn holds() -> bool {
    HOLDS.load(Relaxed)
}

/// The player wants it, or not. Ray Reconstruction, which it cannot do without, is on with it. (While its key has it off, to compare, that stays.)
pub(crate) fn ask(on: bool) {
    FOR_NOW.store(KEY.swap(false, Relaxed) && !on, Relaxed);
    super::rr::need(on || is_off_for_now());
    OWED.fetch_and(on, Relaxed);
    if ON.swap(on, Relaxed) != on {
        tracing::info!("VIPT: {}", if on { "asked for" } else { "off" });
    }
    SEEN.fetch_or(on, Relaxed);
}

/// Before [`ask`]: its key turns it off. Whoever compares wants it back at once, so what it holds stays a while.
pub(crate) fn off_for_now() {
    KEY.store(true, Relaxed);
}

pub(in crate::render) fn is_off_for_now() -> bool {
    FOR_NOW.load(Relaxed)
}

/// After a key turned it on: the player is told when the light is there, or why it does not come.
pub(crate) fn owe() {
    OWED.store(true, Relaxed);
}

pub(in crate::render) fn owes() -> bool {
    OWED.load(Relaxed)
}

pub(in crate::render) fn told() {
    OWED.store(false, Relaxed);
}

/// The player wants both lights beside each other, or not.
pub(crate) fn ask_split(on: bool) {
    if SPLIT.swap(on, Relaxed) != on {
        tracing::info!("VIPT: {}", if on { "beside the game's own light" } else { "the whole picture" });
    }
}

pub(crate) fn split() -> bool {
    SPLIT.load(Relaxed)
}

/// Whether the player has had it on since the start. Who never did has no use for its keys.
pub(crate) fn seen() -> bool {
    SEEN.load(Relaxed)
}

/// The player wants the one of [`PROFILES`] with this name.
pub(crate) fn ask_profile(name: &str) {
    let Some(which) = PROFILES.iter().position(|p| p.name.eq_ignore_ascii_case(name)) else { return };
    if PROFILE.swap(which as u8, Relaxed) != which as u8 {
        tracing::info!("VIPT: profile {}", PROFILES[which].name);
    }
}

/// Whether the player wants it. (Off, this one word is all that it costs.)
#[inline]
pub(crate) fn on() -> bool {
    ON.load(Relaxed)
}

pub(in crate::render) fn profile() -> usize {
    usize::from(PROFILE.load(Relaxed))
}

/// What of the frame's light is ours: paths on every pixel, the lamps, what mirrors, what glows. (They count on each other: all or nothing.)
const WHOLE: u32 = 1 | 2 | 4 | 8;
/// What of the engine's own light is left out for it: 1 its probes, 2 its rays for mirrors.
const CUT_PROBES: u32 = 1;
const CUT_MIRRORS: u32 = 2;
const CUT: u32 = CUT_PROBES | CUT_MIRRORS;
/// Where ours begins when both are shown, as a share of the picture's width.
const HALF_WAY: f32 = 0.5;

/// Switches in the word `tune` of `trace.hlsl`. The least three bits: for how many frames a pixel keeps to a way light came; from bit 6 on, how many
/// pixels around lend it theirs.
const KEEPS_WAYS: u32 = 1;
const SHARES_WAYS: u32 = 2 << 6;
const GLOSS: u32 = 8;
const ROOMS: u32 = 16;
const CACHE: u32 = 0x200;
const HALF: u32 = 0x1000;
const GRID: u32 = 0x2000;
const HINTED: u32 = 0x4000;
/// The passes of glass and water, which run before the picture's own.
const EARLY: u32 = 0x8000;
/// The least radius of a lamp, in metres, for the edge of its shadows.
const LEAST: f32 = 0.004;

/// How strong the light is that surfaces send into the haze.
pub(in crate::render) const HAZE: f32 = 1.0;

/// How quickly the denoiser follows the light, from 0 (as it does by itself) to 1, and how much of the surfaces' relief it is told of.
pub(in crate::render) const QUICK: f32 = 0.5;
pub(in crate::render) const RELIEF: f32 = 1.0;

/// How the water in front of the picture is made, as "samples" of `glass.hlsl` holds it: ours, how much is seen through it, how much more it mirrors
/// than the engine has it, the sun's glints, how dark the sun's shadows are in it.
pub(in crate::render) const WATER: u32 = {
    const SEE: u32 = 14; // 0.22 of 63
    const WET: u32 = 18; // 1.1, in sixteenths
    const GLINTS: u32 = 0;
    const DROWN: u32 = 8; // 0.5
    1 | SEE << 2 | WET << 8 | GLINTS << 16 | DROWN << 24
};

/// The sixteen words of our own programs. `near`: the second scene of near things is there. `split`: the left half stays the engine's, so nothing of its
/// own light is left out.
pub(in crate::render) fn words(p: &Profile, near: bool, split: bool) -> [u32; 16] {
    let (edge, cut) = if split { (HALF_WAY, 0) } else { (0.0, CUT) };
    let tune = KEEPS_WAYS | SHARES_WAYS | GRID | CACHE | HINTED | GLOSS | ROOMS | if p.half { HALF } else { 0 };
    // (In hundredths, ten bits each: narrow places dim light on what the scene has, on plants, and what dull surfaces mirror.)
    let shades = 100 << 10;
    let (merge, sharp) = (50, 50);
    [
        p.bounces,
        p.samples,
        1f32.to_bits(), // how far, by its distance, a pixel looks for plants in the picture
        shades,
        1f32.to_bits(), // all of it is ours,
        edge.to_bits(), // from here on
        WHOLE | merge << 8 | cut << 16 | sharp << 26,
        u32::from(near),
        20000f32.to_bits(),
        100f32.to_bits(),  // the most one path may bring
        0.35f32.to_bits(), // how near a lamp its housing does not shade it,
        0.5f32.to_bits(),  // and how near a plant its own leaves do not
        p.reach.to_bits(),
        p.reach.to_bits(),
        tune | ((LEAST * 500.0).round() as u32) << 16 | 100 << 24,
        p.picks | (p.cells * 16) << 8 | 100 << 20,
    ]
}

/// The same for glass (`water`: for water).
pub(in crate::render) fn pane_words(p: &Profile, near: bool, split: bool, water: bool) -> [u32; 16] {
    let mut words = words(p, near, split);
    words[14] |= EARLY;
    if water {
        words[1] = WATER;
    }
    words
}

/// And for the sun's shade. `seconds`: the wind in the leaves goes by the clock, not by the frames.
pub(in crate::render) fn sun_words(p: &Profile, near: bool, split: bool, shadows: bool, seconds: f32, [x, y]: [u32; 2]) -> [u32; 16] {
    let mut words = [0; 16];
    // (The engine's shade of trees that are solid lumps in the scene of the rays; its own shade of the sun does not count beside that.)
    words[1] = 1;
    words[4] = if shadows { 1f32.to_bits() } else { 0 };
    words[5] = if split { HALF_WAY } else { 0.0 }.to_bits();
    words[7] = u32::from(near);
    words[8] = seconds.to_bits();
    words[13] = p.reach.to_bits();
    words[15] = x | y << 16;
    words
}

/// What each step wants to know of the same words again (`passes`).
pub(in crate::render) mod at {
    pub(in super::super) const BOUNCES: u32 = 0;
    pub(in super::super) const SPLIT: u32 = 5;
    pub(in super::super) const WHOLE: u32 = 6;
    pub(in super::super) const HEDGE: u32 = 11;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words VIPT 0.4.1 itself makes of its settings (`words` in its `full_pt.rs`), written down from there.
    #[test]
    fn the_words_are_those_of_the_mod() {
        let f = f32::to_bits;
        let normal = [6, 1, f(1.0), 0x19000, f(1.0), 0, 0xc803_320f, 1, f(20000.0), f(100.0), f(0.35), f(0.5), f(2000.0), f(2000.0), 0x6402_6299, 0x0643_0001];
        assert_eq!(words(&PROFILES[1], true, false), normal);
        // (Side by side: the picture is ours from its middle on, and the engine makes all of its own light.)
        let mut both = normal;
        (both[5], both[6]) = (f(0.5), 0xc800_320f);
        assert_eq!(words(&PROFILES[1], true, true), both);
        assert_eq!([false, true].map(|split| sun_words(&PROFILES[1], true, split, true, 1.0, [320, 180])[5]), [0, f(0.5)]);
        let mut stock = sun_words(&PROFILES[1], true, false, false, 1.0, [320, 180]);
        assert_eq!(stock[4], 0);
        stock[4] = f(1.0);
        assert_eq!(stock, sun_words(&PROFILES[1], true, false, true, 1.0, [320, 180]));
        let light = words(&PROFILES[0], false, false);
        assert_eq!((light[0], light[1], light[7], light[12], light[14], light[15]), (3, 1, 0, f(1200.0), 0x6402_7299, 0x0642_0001));
        let most = words(&PROFILES[3], true, false);
        assert_eq!((most[0], most[1], most[13], most[14], most[15]), (8, 4, f(3500.0), 0x6402_6299, 0x0648_0004));
        assert_eq!(WATER, 0x0800_1239);
        let water = pane_words(&PROFILES[1], true, false, true);
        assert_eq!((water[1], water[14]), (WATER, 0x6402_e299));
        assert_eq!(pane_words(&PROFILES[1], true, false, false)[1], 1);
    }
}
