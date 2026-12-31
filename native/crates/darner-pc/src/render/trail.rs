//! What the card was at when it was lost, always on. The runtime's own record ([`super::crash`]) names every command, but costs the card about a
//! fifth of a frame, so it is off until a card was lost once, and the first loss says nothing. Here the card itself writes two numbers for each list
//! of ours and for each large step inside of one: one when it comes to it, one when it is through with it. They are written into memory of this
//! process, which stays when the device goes. What was begun and never finished is what the card was at.
//!
//! A thread of its own looks twenty times a second whether the card finished anything since, so that the report tells a card that hung for seconds from
//! one that stopped at once; and once a second it notes what the player had on ([`Moment`]), as nobody can be asked for it when the card is gone.
//!
//! `DARNER_CARD_MARKS=0`: none of it.
use std::borrow::Cow;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};
use windows::core::Interface;

/// Many frames' worth: a frame has a hundred or two.
const PLACES: usize = 1 << 13;
/// So many steps are told of at most, the oldest first: that is the likeliest.
const TOLD: usize = 12;
/// How often it is looked at whether the card gets on.
const LOOK: Duration = Duration::from_millis(50);
/// What the player has on is noted at each so many looks.
const NOTED: u32 = 20;

type Name = Cow<'static, str>;

/// A step that was begun in some list. (Its number; no two have the same.)
#[derive(Clone, Copy, Debug)]
pub(super) struct Step(u32);

pub(super) struct Trail {
    /// For each place the number of the step the card came to, and of the one it is through with.
    at: *mut [u32; 2],
    buffer: ID3D12Resource,
    address: u64,
    last: AtomicU32,
    /// Whose place it is by now, and its name.
    names: Vec<Mutex<(u32, Name)>>,
    /// The number that was in the last place of all, and since when.
    got_on: Mutex<(u32, Instant)>,
}
// SAFETY: memory that is never given back; a word at a time is read by us and written by the card.
unsafe impl Send for Trail {}
// SAFETY: as above.
unsafe impl Sync for Trail {}

impl Trail {
    fn new(device: &ID3D12Device) -> windows::core::Result<Self> {
        // (One more: what the card finished last, whichever step.)
        let bytes = (PLACES + 1) * size_of::<[u32; 2]>();
        let bytes = bytes.next_multiple_of(1 << 16);
        // SAFETY: memory of our own, whole granules of it, that stays; a heap over all of it and a buffer over all of the heap.
        unsafe {
            let at = VirtualAlloc(None, bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
            let heap: ID3D12Heap = device.cast::<ID3D12Device3>()?.OpenExistingHeapFromAddress(at)?;
            let desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes as u64,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
                ..Default::default()
            };
            let mut buffer: Option<ID3D12Resource> = None;
            device.CreatePlacedResource(&heap, 0, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut buffer)?;
            let buffer = buffer.expect("made");
            let names = (0..PLACES).map(|_| Mutex::new((0, Name::Borrowed("")))).collect();
            Ok(Self { at: at.cast(), address: buffer.GetGPUVirtualAddress(), buffer, last: AtomicU32::new(0), names, got_on: Mutex::new((0, Instant::now())) })
        }
    }

    fn place(step: u32) -> usize {
        step as usize % PLACES
    }

    /// The card writes the step's number, when it comes to this command or (`through`) when all before it is done.
    fn write(&self, list: &ID3D12GraphicsCommandList7, step: u32, through: bool) {
        let dest = self.address + (Self::place(step) * size_of::<[u32; 2]>() + usize::from(through) * 4) as u64;
        let mode = if through { D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_OUT } else { D3D12_WRITEBUFFERIMMEDIATE_MODE_MARKER_IN };
        let any = self.address + (PLACES * size_of::<[u32; 2]>()) as u64;
        let what = [dest, any].map(|dest| D3D12_WRITEBUFFERIMMEDIATE_PARAMETER { Dest: dest, Value: step });
        // SAFETY: a list that is being recorded, places in a buffer that stays; as many of each as are said.
        unsafe { list.WriteBufferImmediate(1 + u32::from(through), what.as_ptr(), Some([mode; 2].as_ptr())) };
    }

    /// Whether the card finished anything since the last look; how long ago it was seen to.
    fn look(&self) -> Duration {
        // SAFETY: the place behind the last one.
        let now = unsafe { (*self.at.add(PLACES)).as_ptr().read_volatile() };
        let mut got_on = self.got_on.lock().unwrap_or_else(PoisonError::into_inner);
        if got_on.0 != now {
            *got_on = (now, Instant::now());
        }
        got_on.1.elapsed()
    }

    fn begins(&self, list: &ID3D12GraphicsCommandList7, name: Name) -> Step {
        // (Nought is what stands there at first.)
        let step = self.last.fetch_add(1, Relaxed).wrapping_add(1).max(1);
        *self.names[Self::place(step)].lock().unwrap_or_else(PoisonError::into_inner) = (step, name);
        self.write(list, step, false);
        Step(step)
    }

    fn is(&self, Step(step): Step, name: Name) {
        let mut place = self.names[Self::place(step)].lock().unwrap_or_else(PoisonError::into_inner);
        if place.0 == step {
            place.1 = name;
        }
    }

    /// The steps begun and not finished, the oldest first, and the last one that was finished.
    fn left(&self) -> (Vec<(u32, String)>, Option<(u32, String)>) {
        let (mut open, mut done) = (Vec::new(), None::<(u32, String)>);
        for (i, name) in self.names.iter().enumerate() {
            let name = name.lock().unwrap_or_else(PoisonError::into_inner);
            // SAFETY: a place inside our memory.
            let [came, through] = unsafe { self.at.add(i).read_volatile() };
            // (Another step has the place by now, whose list did not run.)
            if name.0 == 0 || came != name.0 {
                continue;
            }
            if through != came {
                open.push((came, name.1.to_string()));
            } else if done.as_ref().is_none_or(|d| d.0 < came) {
                done = Some((came, name.1.to_string()));
            }
        }
        open.sort_unstable();
        (open, done)
    }

    fn says(&self) -> String {
        let (open, done) = self.left();
        let done = done.map_or_else(String::new, |(n, name)| format!(" (the last step it finished: {n} \"{name}\")"));
        if open.is_empty() {
            // (The libraries' own lists have no marks.)
            return format!("; by the card's marks it was at nothing of ours{done}");
        }
        let since = self.look().as_secs_f32();
        let steps: Vec<_> = open.iter().take(TOLD).map(|(n, name)| format!("{n} \"{name}\"")).collect();
        let more = if open.len() > TOLD { format!(" and {} more", open.len() - TOLD) } else { String::new() };
        format!("; by the card's marks it had begun and not finished: {}{more}{done}; it finished nothing for the last {since:.2} s", steps.join(", "))
    }
}

static TRAIL: OnceLock<Trail> = OnceLock::new();

/// Before the first list. (What cannot be had is left out: the game goes on without marks.)
pub(super) fn start(device: &ID3D12Device) {
    if std::env::var("DARNER_CARD_MARKS").is_ok_and(|v| v.trim() == "0") {
        tracing::info!("PC renderer: the card leaves no marks of what it is at (DARNER_CARD_MARKS=0)");
        return;
    }
    if !able(device) {
        tracing::info!("PC renderer: the card leaves no marks of what it is at: it cannot write them");
        return;
    }
    match Trail::new(device) {
        Ok(trail) => {
            _ = TRAIL.set(trail);
            // (Without the thread the marks are there all the same.)
            _ = std::thread::Builder::new().name("card marks".into()).spawn(looks);
        }
        Err(why) => tracing::info!("PC renderer: the card leaves no marks of what it is at: {why}"),
    }
}

/// What the player had on lately.
static MOMENT: Mutex<String> = Mutex::new(String::new());

fn looks() {
    let began = Instant::now();
    for n in 0u32.. {
        if let Some(trail) = TRAIL.get() {
            trail.look();
        }
        if n.is_multiple_of(NOTED) {
            // (Asked for outside of the lock: whoever writes the report never waits for the menu's.)
            let now = Moment::now(began).to_string();
            *MOMENT.lock().unwrap_or_else(PoisonError::into_inner) = now;
        }
        std::thread::sleep(LOOK);
    }
}

/// What counts for a card that is lost, in one line, so that the reports of many players can be held against each other.
struct Moment {
    minutes: u64,
    upscaler: &'static str,
    rays: bool,
    neural: Option<String>,
    generated: u32,
    /// What the game has of the card's memory and what Windows gives it, in bytes.
    memory: Option<[u64; 2]>,
}

impl Moment {
    fn now(began: Instant) -> Self {
        Self {
            minutes: began.elapsed().as_secs() / 60,
            upscaler: super::upscaler::name_now(),
            rays: super::rr::on(),
            neural: super::neural::on_now(),
            generated: super::generate::count_now(),
            memory: super::figures::memory().map(|[own, _]| own),
        }
    }
}

impl std::fmt::Display for Moment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { minutes, upscaler, rays, neural, generated, memory } = self;
        write!(f, "{minutes} min after the start; upscaler {upscaler}, Ray Reconstruction {}, DLSS 5 {}", if *rays { "on" } else { "off" }, neural.as_deref().unwrap_or("off"))?;
        match generated {
            0 => write!(f, ", no frame generation")?,
            n => write!(f, ", frame generation {}x", n + 1)?,
        }
        match memory {
            Some([used, given]) => write!(f, ", {} of {} MiB of the card's memory", used >> 20, given >> 20),
            None => write!(f, ", the card's memory not known"),
        }
    }
}

/// Lists for graphics and for computing alike can have the card write numbers.
fn able(device: &ID3D12Device) -> bool {
    let mut has = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
    // SAFETY: the structure this question fills.
    let asked = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS3, (&raw mut has).cast(), size_of_val(&has) as u32) };
    let both = D3D12_COMMAND_LIST_SUPPORT_FLAG_DIRECT | D3D12_COMMAND_LIST_SUPPORT_FLAG_COMPUTE;
    asked.is_ok() && has.WriteBufferImmediateSupportFlags & both == both
}

/// What comes next in the list is this. (`None`: there are no marks.)
pub(super) fn begins(list: &ID3D12GraphicsCommandList7, name: impl Into<Name>) -> Option<Step> {
    TRAIL.get().map(|trail| trail.begins(list, name.into()))
}

/// It has another name by now.
pub(super) fn is(step: Option<Step>, name: impl FnOnce() -> Name) {
    if let Some((trail, step)) = TRAIL.get().zip(step) {
        trail.is(step, name());
    }
}

/// All of it is recorded.
pub(super) fn ends(list: &ID3D12GraphicsCommandList7, step: Option<Step>) {
    if let Some((trail, Step(step))) = TRAIL.get().zip(step) {
        trail.write(list, step, true);
    }
}

/// For the report of a card that is lost.
pub(super) fn says() -> String {
    let Some(marks) = TRAIL.get().map(Trail::says) else { return String::new() };
    let moment = MOMENT.lock().unwrap_or_else(PoisonError::into_inner);
    if moment.is_empty() { marks } else { format!("{marks}; it was {moment}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_begun_and_not_finished_is_told() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        assert!(able(&gpu.device));
        let all = Trail::new(&gpu.device).unwrap();
        assert_eq!(all.says(), "; by the card's marks it was at nothing of ours");
        gpu.run(|l| {
            let [list, inside] = ["a list", "a step of it"].map(|name| all.begins(l, name.into()));
            all.write(l, inside.0, true);
            all.is(list, "a list with a name".into());
            all.write(l, list.0, true);
        });
        assert_eq!(all.says(), "; by the card's marks it was at nothing of ours (the last step it finished: 2 \"a step of it\")");
        // One the card never came to the end of, and one of a list that is not sent.
        gpu.run(|l| _ = all.begins(l, "the one it hangs in".into()));
        *all.names[Trail::place(4)].lock().unwrap() = (4, "never sent".into());
        let says = all.says();
        assert!(says.starts_with("; by the card's marks it had begun and not finished: 3 \"the one it hangs in\" (the last step it finished: 2 \"a step of it\"); it finished nothing for the last "), "{says}");
        assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
    }

    /// A card that gets on is told from one that stands.
    #[test]
    fn it_is_known_how_long_the_card_finished_nothing() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        let all = Trail::new(&gpu.device).unwrap();
        let pause = Duration::from_millis(60);
        std::thread::sleep(pause);
        assert!(all.look() >= pause, "nothing was finished yet");
        gpu.run(|l| {
            let step = all.begins(l, "a step".into());
            all.write(l, step.0, true);
        });
        assert!(all.look() < pause, "one was just now");
        // (One that is only begun is no headway.)
        gpu.run(|l| _ = all.begins(l, "a step".into()));
        std::thread::sleep(pause);
        assert!(all.look() >= pause);
    }

    #[test]
    fn what_the_player_had_on_is_one_line() {
        let mut now = Moment { minutes: 63, upscaler: "DLSS", rays: true, neural: Some("on, 2 passes, by NGX".into()), generated: 1, memory: Some([8 << 30, 10 << 30]) };
        assert_eq!(now.to_string(), "63 min after the start; upscaler DLSS, Ray Reconstruction on, DLSS 5 on, 2 passes, by NGX, frame generation 2x, 8192 of 10240 MiB of the card's memory");
        (now.rays, now.neural, now.generated, now.memory) = (false, None, 0, None);
        assert_eq!(now.to_string(), "63 min after the start; upscaler DLSS, Ray Reconstruction off, DLSS 5 off, no frame generation, the card's memory not known");
    }

    #[test]
    fn a_place_that_is_used_again_is_the_new_steps() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        let all = Trail::new(&gpu.device).unwrap();
        gpu.run(|l| _ = all.begins(l, "old".into()));
        all.last.store(PLACES as u32, Relaxed);
        let mut new = None;
        gpu.run(|l| new = Some(all.begins(l, "new".into())));
        let new = new.unwrap();
        assert_eq!(Trail::place(new.0), Trail::place(1));
        all.is(Step(1), "too late".into());
        assert_eq!(all.left(), (vec![(new.0, "new".into())], None));
        gpu.run(|l| all.write(l, new.0, true));
        assert_eq!(all.left(), (Vec::new(), Some((new.0, "new".into()))));
    }

    #[test]
    fn many_open_steps_are_told_in_part() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        let all = Trail::new(&gpu.device).unwrap();
        gpu.run(|l| (0..TOLD + 3).for_each(|n| _ = all.begins(l, format!("step {n}").into())));
        let says = all.says();
        assert!(says.contains("finished: 1 \"step 0\", 2 \"step 1\"") && says.contains(" and 3 more; "), "{says}");
    }

    /// The memory is this process's own, so what the card wrote is still there when the device is gone. (In a program of its own: all of a program's
    /// devices on a card are one, and the other tests would wait for theirs for ever.)
    #[test]
    fn the_marks_outlive_the_device() {
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "render::trail::tests::a_device_is_lost_here", "--ignored", "--nocapture"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
    }

    #[test]
    #[ignore = "takes the device from every test beside it: the_marks_outlive_the_device runs it"]
    fn a_device_is_lost_here() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        let all = Trail::new(&gpu.device).unwrap();
        gpu.run(|l| _ = all.begins(l, "the last thing".into()));
        // SAFETY: the test's own device, which is gone from here on, as after a loss.
        unsafe { gpu.device.cast::<ID3D12Device5>().unwrap().RemoveDevice() };
        // SAFETY: a plain query.
        assert!(unsafe { gpu.device.GetDeviceRemovedReason() }.is_err());
        let says = all.says();
        assert!(says.starts_with("; by the card's marks it had begun and not finished: 1 \"the last thing\"; "), "{says}");
    }

    #[test]
    #[ignore = "a measurement"]
    fn what_the_marks_cost() {
        let Some(gpu) = super::super::testgpu::Gpu::get() else { return };
        let all = Trail::new(&gpu.device).unwrap();
        let time = |records: &dyn Fn(&ID3D12GraphicsCommandList7)| {
            let took = |_| {
                let began = std::time::Instant::now();
                gpu.run(|l| records(l));
                began.elapsed()
            };
            (0..7).map(took).min().unwrap()
        };
        let nothing = time(&|_| {});
        let marks = time(&|l| {
            for _ in 0..4000 {
                let step = all.begins(l, "a step".into());
                all.write(l, step.0, true);
            }
        });
        println!("  4000 steps with both marks: {:.2} ms to record and run", (marks - nothing).as_secs_f64() * 1000.0);
    }
}
