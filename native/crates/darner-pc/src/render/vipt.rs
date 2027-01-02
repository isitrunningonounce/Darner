//! VIPT: path traced light in the place of the engine's probes, reflections, lamps and shadow masks. Experimental, and off until the player asks.
//!
//! It is a hybrid. The engine draws its surfaces and shades the picture at the end as ever; what light falls on each pixel, and what each mirrors,
//! comes from paths through the structures the engine has built for its own rays, with its materials, textures, lamps, sun and sky. NVIDIA's Ray
//! Reconstruction makes a picture of that, so without DLSS and it nothing here runs.
//!
//! * [`places`]: where the arguments of the engine's programs have what ours read. [`programs`]: ours, as `build_vipt.rs` made them.
//! * [`settings`]: the profiles, and the words programs get. [`world`]: the memory of the paths, and how large a picture may be.
//! * [`tracer`]: the pipelines, and what runs after what. `vipt/record.rs`, a part of the recorder: before and behind which of the engine's dispatches.
//! * [`guides`]: what Ray Reconstruction is told of this light.
//!
//! **While it is off** a word is read for each dispatch and draw, and no memory, pipeline or list is ours. **While something is missing** the engine's
//! own light stays, whole, and F1 and the log say what is missing: [`Here::turn`] looks each frame at what lasts, [`Here::begins`] and [`Here::scenes`]
//! at the frame itself. What of the engine's own light ours replaces is only left out in frames whose light is ours ([`Here::runs`]).
//!
//! After VIPT 0.4.1 by noasden (`NOTICE.md`), whose shaders these are; there it is a mod that listens to Direct3D from outside.
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::{ID3D12Device, ID3D12GraphicsCommandList7};

use super::rays::Rays;
use super::recorder::Renderer;
use super::{card, rr};

pub(in crate::render) mod tracer;
pub(in crate::render) mod guides;
mod looks;
pub(in crate::render) mod places;
mod programs;
mod schedule;
pub(in crate::render) mod settings;
mod world;

pub(in crate::render) use tracer::Tracer;
pub(crate) use settings::{ask, ask_night_only, ask_profile, ask_shadows, ask_split, begins, holds, night_only, off_for_now, on, owe, seen, split};
use settings::{PROFILES, Profile};

/// So many frames may lie between what one list of the engine's says and another uses: those of two frames are recorded side by side.
const BESIDE: u64 = 3;
/// For so many frames Ray Reconstruction may have made no picture before ours is no picture any more.
const UNSEEN: u64 = 8;
/// So many gathers have to say the same size before lists beside theirs go by it.
const STANDS: u32 = 16;
/// Memory that nobody can use for so long goes back.
const IDLE: Duration = Duration::from_secs(10);
/// So long it stays after the key turned it off: to have it back at once is what the key is for. (Off in the menu, it goes at once.)
const COMPARES: Duration = Duration::from_secs(60);

/// What the player is told is seen.
pub(crate) const WHOLE: &str = "Path tracing on";
pub(crate) const BOTH: &str = "Left: the game's light. Right: path tracing";

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|e| e.into_inner())
}

/// The scenes the rays of a frame go through: the card's addresses of the structures, and of where the triangles of their instances are.
pub(super) struct Scenes {
    pub(super) at: [u64; 2],
    pub(super) instances: [u64; 2],
    /// The second is one of its own. (Else it is the first again.)
    pub(super) second: bool,
}

/// What a frame of ours begins with.
pub(super) struct Begins {
    pub(super) groups: [u32; 2],
    pub(super) profile: &'static Profile,
    /// Nothing that is kept of earlier frames counts.
    pub(super) anew: bool,
}

/// What it did since the start.
pub(super) struct Counts {
    /// Frames whose light was ours, and gathers of the engine's that had none of ours.
    ours: AtomicU64,
    theirs: AtomicU64,
    /// How often what is kept was let go.
    anew: AtomicU64,
    pub(super) glass: AtomicU64,
    pub(super) water: AtomicU64,
    pub(super) sun: AtomicU64,
    pub(super) lamps: AtomicU64,
    /// Pictures Ray Reconstruction was told of our light for.
    pub(super) guides: AtomicU64,
}

impl Counts {
    pub(super) fn count(&self, what: &AtomicU64) {
        what.fetch_add(1, Relaxed);
    }
}

struct Making {
    level: usize,
    started: Instant,
    /// Set: nobody wants it any more.
    given_up: Arc<AtomicBool>,
    thread: JoinHandle<Result<Tracer, String>>,
}

/// The tracer, and what comes and goes with it. Only a frame's end changes it.
struct House {
    making: Option<Making>,
    /// What lists on their way to the card may still use, and since when nobody else does.
    old: Vec<(Instant, Arc<Tracer>)>,
    /// It could not be made for this level.
    refused: Option<(usize, String)>,
    /// Since when it is there for nothing.
    idle: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Named {
    frame: u64,
    at: [u64; 2],
}

/// What a frame was last like.
#[derive(Clone, Copy)]
struct Last {
    size: [u32; 2],
    /// So many in a row were of that size.
    times: u32,
    profile: usize,
    shadows: bool,
}

/// The game's clock went to another hour then, and what was kept went so many times since.
struct Jumped {
    at: Instant,
    times: usize,
}

/// When that goes, in milliseconds after such a jump.
const FOLLOWS: [u64; 6] = [0, 1500, 4000, 8000, 14000, 22000];

pub(super) struct Here {
    /// An engine is there, and nothing that lasts stands against it.
    open: AtomicBool,
    /// Something is held, or a thread is at work.
    any: AtomicBool,
    tracer: Mutex<Option<Arc<Tracer>>>,
    house: Mutex<House>,
    named: Mutex<Option<Named>>,
    last: Mutex<Last>,
    /// The game's clock as it was last told ([`schedule`]).
    clock: AtomicU32,
    jumped: Mutex<Option<Jumped>>,
    /// The left half of this frame stays the engine's ([`settings::split`], looked at once a frame: what is left out and what the programs are told go together).
    split: AtomicBool,
    pub(in crate::render) shadows: AtomicBool,
    /// Width before DLSS of a comparison RR just finished. Taken once by the window, never by a generated picture.
    compared: AtomicU32,
    /// The last frame whose light was ours, plus one (0: the engine's is).
    ran: AtomicU64,
    /// The same for what water mirrors.
    water: AtomicU64,
    /// The size of the last picture DLSS made larger (width above, height below), and the last frame Ray Reconstruction made, plus one.
    picture: AtomicU64,
    denoised: AtomicU64,
    /// Why the light is not ours, although it is asked for.
    why: Mutex<Option<String>>,
    pub(super) counts: Counts,
    looks: Mutex<Option<looks::Look>>,
}

pub(super) static HERE: Here = Here::new();

/// Whether recorders have to look at what they dispatch and draw.
#[inline]
pub(super) fn open() -> bool {
    HERE.open.load(Relaxed)
}

/// Whether something of ours is to be done at this program of the engine's.
pub(super) fn knows(program: u64) -> bool {
    program == places::hash::SUN_LAST || tracer::JOBS.iter().any(|(title, _)| title.hash == program)
}

/// The engine ended a frame.
pub(super) fn frame(r: &Renderer) {
    let any = HERE.any.load(Relaxed);
    if settings::on() || any {
        let wait = waiting();
        // Drain work already submitted even after dawn. Once empty, the
        // engine renders on its own until the script supplies a night time.
        if wait.is_none() || any || settings::owes() {
            HERE.turn(r, wait);
        }
    }
}

/// DLSS made a picture larger, from this size; `denoised`: Ray Reconstruction did.
pub(super) fn pictured(render: [u32; 2], frames: u64, denoised: bool) {
    HERE.pictured(render, frames, denoised);
}

pub(super) fn substituted(render: [u32; 2], frames: u64, bridge: bool) {
    HERE.substituted(render, frames, bridge);
}

/// Column in the displayed picture where the right side starts, or zero without a comparison.
pub(super) fn divider(width: u32) -> u32 {
    HERE.divider(width)
}

/// What the game's clock shows, after each update of its scripts once the player has wanted the light of paths: also while it is off then, so that time
/// that only went by is no jump when it is on again, and a jump is known with its time.
pub(crate) fn clock(hours: u32, minutes: u32) {
    HERE.clock(hours, minutes);
}

pub(crate) fn clock_missing() {
    HERE.clock.store(0, Relaxed);
}

/// The master switch remains the player's choice, independent of the clock.
pub(crate) fn waiting() -> Option<&'static str> {
    if !settings::night_only() {
        return None;
    }
    schedule::waiting(HERE.clock.load(Relaxed))
}

/// Its memory and programs are there: turned on, it needs a frame or two.
pub(crate) fn ready() -> bool {
    held(&HERE.tracer).is_some()
}

/// The light on the screen is ours.
pub(crate) fn runs() -> bool {
    HERE.ran.load(Relaxed) != 0
}

/// These passes share one buffer. A UAV barrier orders work on its own queue only.
/// Use the queues actually installed at startup, including the original five-thread configuration.
fn check_queue(one: bool, parallel: bool, split: bool) -> Result<(), &'static str> {
    // (With it on at the start, all three are as it needs them: [`settings::begins`].)
    if parallel {
        return Err("restart the game. Path tracing then turns Asynchronous compute off by itself");
    }
    if !one {
        return Err("path tracing needs one queue. Restart the game: it then turns Asynchronous compute off by itself");
    }
    // What was done of a frame is known by the piece of its lists, and a split has two of them for one phase.
    if split {
        return Err("restart the game. Path tracing then turns Split lighting work off by itself");
    }
    Ok(())
}

/// It is wanted, and only the next start can make room for it.
pub(crate) fn needs_start() -> bool {
    use crate::engine::threads;
    settings::on() && !holds() && check_queue(threads::one_queue(), threads::parallel_compute(), crate::engine::splits::active()).is_err()
}

/// What it does now, for the menu.
pub(crate) fn status() -> String {
    if !settings::on() {
        return if settings::seen() && crate::panels::end_is_free() { "Off now. End turns it on again" } else { "Off" }.into();
    }
    if let Some(reason) = waiting() {
        return darner_core::i18n::text(reason).into();
    }
    if HERE.ran.load(Relaxed) != 0 {
        let [w, h] = HERE.picture().unwrap_or_default();
        return format!("On: {} at {w} x {h}", HERE.profile().name);
    }
    match &*held(&HERE.why) {
        Some(why) => format!("Not yet: {why}"),
        None => "On from the next frame".into(),
    }
}

/// What it did, behind what else the log says of the frames; nothing if it was never asked for.
pub(super) fn line() -> String {
    if HERE.counts.ours.load(Relaxed) + HERE.counts.theirs.load(Relaxed) == 0 { String::new() } else { HERE.line() }
}

impl Here {
    const fn new() -> Here {
        Here {
            open: AtomicBool::new(false),
            any: AtomicBool::new(false),
            tracer: Mutex::new(None),
            house: Mutex::new(House { making: None, old: Vec::new(), refused: None, idle: None }),
            named: Mutex::new(None),
            last: Mutex::new(Last { size: [0; 2], times: 0, profile: 0, shadows: true }),
            clock: AtomicU32::new(0),
            jumped: Mutex::new(None),
            split: AtomicBool::new(false),
            shadows: AtomicBool::new(true),
            compared: AtomicU32::new(0),
            ran: AtomicU64::new(0),
            water: AtomicU64::new(0),
            picture: AtomicU64::new(0),
            denoised: AtomicU64::new(0),
            why: Mutex::new(None),
            counts: Counts {
                ours: AtomicU64::new(0),
                theirs: AtomicU64::new(0),
                anew: AtomicU64::new(0),
                glass: AtomicU64::new(0),
                water: AtomicU64::new(0),
                sun: AtomicU64::new(0),
                lamps: AtomicU64::new(0),
                guides: AtomicU64::new(0),
            },
            looks: Mutex::new(None),
        }
    }

    /// Whether the light of the frames recorded now is ours: the last gather made it, and not long ago. (What the engine records before a frame's gather,
    /// or beside it, goes by the one before.)
    pub(super) fn runs(&self, frames: u64) -> bool {
        let ran = self.ran.load(Relaxed);
        ran != 0 && (frames + 1).abs_diff(ran) <= BESIDE
    }
    /// What water mirrors is made in this frame, for the engine's last pass over that.
    pub(super) fn water_made(&self, frames: u64) {
        self.water.store(frames + 1, Relaxed);
    }
    pub(super) fn has_water(&self, frames: u64) -> bool {
        let made = self.water.load(Relaxed);
        made != 0 && (frames + 1).abs_diff(made) <= 1
    }
    pub(super) fn tracer(&self) -> Option<Arc<Tracer>> {
        held(&self.tracer).clone().filter(|_| self.open.load(Relaxed))
    }
    pub(super) fn profile(&self) -> &'static Profile {
        &PROFILES[settings::profile()]
    }
    /// The clock that the wind in the leaves goes by.
    pub(super) fn seconds(&self) -> f32 {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        (START.elapsed().as_secs_f64() % 3600.0) as f32
    }

    fn pictured(&self, render: [u32; 2], frames: u64, denoised: bool) {
        self.picture.store(u64::from(render[0]) << 32 | u64::from(render[1]), Relaxed);
        self.denoised.store(if denoised { frames + 1 } else { 0 }, Relaxed);
        let compare = denoised && self.split() && self.runs(frames) && !render.contains(&0);
        self.compared.store(if compare { render[0] } else { 0 }, Relaxed);
    }
    /// A single substitute of the same size need not discard the paths. Keep the
    /// last real RR stamp unchanged. Never draw the divider over the substitute.
    fn substituted(&self, render: [u32; 2], frames: u64, bridge: bool) {
        if bridge && frames != 0 && self.denoised.load(Relaxed) == frames && self.picture() == Some(render) {
            self.compared.store(0, Relaxed);
        } else {
            self.pictured(render, frames, false);
        }
    }

    fn divider(&self, width: u32) -> u32 {
        if self.compared.load(Relaxed) == 0 {
            return 0;
        }
        let render = u64::from(self.compared.swap(0, Relaxed));
        // edgeOf in instead.hlsl uses whole groups, before DLSS. Canvas coordinates exclude the bars.
        let edge = (render / 2) & !7;
        if edge == 0 {
            return 0;
        }
        ((edge * u64::from(width) + render / 2) / render) as u32
    }
    fn picture(&self) -> Option<[u32; 2]> {
        let both = self.picture.load(Relaxed);
        (both != 0).then_some([(both >> 32) as u32, both as u32])
    }

    // ---- What lasts ------------------------------------------------------------------------------------------------------------------------

    /// Which of [`world::SIZES`] the light can be ours with, or what stands against it.
    fn wanted(&self, r: &Renderer) -> Result<usize, String> {
        use crate::engine::threads;
        check_queue(threads::one_queue(), threads::parallel_compute(), crate::engine::splits::active())?;
        if !programs::there() {
            return Err("this build has no programs for it (it was made without dxc)".into());
        }
        if !r.rays.on() || !card::traces() {
            return Err("it needs a card that traces rays, and ray tracing on".into());
        }
        rr::there().map_err(|why| format!("it needs Ray Reconstruction: {why}"))?;
        if rr::given_up() {
            return Err("it needs Ray Reconstruction, which has given up until the next start".into());
        }
        if !rr::on() {
            return Err("it needs Ray Reconstruction: turn it on".into());
        }
        if !rr::makes() {
            return Err("it needs DLSS as the upscaler".into());
        }
        let picture = self.picture().ok_or("it waits for the first picture of the game's world")?;
        Ok(world::room(picture, tracer::memory())?)
    }

    /// Once a frame: memory and programs come when they are wanted and go when they are not.
    fn turn(&self, r: &Renderer, wait: Option<&'static str>) {
        if wait.is_some() {
            self.close_for_day();
        }
        self.split.store(wait.is_none() && settings::split(), Relaxed);
        self.shadows.store(settings::shadows(), Relaxed);
        let mut house = held(&self.house);
        house.old.retain(|(since, _)| !r.lists.through(*since));
        looks::tell(&self.looks, |since| r.lists.through(since));
        let guides = guides::frame(|since| r.lists.through(since));
        if let Some(making) = house.making.take_if(|m| m.thread.is_finished()) {
            match making.thread.join().unwrap_or_else(|_| Err("the thread that made it broke off".into())) {
                Ok(tracer) => {
                    tracing::info!("VIPT: ready, for up to {} pixels, with {} MiB", world::SIZES[tracer.level], world::size_for(world::SIZES[tracer.level]) >> 20);
                    let before = held(&self.tracer).replace(Arc::new(tracer));
                    house.old.extend(before.map(|e| (Instant::now(), e)));
                }
                Err(why) if !making.given_up.load(Relaxed) => {
                    tracing::warn!("VIPT: not to be had: {why}");
                    house.refused = Some((making.level, why));
                }
                Err(_) => {}
            }
        }
        let on = settings::on() && wait.is_none();
        if !on {
            // (Turned on again, it is tried again.)
            house.refused = None;
        }
        let wanted = if on { self.wanted(r) } else { Err(String::new()) };
        let have = held(&self.tracer).as_ref().map(|e| e.level);
        let open = match &wanted {
            Ok(level) => {
                house.idle = None;
                let ready = have.is_some_and(|have| have >= *level);
                if !ready {
                    let refused = house.refused.as_ref().filter(|r| r.0 == *level).map(|r| r.1.clone());
                    let why = match (refused, have) {
                        (Some(why), _) => format!("the card or its driver refused it ({why})"),
                        (None, _) if house.making.as_ref().is_some_and(|m| m.started.elapsed() >= Duration::from_secs(300)) => {
                            "still preparing after five minutes. Check video memory or try a smaller render size".into()
                        }
                        (None, None) => "its programs are being made: longer the first time".into(),
                        (None, Some(_)) => "it makes room for a larger picture".into(),
                    };
                    if house.making.is_none() && house.refused.as_ref().is_none_or(|r| r.0 != *level) {
                        house.making = Some(make(&r.device, *level));
                    }
                    self.stands_back(why);
                }
                ready
            }
            Err(why) => {
                self.stands_back(why.clone());
                if house.idle.get_or_insert_with(Instant::now).elapsed() >= stays(on || (settings::on() && HERE.clock.load(Relaxed) == 0), wait.is_none() && settings::is_off_for_now()) {
                    if let Some(making) = &house.making {
                        making.given_up.store(true, Relaxed);
                    }
                    let old = held(&self.tracer).take();
                    if old.is_some() {
                        guides::leave();
                    }
                    house.old.extend(old.map(|e| (Instant::now(), e)));
                    house.refused = None;
                }
                false
            }
        };
        self.open.store(open, Relaxed);
        if settings::owes() {
            let refused = matches!(&wanted, Ok(level) if house.refused.as_ref().is_some_and(|r| r.0 == *level));
            if let Some(reason) = wait {
                settings::told();
                crate::panels::brief(darner_core::i18n::text(reason));
            } else if let Some(news) = self.news(wanted.as_ref().err(), refused) {
                settings::told();
                crate::panels::brief(&news);
            }
        }
        let holds = held(&self.tracer).is_some() || held(&self.looks).is_some() || house.making.is_some() || !house.old.is_empty();
        let any = guides || holds || house.refused.is_some();
        self.any.store(any, Relaxed);
    }

    /// A time jump may cross dawn and dusk within a couple of frames.
    /// No pending comparison, water result or gather may bridge that gap.
    fn close_for_day(&self) {
        if self.open.swap(false, Relaxed) {
            *held(&self.named) = None;
            held(&self.last).times = 0;
        }
        self.ran.store(0, Relaxed);
        self.compared.store(0, Relaxed);
        self.water.store(0, Relaxed);
    }

    /// What a key that turned it on came to. (None: that is not known yet.)
    fn news(&self, against: Option<&String>, refused: bool) -> Option<String> {
        match against {
            Some(why) if !why.is_empty() => Some(format!("Path tracing: {why}")),
            _ if refused => Some("Path tracing: the card or its driver refused it".into()),
            _ if self.ran.load(Relaxed) == 0 => None,
            _ => Some(if self.split() { BOTH } else { WHOLE }.into()),
        }
    }

    /// The engine's own light stays, for this reason. (None: it is off.)
    fn stands_back(&self, why: String) {
        self.ran.store(0, Relaxed);
        let mut last = held(&self.why);
        let why = (!why.is_empty()).then_some(why);
        if *last != why {
            if let Some(why) = &why {
                tracing::info!("VIPT: the game's own light stays: {why}");
            }
            *last = why;
        }
    }

    // ---- A frame ---------------------------------------------------------------------------------------------------------------------------

    /// The engine's rays of a frame go through these near scenes (0: there is none).
    pub(super) fn scenes_said(&self, frame: u64, at: [u64; 2]) {
        *held(&self.named) = Some(Named { frame, at });
    }

    /// Those scenes, if the card has them built and they are of these frames.
    pub(super) fn scenes(&self, rays: &Rays, frames: u64) -> Result<Scenes, String> {
        let named = (*held(&self.named)).ok_or("the game has not said which structures its rays go through")?;
        choose(named, frames, |at| {
            // (Only what is built has its triangles beside it, and what was given back has neither.)
            rays.at(at).and_then(|(_, built)| built)?;
            rays.beside(at).map(|place| rays.pool() + place)
        })
    }

    /// Whether this frame can be ours, and what it begins with. `size`: of the depth its gather reads.
    pub(super) fn begins(&self, level: usize, size: [u32; 2], frames: u64) -> Result<Begins, String> {
        let denoised = self.denoised.load(Relaxed);
        if denoised == 0 || (frames + 1).saturating_sub(denoised) > UNSEEN {
            return Err("Ray Reconstruction did not make the last pictures".into());
        }
        if size.contains(&0) || world::pixels(size) > world::SIZES[level] {
            return Err(format!("a picture of {} x {} has no room in the memory there is", size[0], size[1]));
        }
        let profile = settings::profile();
        let mut last = held(&self.last);
        let shadows = self.shadows.load(Relaxed);
        let same = last.size == size && last.profile == profile && last.shadows == shadows;
        *last = Last { size, profile, shadows, times: if last.size == size { last.times.saturating_add(1) } else { 1 } };
        // (The programs see themselves that a picture has another size than the last one.)
        let anew = self.hour_is_new(Instant::now()) | !same | !self.runs(frames);
        if anew {
            self.counts.count(&self.counts.anew);
        }
        Ok(Begins { groups: world::cover(size), profile: &PROFILES[profile], anew })
    }

    /// Groups of 8 x 8 for passes in other lists than the gather's, which may be of the frame before it or after: as few as cover the picture once its size
    /// stands, before that as many as there can be. (The programs know the size, and leave alone what is outside.)
    pub(super) fn groups(&self, level: usize) -> [u32; 2] {
        let last = *held(&self.last);
        if last.times >= STANDS && self.picture() == Some(last.size) { world::cover(last.size) } else { world::most(level, last.size) }
    }

    pub(super) fn split(&self) -> bool {
        self.split.load(Relaxed)
    }

    /// Whether the engine's probes and its rays for mirrors have nothing to do in this frame.
    pub(super) fn leaves_out(&self, frames: u64) -> bool {
        self.runs(frames) && !self.split()
    }

    /// A night slept through, or a time picked in the trainer: the light kept on walls and in the haze is that of another hour, and what is seldom looked at
    /// would keep it for a minute and more.
    fn clock(&self, hours: u32, minutes: u32) {
        let now = schedule::sample(hours, minutes);
        let previous = self.clock.swap(now, Relaxed);
        if schedule::jumped(previous, now) {
            *held(&self.jumped) = Some(Jumped { at: Instant::now(), times: 0 });
        }
    }

    /// Whether what is kept has to go for that. The game's sky and lamps take a while to follow its clock, so it goes several times ([`FOLLOWS`]).
    fn hour_is_new(&self, now: Instant) -> bool {
        let mut jumped = held(&self.jumped);
        let Some(j) = jumped.as_mut() else { return false };
        let due = FOLLOWS.iter().take_while(|&&ms| now.saturating_duration_since(j.at) >= Duration::from_millis(ms)).count();
        let anew = due > j.times;
        j.times = due;
        if due == FOLLOWS.len() {
            *jumped = None;
        }
        anew
    }

    /// The gather of a frame has the light of ours, or why it has not.
    pub(super) fn gathered(&self, frames: u64, made: Result<(), String>) {
        match made {
            Ok(()) => {
                self.ran.store(frames + 1, Relaxed);
                if self.counts.ours.fetch_add(1, Relaxed) == 0 {
                    tracing::info!("VIPT: the light is ours, {}", self.profile().name);
                }
                *held(&self.why) = None;
            }
            Err(why) => {
                self.counts.count(&self.counts.theirs);
                self.stands_back(why);
            }
        }
    }

    /// Now and then, what the programs counted is copied for the log.
    pub(super) fn look_back(&self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, tracer: &Tracer, frames: u64) {
        looks::ask(&self.looks, device, list, tracer, frames);
    }

    /// The counters in a few words.
    fn line(&self) -> String {
        let n = |v: &AtomicU64| v.load(Relaxed);
        let c = &self.counts;
        format!(
            "; VIPT: {} frames of ours, {} of the game's, {} begun anew; sun {}, glass {}, water {}, draws of lamps {}, pictures with our guides {}",
            n(&c.ours),
            n(&c.theirs),
            n(&c.anew),
            n(&c.sun),
            n(&c.glass),
            n(&c.water),
            n(&c.lamps),
            n(&c.guides),
        )
    }
}

/// How long memory that is of no use stays. (`on`: also while only the clock is not known, as when a place loads at night.)
fn stays(on: bool, off_for_now: bool) -> Duration {
    match (on, off_for_now) {
        (true, _) => IDLE,
        (false, true) => COMPARES,
        (false, false) => Duration::ZERO,
    }
}

/// What the rays may go through of what was named. `there`: where the triangles of its instances are, for a structure that is built.
fn choose(named: Named, frames: u64, there: impl Fn(u64) -> Option<u64>) -> Result<Scenes, String> {
    if frames.abs_diff(named.frame) > BESIDE {
        return Err("the structures the game named are of a frame long gone".into());
    }
    let built = |at: u64| there(at).filter(|_| at != 0);
    let [first, second] = named.at;
    let triangles = built(first).ok_or("the structure of what stands near is not built")?;
    // (Named twice, everything would be hit twice.)
    let other = built(second).filter(|_| second != first);
    Ok(Scenes { at: [first, if other.is_some() { second } else { first }], instances: [triangles, other.unwrap_or(triangles)], second: other.is_some() })
}

fn make(device: &ID3D12Device, level: usize) -> Making {
    let given_up = Arc::new(AtomicBool::new(false));
    let (device, over) = (device.clone(), given_up.clone());
    let work = move || {
        let began = Instant::now();
        let made = Tracer::make(&device, level, &|| over.load(Relaxed));
        tracing::info!("VIPT: {} after {} ms", if made.is_ok() { "made" } else { "broken off" }, began.elapsed().as_millis());
        made
    };
    Making { level, started: Instant::now(), given_up, thread: std::thread::spawn(work) }
}

#[cfg(test)]
mod tests;
