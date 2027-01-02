//! Puts the renderer together and in the engine's place (`docs/PC_RENDER.md`, "Switches").
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;

use super::ahead::{Drawn, Wanted};
use super::broken::Broken;
use super::card;
use super::compiled::{self, Compiled};
use super::device::{self, Device, Parts};
use super::driver;
use super::engine::Engine;
use super::files::Files;
use super::frames;
use super::handles;
use super::hooks;
use super::met::Met;
use super::objects::Objects;
use super::pace::Pace;
use super::pack::Pack;
use super::pipelines::{Pipelines, kept_here};
use super::prepare;
use super::programs::Programs;
use super::recorder::Renderer;
use super::sampler_places;
use super::screen::{Asked, Screen};
use super::space::Space;
use super::submit::Submission;
use super::textures::{Rest, Textures};
use super::views::{Views, Writer};
use crate::panels::building;
use crate::system::window;

/// The buffer of the tables' words: one for every persistent view, twice, and what draws of [`super::space`]'s frames in flight need besides.
const TABLES: u64 = 64 << 20;
/// Threads that make pipelines.
const PIPELINE_THREADS: usize = 8;
/// Threads that lay out textures which came whole with their resource.
const LOAD_THREADS: usize = 2;
/// How long a draw waits for its pipeline before it is left out.
const WAIT: Duration = Duration::from_secs(5);
/// A turn of the pipelines ([`Pipelines::turn`]).
const TURN: Duration = Duration::from_secs(1);

/// Where this renderer finds its things.
pub struct Places {
    /// The pack with the PC programs ([`super::pack`]). Beside it, with the ending `pipelines`, lies the list of the engine's pipelines.
    pub programs: PathBuf,
    /// The folder for what is kept of pipelines from run to run.
    pub pipelines: PathBuf,
}

impl Places {
    /// The pack beside the other with what mods bring ([`Pack::with_more`]).
    pub(super) fn more(&self) -> PathBuf {
        self.programs.with_file_name("render.more.pack")
    }
}

/// The folder for what is kept of pipelines (`DARNER_PC_RENDER_KEEP=0`: nothing is).
pub(super) fn folder(places: &Places) -> Option<PathBuf> {
    let kept = !std::env::var("DARNER_PC_RENDER_KEEP").is_ok_and(|v| v.trim() == "0");
    kept.then(|| places.pipelines.join("pc"))
}

/// The lists of the engine's pipelines: what it was seen to create anywhere, a file beside the pack; what else it created on this PC ([`met`]), also
/// with the renderer before this one. (A few are created only where the game needs them, so no single run knows them all.)
pub(super) fn known(places: &Places) -> Vec<PathBuf> {
    vec![places.programs.with_extension("pipelines"), prepare::own_list(places), places.pipelines.join("created-pipelines.bin")]
}

/// What the driver made of pipelines in earlier runs, and what those drew with. Without a folder, or if somebody else is at its files, the renderer
/// does without: all is compiled at its first use.
pub(super) fn kept(device: &ID3D12Device, queue: &ID3D12CommandQueue, folder: Option<&Path>) -> (Option<Compiled>, Option<Drawn>, Vec<Wanted>) {
    let Some(folder) = folder else { return (None, None, Vec::new()) };
    let say = |why: String| tracing::warn!(why, "PC renderer: pipelines are not kept");
    let compiled = compiled::card(device).and_then(|head| Compiled::open(folder, head));
    let compiled = compiled.and_then(|all| sampler_places::hold(device, queue, folder).map(|()| all)).map_err(say).ok();
    if compiled.is_some() {
        let own = driver::with_its_own(device);
        tracing::info!("PC renderer: compiled pipelines are kept in {}; what Windows and the driver keep of them {own}", folder.display());
    }
    match Drawn::open(folder) {
        Ok((drawn, before)) => (compiled, Some(drawn), before),
        Err(why) => {
            say(why);
            (compiled, None, Vec::new())
        }
    }
}

/// The pipelines this driver's compiler crashes on, as far as that is known. The log names them.
pub(super) fn broken(device: &ID3D12Device, folder: Option<&Path>) -> Option<Broken> {
    let broken = Broken::open(folder?, &compiled::card(device).ok()?);
    broken.say();
    Some(broken)
}

/// Whether targets and depth rest in the graphics queue's own layout ([`Textures::on_one_queue`]): with AMD's cards, which gain by it (no other maker's
/// is known to), or as `DARNER_PC_RENDER_NEAR` has it; never with a second queue.
///
/// Where there is a second queue, `2` lets depth rest where both may read it ([`Rest::Both`]). In `COMMON` the graphics queue takes it away and back whenever it
/// tests against it, which the engine says nothing of, as it only reads: a program on the other queue may be reading it just then.
fn rest_near(one_queue: bool, amds: bool, asked: Option<&str>) -> Rest {
    match (one_queue, asked.map(str::trim)) {
        (false, Some("2")) => Rest::Both,
        (false, _) | (_, Some("0")) => Rest::All,
        (true, Some("1" | "2")) => Rest::Graphics,
        _ => if amds { Rest::Graphics } else { Rest::All },
    }
}

/// The driver would fill the PC over one pipeline: the game begins again without it. (If it could not be put on the list, that would happen again and
/// again: then the game only ends.)
fn without_it(is_listed: bool) {
    if is_listed { crate::system::again(Vec::new(), Vec::new()) } else { crate::system::end("a pipeline the driver finds no end with, which could not be put on the list") }
}

/// Replaces the engine's graphics functions. On an error the title must not be started: it would draw with half of each.
///
/// # Safety
/// `base` is where the build all of this is for is mapped, for good, and none of its code has run. Behind [`super::card`].
pub unsafe fn install(base: usize, places: &Places) -> Result<(), String> {
    let card::Card { device, graphics, .. } = card::get().ok_or("PC renderer: there is no device")?;
    let device = device.clone();
    let bg_work_disabled = driver::leaves_programs(&device);
    super::vrs::init(&device);
    let folder = folder(places);
    prepare::before_play(&device, places);
    let (compiled, drawn, before) = kept(&device, graphics, folder.as_deref());
    super::rr::made::if_wanted(&places.programs.with_file_name("render.raw.pack"));
    let pack = Arc::new(Pack::open(&places.programs)?.with_others(std::env::var_os("DARNER_PC_RENDER_SWAP").map(Into::into)).with_raw(&places.programs.with_file_name("render.raw.pack")).with_more(&places.more()));
    pack.read_ahead_from_a_hard_disk();
    super::rr::raw_is_there(pack.any_raw());
    let asked = std::env::var("DARNER_PC_RENDER_PIPELINES").ok().and_then(|v| v.trim().parse().ok());
    let pipelines = Pipelines::with(&device, pack.clone(), PIPELINE_THREADS, compiled)?.at_most(asked.unwrap_or_else(kept_here));
    let pipelines = if asked.is_none() { pipelines.as_memory_allows() } else { pipelines };
    let pipelines = pipelines.without(broken(&device, folder.as_deref())).guarded(without_it);
    let space = Arc::new(Space::new(&device)?);
    let near = rest_near(crate::engine::threads::one_queue(), card::radeon().is_some(), std::env::var("DARNER_PC_RENDER_NEAR").ok().as_deref());
    let near = if near == Rest::Both && !super::layouts::read_by_both(&device) {
        tracing::warn!("PC renderer: DARNER_PC_RENDER_NEAR=2 is left out: this Direct3D does not know the layout for depth that both queues read");
        Rest::All
    } else {
        near
    };
    tracing::info!("PC renderer: targets and depth rest in {}", match near {
        Rest::All => "COMMON",
        Rest::Graphics => "the graphics queue's own layout",
        Rest::Both => "COMMON, and depth where both queues read it",
    });
    let textures = Arc::new(Textures::new(&device)?.resting(near));
    let tables = Arc::new(space.near(TABLES)?);
    let files = Files::new(&device)?;
    let views = Views::new(&device, space.clone(), textures.clone(), tables, files.clone())?;
    // A draw waits for its pipeline. What is left out may never come again: the engine fills tables its lighting divides by once, while it
    // starts, and draws into atlases when something appears.
    let wait = if std::env::var("DARNER_PC_RENDER_WAIT").is_ok_and(|v| v.trim() == "0") { Duration::ZERO } else { WAIT };
    let programs = Programs::new(pipelines, Box::new(device::described), wait).noted_in(drawn).with_raw_of(pack.clone());
    let programs = {
        let pack = pack.clone();
        programs.with_same_surface(move |hash| pack.has_same_surface(hash), super::renewed::same_surface::on)
    };
    super::clock::start(&device);
    crate::panels::card_in_the_log();
    {
        let (space, views, all) = (space.clone(), views.clone(), space.clone());
        super::crash::ask(Box::new(move |va| space.what_is(va).or_else(|| views.beside(va))), Box::new(move || all.whereabouts()));
    }
    super::trail::start(&device);
    let mut lists = Submission::new(&device, graphics.clone(), space.mapper().clone())?;
    if super::wine::queues_in_step() {
        tracing::info!("PC renderer: the card's queues wait for each other's memory and textures (DARNER_PC_RENDER_WINE_SYNC=0: they do not)");
        lists = lists.behind(views.files.fence().clone()).showing(views.clone());
    }
    let lists = Arc::new(lists.carrying(textures.clone()));
    let screen = Arc::new(Screen::new(&device, lists.queue(0).clone(), textures.clone(), Box::new(Asked), |_| window::handle(), crate::panels::over)?);
    // SAFETY: the caller's.
    let engine = unsafe { Engine::at(base) };
    let met = Arc::new(Met::new(pack));
    let made: &'static Device = Box::leak(Device::new(Parts {
        objects: Objects::new(lists.clone(), screen.clone(), base),
        writer: Writer::new(views.clone(), engine.views),
        files: files.clone(),
        hears: views.clone(),
        met: met.clone(),
        // SAFETY: as above.
        memory: unsafe { crate::system::allocator(base) },
        pace: Pace::new(frames::most, frames::begins),
    }));
    super::libraries::device_is(made.address());
    let r = Arc::new(Renderer::new(&device, engine, space, textures, views.clone(), programs, lists.clone())?);
    let thread = |name: String, f: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new().name(name).spawn(f).map(drop).map_err(|e| format!("PC renderer: a thread: {e}"))
    };
    thread("pc-away".into(), Box::new(super::away::work))?;
    {
        let f = files.clone();
        thread("pc-files".into(), Box::new(move || f.work()))?;
    }
    for i in 0..LOAD_THREADS {
        let f = files.clone();
        thread(format!("pc-loads-{i}"), Box::new(move || f.work_loads()))?;
    }
    {
        let f = files.clone();
        thread("pc-keeps".into(), Box::new(move || f.work_keeps()))?;
    }
    // (The functions in place of its streaming name textures by handles, and write views of them without the device.)
    if !handles::answer(files, Writer::new(views, r.engine.views)) {
        return Err("PC renderer: it is there already".into());
    }
    if let Some(folder) = folder {
        let (known, r) = (known(places), r.clone());
        // (Behind what draws wait for, on the threads that make those.)
        thread("pc-met".into(), Box::new(move || {
            let make = |of: &_| drop(r.programs.pipelines.prepare(of, false));
            met.work(&folder, &known, if super::met::Met::makes_at_once() { Some(&make) } else { None });
        }))?;
    }
    {
        let l = lists.clone();
        thread("pc-landed".into(), Box::new(move || l.work()))?;
        let l = lists.clone();
        thread("pc-lists".into(), Box::new(move || l.make_ready()))?;
    }
    {
        let (r, mapper) = (r.clone(), r.space.mapper().clone());
        thread("pc-memory".into(), Box::new(move || r.space.work()))?;
        let copies = mapper.clone();
        thread("pc-mapping".into(), Box::new(move || mapper.work()))?;
        thread("pc-copies".into(), Box::new(move || copies.work_copies()))?;
    }
    {
        let (r, lists) = (r.clone(), lists.clone());
        let mut tell = (!bg_work_disabled && std::env::var("DARNER_PC_RENDER_LEARN").is_ok_and(|v| v.trim() == "0")).then(|| device.clone());
        let turns = move || {
            let (mut driver_last, mut told) = (None, false);
            let (mut kept_last, behind) = (None, driver::Behind::wanted());
            for turn in 0u64.. {
                super::stood::rest(TURN);
                if turn.is_multiple_of(5) {
                    driver::look(&mut driver_last);
                    // (Before play they may have all there is.)
                    if super::frames::world_drawn()
                        && let Some(kept) = driver::give_way(behind, &mut kept_last)
                    {
                        tracing::info!("PC renderer: {kept}");
                    }
                }
                match tell.as_ref().map(driver::learnt_nothing) {
                    Some(Ok(())) if !told => {
                        tracing::info!("PC renderer: the driver takes it that what it learnt is of no use; its threads may work on all the same");
                        told = true;
                    }
                    Some(Err(why)) => {
                        tracing::warn!(why, "PC renderer: the driver goes on learning");
                        tell = None;
                    }
                    _ => {}
                }
                // SAFETY: a draw has a pipeline in its list, or is through with it, within microseconds; or the title stands still for good.
                unsafe { r.programs.turn(&|when| lists.through(when)) };
            }
        };
        thread("pc-pipelines".into(), Box::new(turns))?;
    }
    {
        let r = r.clone();
        let build = blake3::Hash::from_hex(crate::title::BUILD).ok();
        // SAFETY: the engine's own time of its last frame, eight bytes at an address of eight's multiple, there as long as the program is. It is only
        // ever stored to and compared.
        let beats = build.and_then(|build| darner_loader::watchdog_heartbeat(base, &build)).map(|at| unsafe { &*(at as *const AtomicU64) });
        let turns = move || {
            let mut since = None;
            building::turns(&mut || {
                since = beats.and_then(|beats| alive(beats, r.programs.waiting(), since));
                r.programs.waits()
            })
        };
        thread("pc-alive".into(), Box::new(turns))?;
    }
    {
        let (r, own, lists) = (r.clone(), prepare::own_list(places), known(places));
        let ahead = move || {
            r.programs.ahead(&before);
            let began = Instant::now();
            let usual = r.programs.usual(&lists, &before);
            let took = began.elapsed().as_secs_f64() * 1000.0;
            tracing::info!("PC renderer: made ahead: of {} pipelines this PC drew with, and {usual} more that runs usually draw with ({took:.0} ms)", before.len());
            match driver::wake(&device) {
                Ok(took) => tracing::info!("PC renderer: the driver's compiler is awake after {:.0} ms", took.as_secs_f64() * 1000.0),
                Err(why) => tracing::warn!(why, "PC renderer: the driver's compiler was not woken"),
            }
            let new = r.programs.keep(&own);
            if new > 0 {
                tracing::info!("PC renderer: {new} pipelines the last runs met are compiled and kept");
            }
        };
        thread("pc-ahead".into(), Box::new(ahead))?;
    }
    super::looks::start().map_err(|e| format!("PC renderer: a thread: {e}"))?;
    super::still::start().map_err(|e| format!("PC renderer: a thread: {e}"))?;
    super::sum_up::start().map_err(|e| format!("PC renderer: a thread: {e}"))?;
    // SAFETY: as above, and no code of the title runs yet.
    unsafe { hooks::install(base, r, lists, screen, made) }.map_err(|e| format!("PC renderer: {e}"))?;
    tracing::info!("PC renderer: it is in the engine's place");
    Ok(())
}

/// The engine ends itself when none of its frames got anywhere for 30 seconds. A draw waits for its pipeline, and where a world is entered for the
/// first time on a PC that has none of them yet, one frame waits for hundreds, half a minute and more. So the engine is told that it gets on for as long
/// as pipelines are being made; when none is, a frame that stands still ends it as before. Returns since when they are made without a pause.
fn alive(beats: &AtomicU64, waiting: u64, since: Option<Instant>) -> Option<Instant> {
    if waiting == 0 {
        if let Some(began) = since.filter(|s| s.elapsed() >= Duration::from_secs(10)) {
            tracing::info!("PC renderer: pipelines were being made for {:.0} s without a pause; they are there now", began.elapsed().as_secs_f64());
        }
        return None;
    }
    beats.fetch_add(1, Ordering::Relaxed);
    since.or_else(|| Some(Instant::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_rest_near_with_amds_cards_and_never_beside_a_second_queue() {
        assert_eq!([true, false].map(|amds| rest_near(true, amds, None)), [Rest::Graphics, Rest::All]);
        let one = [("0", true), ("1", false), (" 1 ", false), ("2", false), ("what", true)].map(|(asked, amds)| rest_near(true, amds, Some(asked)));
        assert_eq!(one, [Rest::All, Rest::Graphics, Rest::Graphics, Rest::Graphics, Rest::Graphics]);
        // Beside one only depth, if that is asked for.
        assert_eq!([None, Some("0"), Some("1"), Some("2")].map(|asked| rest_near(false, true, asked)), [Rest::All, Rest::All, Rest::All, Rest::Both]);
    }

    #[test]
    fn the_engine_is_told_that_it_gets_on_only_while_pipelines_are_made() {
        let beats = AtomicU64::new(7);
        assert_eq!((alive(&beats, 0, None), beats.load(Ordering::Relaxed)), (None, 7));
        let since = alive(&beats, 3, None);
        assert_eq!((since.is_some(), beats.load(Ordering::Relaxed)), (true, 8));
        assert_eq!((alive(&beats, 1, since), beats.load(Ordering::Relaxed)), (since, 9));
        assert_eq!((alive(&beats, 0, since), beats.load(Ordering::Relaxed)), (None, 9));
    }
}
