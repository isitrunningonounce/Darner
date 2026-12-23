//! Pipelines the title creates only in play and draws with at once, made
//! before it asks (`DARNER_BLEND_TWINS=1`; off until a run has made them all
//! once: most were never made on the PC this was written on).
//!
//! The title makes some see-through materials twice: before its world blended
//! by their alpha, and in play, when it first needs it, the same shaders and
//! state blended by the pixel shader's second colour. That draw then waited for
//! the whole making, 0.3 to 4 s. The second one's state follows from the first
//! one's (`GraphicsState::blend_twin`), so its key does too, and the title's
//! creation finds the one made here ([`shared`]).
//!
//! - Only where the pixel shader writes a second colour ([`writes_second_target`]).
//! - By one worker of its own below normal priority, once the title is past its
//!   loading screen, while nothing else is queued, made or waited for. It is not
//!   counted in `super::WAITING`, so no loading screen waits for it, and it rests
//!   as long as it works. A draw that needs the one being made raises its maker.
//! - Kept once made, at most [`MOST`]. None on a PC with little memory
//!   ([`ram_enough`]) or few processors; it waits while there is no room for a
//!   compile of its own and one of the title's ([`room`]), and stops with the
//!   keeping of drawn pipelines (`super::refresh_drawn_commit_guard`).
//! - A compile takes long the first time only: later runs load the blobs.

use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, Once, OnceLock};
use std::time::{Duration, Instant};

use super::super::blobs::{self, Blob};
use super::super::{Shader, created, manifest, skipped_shader};
use super::early::{Claim, Taken, fits, take};
use super::{
    BOOSTED, DRAWN_COMMIT_LOW, GraphicsState, HEARTBEAT, HERE_NOW, IN_WAIT, Making, PRIORITY_LOCKS,
    Pending, SystemCommit, after_made, early, keep_drawn_pipelines_enabled, left_out,
    register_worker, render_phases_ready, rest, set_own_priority, set_own_thread_priority, shared,
    shipped, total_ram_gib, waiting_for_play, worker_id, worker_stack,
};
use crate::memguard::Verdict;

/// The most twins in a run (the title's set has 345).
const MOST: usize = 512;
/// The least memory (24 GB, which reports a little less).
const RAM_GIB: u64 = 23;
/// The next look while something else is made, and with nothing to make or no room.
const YIELD: Duration = Duration::from_millis(200);
const HELD: Duration = Duration::from_secs(2);
/// The rest after each: as long as it took, within these.
const REST: [Duration; 2] = [Duration::from_millis(50), Duration::from_secs(5)];
/// How often the log line may come.
const TELL: Duration = Duration::from_secs(60);

/// The worker's index: before [`shipped`]'s, past any of the pool's.
const WORKER: usize = shipped::FIRST_WORKER - 1;
const _: () = assert!(WORKER >= 32);

/// `Pending::twin`: made up here and not in the table yet, queued here, and
/// created by the title too. 0 for all others.
const NEW: u8 = 1;
const QUEUED_HERE: u8 = 2;
const FOUND: u8 = 3;

/// Those not made yet, and how many there were.
struct Queued {
    next: VecDeque<Arc<Pending>>,
    all: usize,
}

static QUEUED: Mutex<Queued> = Mutex::new(Queued { next: VecDeque::new(), all: 0 });

/// (Never held while another lock is taken.)
fn queued() -> MutexGuard<'static, Queued> {
    QUEUED.lock().unwrap_or_else(|e| e.into_inner())
}

/// The value of `DARNER_BLEND_TWINS`: on only for 1.
fn parse_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

/// Whether a PC with `ram_gib` of memory makes twins; not if it is not known.
fn ram_enough(ram_gib: Option<u64>) -> bool {
    ram_gib.is_some_and(|gb| gb >= RAM_GIB)
}

/// Whether twins are made in this run.
fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let asked = parse_on(std::env::var("DARNER_BLEND_TWINS").ok().as_deref());
        let logical = std::thread::available_parallelism().map_or(1, |n| n.get());
        let ram_gib = total_ram_gib();
        // As for `early`: not where drawn pipelines are not kept or their blobs
        // are not, nor where a draw does not wait in full for one made here.
        let on = asked
            && ram_enough(ram_gib)
            && rest::workers_for(logical, ram_gib) != 0
            && keep_drawn_pipelines_enabled()
            && blobs::entries_dir().is_some()
            && HEARTBEAT.load(Ordering::Relaxed) != 0;
        tracing::info!(on, asked, logical, ram_gib, "blend twins (DARNER_BLEND_TWINS)");
        on
    })
}

/// Whether the pixel shader in `container` writes a second colour, by its
/// output signature.
fn writes_second_target(container: &[u8]) -> bool {
    use darner_shader::dxbc::{Container, FourCC};
    /// The system value of a colour output.
    const TARGET: u32 = 64;
    let Ok(container) = Container::parse(container) else { return false };
    let Some(part) = container.part(FourCC::OSG1) else { return false };
    let word = |at: usize| {
        let bytes = part.data.get(at..at + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    // 32 bytes each from byte 8 on: the index of the name at 8, the system value at 12.
    let outputs = word(0).unwrap_or(0).min(32) as usize;
    (0..outputs).any(|n| word(8 + 32 * n + 8) == Some(1) && word(8 + 32 * n + 12) == Some(TARGET))
}

/// The twin of the title's pipeline of `shaders` and `graphics`, if it has one.
fn twin_of(shaders: &[Arc<Shader>], graphics: Option<&GraphicsState>) -> Option<Pending> {
    let twin = graphics?.blend_twin()?;
    let second = shaders.iter().any(|s| s.stage == "pixel" && writes_second_target(&s.container));
    second.then(|| Pending::new(shaders.to_vec(), Some(Arc::new(twin))))
}

/// The title created `p`: noted if it is a twin, and its own twin is queued
/// here if it has one that the title has not created.
pub(super) fn created(p: &Arc<Pending>) {
    if p.twin.load(Ordering::Relaxed) != 0 {
        p.twin.store(FOUND, Ordering::Relaxed);
        return;
    }
    let Some(twin) = twin_of(&p.shaders, p.graphics.as_deref()) else { return };
    if !on() || queued().all >= MOST {
        return;
    }
    twin.twin.store(NEW, Ordering::Relaxed);
    let twin = shared(twin);
    // (Not one the title created itself, nor one queued here before.)
    if twin.twin.compare_exchange(NEW, QUEUED_HERE, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    {
        let mut queued = queued();
        queued.all += 1;
        queued.next.push_back(twin);
    }
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        // Not named as the pool's are, as `early`'s are not (`early::builder`).
        let mut builder = std::thread::Builder::new().name("darner-blend-twins".into());
        if let Some(stack) = worker_stack() {
            builder = builder.stack_size(stack);
        }
        if let Err(e) = builder.spawn(work) {
            tracing::warn!(error = %e, "blend twins: no thread to make them");
        }
    });
}

/// Whether another pipeline is queued, being made or waited for, or F1's
/// benchmark runs.
fn busy() -> bool {
    waiting_for_play() != 0
        || [&IN_WAIT, &HERE_NOW].iter().any(|n| n.load(Ordering::Relaxed) != 0)
        || early::making_now() != 0
        || crate::route::benchmark_runs()
}

/// Whether there is memory for one more: for a compile as much as `rest` asks,
/// with room for one of the title's beside it; less for one with its blob on disk.
fn room(from_blob: bool) -> bool {
    if crate::cardmem::pressed() || crate::cardmem::pressure_figures().1 == 0 {
        return false;
    }
    let expected = crate::compilemem::expected_now();
    let (figures, floors) = (crate::memguard::figures_now(), crate::memguard::floors());
    let verdict = if !from_blob {
        crate::memguard::decide(rest::room_for(expected, 0), figures, floors)
    } else if fits(expected, figures, floors) {
        Verdict::Allow
    } else {
        Verdict::Commit
    };
    rest::has_room(SystemCommit::sample().map(|c| c.headroom()), verdict)
}

/// What the worker made, and what the log last said of it.
struct Made {
    twins: Vec<Arc<Pending>>,
    from_blob: usize,
    making: Duration,
    said: [usize; 3],
    said_at: Instant,
}

impl Made {
    /// Says how many were made, how many of them the title created too and how
    /// many were drawn with: every [`TELL`] at most, if that changed.
    fn tell(&mut self) {
        if self.said_at.elapsed() < TELL {
            return;
        }
        let found = self.twins.iter().filter(|p| p.twin.load(Ordering::Relaxed) == FOUND).count();
        let drawn = self.twins.iter().filter(|p| p.asked.load(Ordering::Relaxed) != u64::MAX).count();
        let now = [self.twins.len(), found, drawn];
        if now == self.said {
            return;
        }
        (self.said, self.said_at) = (now, Instant::now());
        let left = queued().next.len();
        tracing::info!(
            made = now[0],
            found,
            drawn,
            from_blob = self.from_blob,
            left,
            making_s = format_args!("{:.1}", self.making.as_secs_f64()),
            "blend twins: made, found by the title, drawn"
        );
    }
}

/// The worker: makes the twins one after another for the whole run.
fn work() {
    register_worker(WORKER);
    let (lock, mark) = (&PRIORITY_LOCKS[WORKER], &BOOSTED[WORKER]);
    let mut raised = None;
    // Those that ended a preload's process.
    let bad = blobs::dir().map(|dir| created::bad_keys(dir)).unwrap_or_default();
    let mut made = Made {
        twins: Vec::new(),
        from_blob: 0,
        making: Duration::ZERO,
        said: [0; 3],
        said_at: Instant::now(),
    };
    loop {
        raised = set_own_priority(lock, mark, raised, false, |normal| {
            set_own_thread_priority(normal);
        });
        made.tell();
        if DRAWN_COMMIT_LOW.load(Ordering::Relaxed) {
            queued().next.clear();
        }
        if !render_phases_ready() || busy() {
            std::thread::sleep(YIELD);
            continue;
        }
        let next = queued().next.pop_front();
        let Some(p) = next else {
            std::thread::sleep(HELD);
            continue;
        };
        // (Created by the title meanwhile: made as any other of its own.)
        if p.twin.load(Ordering::Relaxed) == FOUND
            || bad.contains(p.key())
            || skipped_shader(&p.shaders).is_some()
            || left_out(&p.shaders).is_some()
        {
            continue;
        }
        if !room(manifest::expected(p.key()).is_some_and(|name| blobs::on_disk(&name))) {
            queued().next.push_front(p);
            std::thread::sleep(HELD);
            continue;
        }
        if take(&p, WORKER) != Taken::Yes {
            continue;
        }
        let began = Instant::now();
        {
            // As in `early`: the claim is dropped first, it looks at the maker.
            let _making = Making::new(&p.maker, worker_id(WORKER));
            let _claim = Claim::new(&p, worker_id(WORKER));
            p.shipped.store(true, Ordering::Relaxed);
            p.make();
        }
        raised = after_made(lock, mark, raised);
        let took = began.elapsed();
        made.making += took;
        if p.made.get().is_some_and(Option::is_some) {
            made.from_blob += usize::from(p.blob.get() == Some(&Blob::Found));
            made.twins.push(p);
        } else if p.retry_waits() && p.asked.load(Ordering::Relaxed) == u64::MAX {
            // Put off for memory with nothing asking: its first draw makes it
            // at once, as if it had never been tried.
            p.retry_at.store(0, Ordering::Relaxed);
        }
        std::thread::sleep(took.clamp(REST[0], REST[1]));
    }
}

#[cfg(test)]
mod tests {
    use super::super::key_of;
    use super::*;

    /// One blend of a target, as the title's words: on, logic, the colour's
    /// source, target and operation, the alpha's, the logic operation, the mask.
    type Target = [i32; 10];
    const BY_ALPHA: Target = [1, 0, 5, 6, 1, 5, 6, 1, 4, 15];
    const BY_SECOND: Target = [1, 0, 2, 16, 1, 2, 18, 1, 4, 15];
    const OPAQUE: Target = [0, 0, 2, 1, 1, 2, 1, 1, 4, 15];
    const UNUSED: Target = [0, 0, 2, 1, 1, 2, 1, 1, 4, 0];

    /// The subobjects of a creation, by type.
    type Stream = Vec<(u32, Vec<i32>)>;

    fn blend(independent: i32, first: Target, others: Target) -> Vec<i32> {
        let mut words = vec![0, independent];
        words.extend(first);
        words.extend([others; 7].concat());
        words
    }

    /// The creation before the world, as the title passes it.
    fn before() -> Stream {
        vec![
            (8, blend(0, BY_ALPHA, OPAQUE)),
            (9, vec![-1]),
            (10, vec![3, 3, 1, 0, 0, 0, 1, 0, 0, 0, 0]),
            (14, vec![3]),
            (15, vec![10, 0, 0, 0, 0, 0, 0, 0, 1]),
            (16, vec![20]),
            (17, vec![1, 0]),
            (21, vec![1, 0, 7, 0, 0xff, 1, 1, 1, 8, 1, 1, 1, 8, 0]),
        ]
    }

    /// `stream` with the subobject `kind` as `words`.
    fn with(mut stream: Stream, kind: u32, words: Vec<i32>) -> Stream {
        stream.iter_mut().find(|(k, _)| *k == kind).unwrap().1 = words;
        stream
    }

    /// The creation in play.
    fn later() -> Stream {
        with(before(), 8, blend(1, BY_SECOND, UNUSED))
    }

    fn state(stream: &Stream) -> GraphicsState {
        let mut state = GraphicsState::default();
        for (kind, words) in stream {
            let subobject: Vec<i32> = std::iter::once(0).chain(words.iter().copied()).collect();
            // SAFETY: a whole subobject: its type's word, then its data.
            assert!(unsafe { state.read(*kind, subobject.as_ptr().cast()) }, "{kind}");
        }
        state
    }

    /// A container whose output signature has colours of these indices.
    fn container(targets: &[u32]) -> Vec<u8> {
        let mut signature = vec![targets.len() as u32, 8];
        for &index in targets {
            signature.extend([0, 0, index, 64, 3, index, 15, 0]);
        }
        let signature: Vec<u8> = signature.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut out = b"DXBC".to_vec();
        out.extend([0u8; 16]);
        for word in [1, 36 + 8 + signature.len() as u32, 1, 36] {
            out.extend(word.to_le_bytes());
        }
        out.extend(b"OSG1");
        out.extend((signature.len() as u32).to_le_bytes());
        out.extend(signature);
        out
    }

    fn shader(stage: &'static str, hash: &str, container: Vec<u8>) -> Arc<Shader> {
        Arc::new(Shader {
            stage,
            hash: hash.to_owned(),
            container,
            translated: OnceLock::new(),
            quad: OnceLock::new(),
            plain: Default::default(),
            lighting: Default::default(),
            image_writes: OnceLock::new(),
        })
    }

    fn shaders(targets: &[u32]) -> Vec<Arc<Shader>> {
        vec![
            shader("mesh", "1111111111111111", Vec::new()),
            shader("pixel", "2222222222222222", container(targets)),
        ]
    }

    #[test]
    fn on_unless_an_off_word_and_only_with_memory() {
        assert!(parse_on(Some("1")) && parse_on(Some(" 1 ")));
        for off in [None, Some(""), Some("0"), Some("off")] {
            assert!(!parse_on(off), "{off:?}");
        }
        assert!(ram_enough(Some(63)) && ram_enough(Some(23)));
        assert!(!ram_enough(Some(22)) && !ram_enough(Some(15)) && !ram_enough(None));
    }

    /// The key of the title's own creation in play, worked out apart from this
    /// code: another key would be a pipeline nobody draws with.
    #[test]
    fn a_twin_has_the_state_and_the_key_of_the_later_creation() {
        let shaders = shaders(&[0, 1]);
        let later = state(&later());
        let twin = twin_of(&shaders, Some(&state(&before()))).unwrap();
        assert_eq!(twin.graphics.as_ref().unwrap().describe(), later.describe());
        let key = key_of(shaders.iter().map(|s| (s.stage, s.hash.as_str())), Some(&later));
        assert_eq!(twin.key(), key);
        assert_eq!(key, "614b6582506dcaadb14662401e1c23ab");
        // It has none itself.
        assert!(later.blend_twin().is_none());
    }

    /// The rest of the state is the first one's, whatever it is.
    #[test]
    fn a_twin_keeps_culling_and_the_depth_test() {
        let own = |stream| {
            let stream = with(stream, 10, vec![3, 1, 1, 0, 0, 0, 1, 0, 0, 0, 0]);
            with(stream, 21, vec![1, 0, 3, 0, 0xff, 1, 1, 1, 8, 1, 1, 1, 8, 1])
        };
        let twin = state(&own(before())).blend_twin().unwrap();
        assert_eq!(twin.describe(), state(&own(later())).describe());
    }

    #[test]
    fn other_states_have_no_twin() {
        let target = |format, count| vec![format, 0, 0, 0, 0, 0, 0, 0, count];
        let depth = |on, write, stencil| vec![on, write, 7, stencil, 0xff, 1, 1, 1, 8, 1, 1, 1, 8, 0];
        let mut half = BY_ALPHA;
        half[9] = 7;
        let mut added = BY_ALPHA;
        added[3] = 2;
        for (what, kind, words) in [
            ("opaque", 8, blend(0, OPAQUE, OPAQUE)),
            ("added", 8, blend(0, added, OPAQUE)),
            ("not all channels", 8, blend(0, half, OPAQUE)),
            ("a blend for each target", 8, blend(1, BY_ALPHA, OPAQUE)),
            ("another target", 15, target(26, 1)),
            ("two targets", 15, target(10, 2)),
            ("another depth format", 16, vec![40]),
            ("no depth test", 21, depth(0, 0, 0)),
            ("depth written", 21, depth(1, 1, 0)),
            ("stencil", 21, depth(1, 0, 1)),
        ] {
            assert!(state(&with(before(), kind, words)).blend_twin().is_none(), "{what}");
        }
    }

    #[test]
    fn a_shader_without_a_second_colour_has_no_twin() {
        let first = state(&before());
        assert!(twin_of(&shaders(&[0, 1]), Some(&first)).is_some());
        assert!(twin_of(&shaders(&[0]), Some(&first)).is_none());
        assert!(twin_of(&shaders(&[0, 1])[..1], Some(&first)).is_none(), "no pixel shader");
        assert!(twin_of(&shaders(&[0, 1]), None).is_none());
        assert!(!writes_second_target(b"DXBC"), "torn");
    }
}
