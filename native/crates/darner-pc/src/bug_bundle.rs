use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use darner_core::i18n;
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

use crate::panels;
use crate::player::{self, logs, zip};
use crate::render::bundle::{self, Eye, Gathered, Picture, Pixels, Stage};
use crate::render::{self, figures, generate, pictures, rr};
use crate::scene::replay;

/// How large the zip may get: people post it where 50 MB is the most.
const MOST_BYTES: usize = 45 << 20;
/// The same for the second one, with what the upscaler was given and made.
const MOST_BYTES_OF_THE_UPSCALER: usize = 160 << 20;
const ROOM_FOR_THE_SUMMARY: usize = 256 << 10;
const WAITS: Duration = Duration::from_secs(5);
const WAITS_FOR_THE_PLACE: Duration = Duration::from_millis(500);
/// Until a frame's list and the pictures of what it drew into are written (a second or two on most PCs).
const WAITS_FOR_THE_LIST: Duration = Duration::from_secs(20);
const DEFLATE_LEVEL: i32 = 3;

static UNDER_WAY: AtomicBool = AtomicBool::new(false);
static PLACE_WANTED: AtomicBool = AtomicBool::new(false);
static PLACE: Mutex<Option<Place>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Place {
    pub(crate) at: Option<[f32; 3]>,
    pub(crate) clock: Option<(u32, u32)>,
    pub(crate) weather: Option<u32>,
}

#[derive(Default)]
struct Machine {
    made: String,
    version: String,
    card: String,
    driver: String,
    memory: String,
    rays_wanted: bool,
    frame_generation: String,
    settings: String,
}

struct Names {
    profile: Option<String>,
    account: String,
    computer: String,
}

impl Names {
    fn own() -> Names {
        let of = |name: &str| std::env::var(name).unwrap_or_default().trim().to_owned();
        Names { profile: logs::own_profile().map(str::to_owned), account: of("USERNAME"), computer: of("COMPUTERNAME") }
    }

    fn masked(&self, text: &str) -> String {
        let text = logs::redact(text, self.profile.as_deref());
        logs::mask_names(&text, &[(&self.computer, "<computer>"), (&self.account, "<user>")])
    }
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

#[inline]
pub(crate) fn wants_place() -> bool {
    PLACE_WANTED.load(Relaxed)
}

pub(crate) fn stands(place: Place) {
    if PLACE_WANTED.swap(false, Relaxed) {
        *lock(&PLACE) = Some(place);
    }
}

pub(crate) fn take() -> bool {
    if UNDER_WAY.swap(true, Relaxed) {
        return false;
    }
    *lock(&PLACE) = None;
    PLACE_WANTED.store(true, Relaxed);
    bundle::HERE.arm();
    let work = || {
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        panels::menu_says(&done(make()));
    };
    let started = std::thread::Builder::new().name("pc-bug-bundle".into()).spawn(work);
    if let Err(e) = &started {
        drop(bundle::HERE.gather());
        done(Err(e.to_string()));
    }
    started.is_ok()
}

fn done(made: Result<PathBuf, String>) -> String {
    PLACE_WANTED.store(false, Relaxed);
    let note = match made {
        Ok(path) => {
            tracing::info!("bug bundle: {}", path.display());
            i18n::text("look.bug_bundle.done").replace("{path}", &path.display().to_string())
        }
        Err(why) => {
            tracing::warn!("bug bundle: not written: {why}");
            i18n::text("look.bug_bundle.failed").replace("{why}", &why)
        }
    };
    panels::notice(i18n::text("look.bug_bundle.label"), note.clone());
    UNDER_WAY.store(false, Relaxed);
    note
}

fn wait_for_the_frame() {
    let began = Instant::now();
    let mut frame_there = None;
    while began.elapsed() < WAITS {
        if bundle::HERE.settled() && (lock(&PLACE).is_some() || frame_there.get_or_insert_with(Instant::now).elapsed() > WAITS_FOR_THE_PLACE) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A frame written down: every draw with its programs and textures, and small pictures of all the renderer draws into. It is one of the frames right
/// behind the picture's, which so is the same with it and without. The files lie in a folder of their own for as long as it takes to read them.
fn written_down(folder: &Path) -> Result<Vec<zip::Entry>, String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let heard = render::contact_sheet_and_word(&folder.join("frame")).recv_timeout(WAITS_FOR_THE_LIST);
    let entries = match heard {
        Ok(Ok(_)) => Ok(frame_files(folder)),
        Ok(Err(why)) => Err(why),
        Err(_) => Err("no frame was written down in time".into()),
    };
    // (Only files of these names, and the folder once it is empty.)
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if file.file_name().to_string_lossy().starts_with("frame-") {
            let _ = std::fs::remove_file(file.path());
        }
    }
    let _ = std::fs::remove_dir(folder);
    entries
}

/// The files of a frame that was written down, as the zip has them: the texts, and the pictures packed.
fn frame_files(folder: &Path) -> Vec<zip::Entry> {
    let read = |name: &str| std::fs::read(folder.join(name)).ok();
    let texts = ["targets.txt", "list.txt"].into_iter().filter_map(|name| Some((format!("frame/{name}"), read(&format!("frame-{name}"))?)));
    let pictures = (1..).map_while(|n| Some((format!("frame/targets{n}.png"), png_of_bitmap(&read(&format!("frame-targets{n}.bmp"))?)?)));
    texts.chain(pictures).collect()
}

/// A bitmap of 32 bits a pixel, the top row first, as the contact sheet writes them.
fn png_of_bitmap(file: &[u8]) -> Option<Vec<u8>> {
    const HEAD: usize = 54;
    let word = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    let (width, height) = (word(18)?, word(22)?.wrapping_neg());
    let pixels = file.get(HEAD..)?;
    if width == 0 || height == 0 || pixels.len() as u64 != 4 * u64::from(width) * u64::from(height) {
        return None;
    }
    let texels: Vec<u8> = pixels.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    Some(pictures::png([width, height], &texels))
}

fn make() -> Result<PathBuf, String> {
    wait_for_the_frame();
    let mut gathered = bundle::HERE.gather();
    let place = *lock(&PLACE);
    let frame = written_down(&std::env::temp_dir().join(format!("darner-frame-{}", std::process::id()))).unwrap_or_else(|why| {
        gathered.notes.push(format!("no list of the frame: {why}"));
        Vec::new()
    });
    let machine = machine();
    let written = player::with_report_sources(|folders, files, to| {
        let when = player::save_share::dos_now();
        let name = format!("darner-bug-bundle-{}", player::stamp_for_a_name());
        let upscaler = pack_upscaler(&gathered.stages, when, MOST_BYTES_OF_THE_UPSCALER)?;
        let zip = pack(&gathered, &upscaler, place, &machine, logs::entries(folders, files), frame, &Names::own(), when, MOST_BYTES)?;
        if let Some(zip) = &upscaler.zip {
            logs::write_new(to, &format!("{name}-upscaler"), zip)?;
        }
        logs::write_new(to, &name, &zip)
    });
    written.map_err(|e| e.to_string())
}

fn machine() -> Machine {
    let ids = figures::card_ids().map_or_else(String::new, |(maker, card, _)| format!(" (vendor {maker:04x}, device {card:04x})"));
    let gib = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    Machine {
        made: player::save_share::stamp(),
        version: format!("build {}, darner-pc {}", option_env!("DARNER_BUILD_ID").unwrap_or("dev"), env!("CARGO_PKG_VERSION")),
        card: figures::card_name().unwrap_or_else(|| "not known".into()) + &ids,
        driver: figures::driver().unwrap_or_else(|| "not known".into()),
        memory: figures::memory().map_or_else(|| "not known".into(), |[[used, given], _]| format!("{:.1} of {:.1} GiB", gib(used), gib(given))),
        rays_wanted: rr::on(),
        frame_generation: generate::status(),
        settings: panels::picture_settings(),
    }
}

struct Filling {
    packing: zip::Packing,
    room: usize,
    inside: Vec<String>,
    left_out: Vec<String>,
}

impl Filling {
    fn put(&mut self, name: String, data: &[u8]) -> io::Result<bool> {
        let fits = self.packing.add(&name, data, self.room)?;
        if fits { self.inside.push(name) } else { self.left_out.push(name) }
        Ok(fits)
    }

    fn put_raw(&mut self, stem: &str, bytes: &[u8], about: &str) -> io::Result<()> {
        if self.put(format!("{stem}.bin"), bytes)? {
            self.put(format!("{stem}.json"), about.as_bytes())?;
        }
        Ok(())
    }

    fn put_picture(&mut self, picture: &Picture) -> io::Result<()> {
        match &picture.pixels {
            Pixels::Eight(texels) => self.put("picture.png".into(), &pictures::png(picture.size, texels)).map(drop),
            Pixels::Raw(rows) => {
                let [width, height] = picture.size;
                let about = format!("{{\"width\":{width},\"height\":{height},\"dxgi_format\":{}}}\n", picture.format);
                self.put_raw("picture", rows, &about)
            }
        }
    }
}

/// The second zip, where the upscaler was called, and what is in it and what did not fit.
struct Second {
    zip: Option<Vec<u8>>,
    inside: Vec<String>,
    left_out: Vec<String>,
}

fn pack_upscaler(stages: &[Stage], when: (u16, u16), most: usize) -> io::Result<Second> {
    let mut filling = Filling { packing: zip::Packing::new(when, DEFLATE_LEVEL), room: most, inside: Vec::new(), left_out: Vec::new() };
    for stage in stages {
        filling.put_raw(stage.name, &stage.bytes, &about_stage(stage))?;
    }
    let Filling { packing, inside, left_out, .. } = filling;
    let zip = if inside.is_empty() { None } else { Some(packing.done()?) };
    Ok(Second { zip, inside, left_out })
}

#[allow(clippy::too_many_arguments)]
fn pack(
    gathered: &Gathered,
    upscaler: &Second,
    place: Option<Place>,
    machine: &Machine,
    logs: Vec<zip::Entry>,
    frame: Vec<zip::Entry>,
    names: &Names,
    when: (u16, u16),
    most: usize,
) -> io::Result<Vec<u8>> {
    let mut filling = Filling {
        packing: zip::Packing::new(when, DEFLATE_LEVEL),
        room: most.saturating_sub(ROOM_FOR_THE_SUMMARY),
        inside: vec!["summary.txt".to_owned()],
        left_out: Vec::new(),
    };
    if let Some(picture) = &gathered.picture {
        filling.put_picture(picture)?;
    }
    let Place { at, clock, weather } = place.unwrap_or_default();
    let eye = gathered.upscaler.and_then(|facts| facts.camera);
    filling.put("scene.txt".into(), replay::steps(eye, at, clock, weather).as_bytes())?;
    for (name, data) in logs {
        let masked = names.masked(&String::from_utf8_lossy(&data));
        filling.put(name, masked.as_bytes())?;
    }
    // (Last: with little room the logs matter more.)
    for (name, data) in frame {
        filling.put(name, &data)?;
    }

    let summary = names.masked(&summary(gathered, upscaler, place, machine, &filling.inside, &filling.left_out, most));
    if !filling.packing.add("summary.txt", summary.as_bytes(), most)? {
        return Err(io::Error::other("the summary does not fit the bundle"));
    }
    filling.packing.done()
}

fn about_stage(stage: &Stage) -> String {
    let Stage { size: [width, height], format, copied_as, row, .. } = stage;
    format!("{{\"width\":{width},\"height\":{height},\"dxgi_format\":{format},\"copied_as\":{copied_as},\"row_bytes\":{row}}}\n")
}

fn summary(gathered: &Gathered, second: &Second, place: Option<Place>, machine: &Machine, inside: &[String], left_out: &[String], most: usize) -> String {
    let Place { at, clock, weather } = place.unwrap_or_default();
    let unknown = || "not known".to_owned();
    let picture = gathered.picture.as_ref().map_or_else(|| "none".into(), |picture| {
        let [width, height] = picture.size;
        let screen = if picture.white > 0.0 { format!("HDR with white at {} nits", picture.white) } else { "ordinary screen".into() };
        let holds = if picture.interface { "without Darner's panels" } else { "without the game's interface and Darner's panels (frame generation)" };
        format!("{width}x{height}, {screen}, {holds}")
    });
    let upscaler = gathered.upscaler.map_or_else(|| "not called".into(), |facts| {
        let ([from_width, from_height], [to_width, to_height]) = (facts.render, facts.output);
        format!("renders {from_width}x{from_height} for {to_width}x{to_height}")
    });
    let rays = match (machine.rays_wanted, gathered.upscaler.is_some_and(|facts| facts.rays)) {
        (true, true) => "on",
        (true, false) => "on in the settings, but it did not make this picture",
        (false, _) => "off",
    };
    let camera = gathered.upscaler.and_then(|facts| facts.camera).map_or_else(unknown, |Eye { at: [x, y, z], pitch, heading, fov }| {
        format!("at {x:.3} {y:.3} {z:.3}, pitch {pitch:.2}, heading {heading:.2}, field of view {fov:.2}")
    });
    let mut text = format!(
        "Darner bug bundle\n\
         made: {}\n\
         version: {}\n\
         card: {}\n\
         driver: {}\n\
         card memory: {}\n\
         picture: {picture}\n\
         upscaler: {upscaler}\n\
         Ray Reconstruction: {rays}\n\
         frame generation: {}\n\
         camera: {camera}\n\
         place: {}\n\
         clock: {}\n\
         weather: {}\n",
        machine.made,
        machine.version,
        machine.card,
        machine.driver,
        machine.memory,
        machine.frame_generation,
        at.map_or_else(unknown, |[x, y, z]| format!("{x:.3} {y:.3} {z:.3}")),
        clock.map_or_else(unknown, |(hours, minutes)| format!("{hours}:{minutes:02}")),
        weather.map_or_else(unknown, replay::weather_name),
    );
    let mut list = |title: String, lines: &[String]| {
        if !lines.is_empty() {
            text.push_str(&format!("\n{title}:\n"));
            lines.iter().for_each(|line| text.push_str(&format!("  {line}\n")));
        }
    };
    list("files".into(), inside);
    list(format!("left out, the zip may have {} MiB", most >> 20), left_out);
    list("in the second zip (-upscaler)".into(), &second.inside);
    list(format!("left out of the second zip, it may have {} MiB", MOST_BYTES_OF_THE_UPSCALER >> 20), &second.left_out);
    list("notes".into(), &gathered.notes);
    list("settings".into(), &machine.settings.lines().map(str::to_owned).collect::<Vec<_>>());
    text
}

#[cfg(test)]
#[path = "bug_bundle_tests.rs"]
mod tests;
