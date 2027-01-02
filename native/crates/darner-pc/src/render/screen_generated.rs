//! The window with generated pictures between the engine's ([`generate`]). A part of [`super`]: it shares the window's lock.
//!
//! The pictures are made of the engine's without the interface, which is copied beside it (the engine draws into its own again before the last of
//! a frame's pictures is shown) and laid over each. A thread of ours shows them, the engine's own last, at even steps from when the card has made them.
//! Each is drawn into the window's buffer as soon as the one before is shown, and only handed over when its time comes: the card does not leave a long
//! piece of work for a picture, and one that is drawn when it is to be seen comes late by what is left of that.
//! The signs in the interface that go with the world are on their way in the generated ones ([`super::markers`]).
//! A frame that has nothing to be made of (a menu, a film, a load), or nothing before it, is shown as if there were none of this.
use std::sync::{Condvar, Weak};
use std::time::Duration;

use super::super::dlssg::{self, For};
use super::super::even::Even;
use super::super::fsr::generated as fsrg;
use super::super::generate::{self, Generator, Lie, Next, One, View};
use super::super::passes::Pass;
use super::super::steps::Steps;
use super::super::warp;
use super::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};

/// Failures one after the other until it is left alone.
const ENOUGH: u32 = 8;
/// Windows wakes a thread somewhat late: the end of a wait is not slept.
const AWAKE: Duration = Duration::from_micros(1200);
/// Of the queue beside the engine's.
const PRIORITY: D3D12_COMMAND_QUEUE_PRIORITY = D3D12_COMMAND_QUEUE_PRIORITY_HIGH;

/// Ours for a frame, at home between lists.
struct Pictures {
    real: ID3D12Resource,
    generated: Vec<ID3D12Resource>,
    over: Option<ID3D12Resource>,
    /// What the signs in that move by in each of the generated.
    moves: Vec<ID3D12Resource>,
    of: ([u32; 2], DXGI_FORMAT, u32, Option<([u32; 2], DXGI_FORMAT)>),
    /// Whether there is room for `moves`.
    signs: bool,
}

/// What a generator is made for: who it is, and marks of FSR's own.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Made {
    by: Generator,
    of: For,
    marks: u32,
}

enum Library {
    Dlss(dlssg::Feature),
    Fsr(fsrg::Generation),
}

/// A generator. It goes when the last list that used it has run: each keeps it until then.
struct Feature {
    library: Library,
    of: Made,
}

impl Feature {
    /// `list` is open.
    fn new(device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, of: Made) -> Result<Feature, String> {
        let library = match of.by {
            Generator::Dlss => Library::Dlss(dlssg::Feature::new(list, of.of)?),
            Generator::Fsr => Library::Fsr(fsrg::Generation::new(device, of.of, of.marks)?),
            Generator::Xess => return Err("XeSS makes them at the present".into()),
        };
        Ok(Feature { library, of })
    }
}

/// A queue for DLSS to make its pictures on, so that the card draws the engine's next frame meanwhile: on the engine's own queue all of that waited for them,
/// 2 ms of each frame at 4K (RTX 5070 Ti), with much of the card at rest. The pictures are the same to the last bit
/// (`a_compute_queue_makes_the_same_generated_pictures`).
///
/// What the pictures are made of is written on the engine's queue: once a frame, and only when the pictures of the frame before are made.
pub(super) struct Beside {
    queue: ID3D12CommandQueue,
    air: Air,
    /// A frame's depth and movements for these lists alone: the engine's lists write the next frame's into those they were copied to first.
    copies: Option<Arc<generate::Copies>>,
}

impl Beside {
    fn new(device: &ID3D12Device) -> Result<Beside, String> {
        const KIND: D3D12_COMMAND_LIST_TYPE = D3D12_COMMAND_LIST_TYPE_COMPUTE;
        let desc = D3D12_COMMAND_QUEUE_DESC { Type: KIND, Priority: PRIORITY.0, ..Default::default() };
        // SAFETY: a plain creation.
        let queue = unsafe { device.CreateCommandQueue(&desc) }.map_err(err("a queue for generated pictures"))?;
        Ok(Beside { queue, air: Air::of(device, KIND)?, copies: None })
    }

    pub(super) fn made(&self) -> &Air {
        &self.air
    }

    /// A list that does nothing until the card has come to `gate`: pictures that take their time. (Who has the queue keeps it: one that goes waits by itself.)
    #[cfg(test)]
    pub(super) fn held_up(&mut self, device: &ID3D12Device, gate: &ID3D12Fence) -> ID3D12CommandQueue {
        // SAFETY: a fence of the test's, which lives longer.
        unsafe { self.queue.Wait(gate, 1) }.unwrap();
        let i = self.air.open(device).unwrap();
        self.air.fly(i, &self.queue).unwrap();
        self.queue.clone()
    }

    /// Until the card is through with all of it.
    pub(super) fn settle(&mut self) -> Result<(), String> {
        self.air.settle(&self.queue)
    }

    /// Copies like `of` for these lists.
    fn copies(&mut self, device: &ID3D12Device, of: &generate::Copies) -> Result<Arc<generate::Copies>, String> {
        if let Some(copies) = self.copies.as_ref().filter(|c| c.of == of.of) {
            return Ok(copies.clone());
        }
        // (Lists that still use the others have them.)
        Ok(self.copies.insert(Arc::new(of.another(device)?)).clone())
    }
}

// The two extra textures stay on the generating queue. The front queue
// only sees the usual pictures. A list retains the pass and both textures
// until its own fence completes, including across a resize or a switch.
struct Rails {
    of: Made,
    pass: Mutex<Pass>,
    previous: ID3D12Resource,
    between: ID3D12Resource,
}

impl Rails {
    fn new(device: &ID3D12Device, of: Made) -> Result<Self, String> {
        let code = include_bytes!(concat!(env!("OUT_DIR"), "/fg/rails.dxil"));
        let pass = Mutex::new(Pass::new(device, code, 4, 4, 1)?);
        let texture = |flags| generate::texture(device, &generate::plain(of.of.size, of.of.format, flags));
        let previous = texture(D3D12_RESOURCE_FLAG_NONE)?;
        let between = texture(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)?;
        Ok(Self { of, pass, previous, between })
    }

    /// # Safety
    /// Open list, all resources at home and kept through its fence.
    unsafe fn record(&self, device: &ID3D12Device, list: &ID3D12GraphicsCommandList7, pictures: &Pictures, vectors: &ID3D12Resource, first: bool) {
        let For { size: [w, h], render: [x, y], format } = self.of.of;
        // SAFETY: the caller keeps the frame, its inputs and this pass.
        unsafe {
            if !first {
                let output = &pictures.generated[0];
                let sources = [&self.previous, &pictures.real, &self.between, vectors];
                let views = [Some((&self.previous, format)), Some((&pictures.real, format)), Some((&self.between, format)), Some((vectors, DXGI_FORMAT_R16G16_FLOAT))];
                generate::turn(list, &sources, Lie::Home, Lie::Read);
                generate::turn(list, &[output], Lie::Home, Lie::Written);
                lock(&self.pass).run(device, list, &[w, h, x, y], &views, &[(output, format)], [w.div_ceil(8), h.div_ceil(8)]);
                generate::turn(list, &[output], Lie::Written, Lie::Home);
                generate::turn(list, &sources, Lie::Read, Lie::Home);
            }
            generate::turn(list, &[&self.previous], Lie::Home, Lie::CopiedInto);
            copy(list, &pictures.real, &self.previous);
            generate::turn(list, &[&self.previous], Lie::CopiedInto, Lie::Home);
        }
    }
}

/// What it takes to show a frame's pictures.
struct Frame {
    pictures: Arc<Pictures>,
    /// The signal behind the list that makes them ([`State::maker`]).
    made: u64,
    canvas: Canvas,
    bright: bool,
    over_bright: bool,
    /// Whether [`Pictures::moves`] is said.
    moves: bool,
    /// The engine's bars in this frame ([`canvas::bars`]).
    bars: f32,
    panes: Vec<Arc<Pane>>,
}

#[derive(Default)]
pub(super) struct Generated {
    each: u32,
    by: Option<Generator>,
    told: Option<(u32, Generator, Result<u32, String>)>,
    /// Those of the frames that wait, and those free for the next.
    pictures: Vec<Arc<Pictures>>,
    feature: Option<Arc<Feature>>,
    refused: Option<Made>,
    failures: u32,
    /// It failed on a queue of its own ([`Beside`]): it is made on the engine's.
    not_beside: bool,
    /// When the engine showed the frame before.
    shown: Option<Instant>,
    /// The camera of the frame before, if pictures can be made between it and the next.
    earlier: Option<View>,
    pace: generate::Pace<Arc<Frame>>,
    /// What the window's next buffer has already, and the signal behind the list that draws it.
    drawn: Option<(Arc<Frame>, One, u64)>,
    wake: Arc<Condvar>,
    paced: bool,
    made: u64,
    /// The signs in the interface that go with the world.
    markers: super::markers::Markers,
    /// Why they are left alone, as it was said last.
    signs: Option<Option<&'static str>>,
    /// The times of what is shown; none inside: they are not to be had.
    even: Option<Option<Even>>,
    /// How far what is seen moves from each picture to the next.
    steps: Steps,
    rails: Option<Arc<Rails>>,
    rails_refused: Option<Made>,
    /// The picture as neural rendering made it, of a frame that came to nothing here afterwards: it is shown as it is, and that works on it once.
    pub(super) worked: Option<(ID3D12Resource, DXGI_FORMAT)>,
}

impl Generated {
    pub(super) fn on(&self) -> bool {
        self.each > 0
    }

    /// The window's buffers and their queue are other ones from here on.
    pub(super) fn anew(&mut self) {
        (self.even, self.drawn) = (None, None);
        self.rails = None;
    }

    #[cfg(test)]
    pub(super) fn gaps(&self) -> Vec<f64> {
        self.even.iter().flatten().flat_map(|even| even.gaps().to_vec()).collect()
    }

    #[cfg(test)]
    pub(super) fn waits_longer(&self) -> bool {
        self.pace.later
    }

    #[cfg(test)]
    pub(super) fn late(&self) -> usize {
        self.even.iter().flatten().map(Even::late).sum()
    }

    #[cfg(test)]
    pub(super) fn made(&self) -> u64 {
        self.made
    }
}

/// What the engine shows, for [`State::generates`].
pub(super) struct Engines<'a> {
    pub(super) picture: &'a Arc<Tex>,
    pub(super) bright: bool,
    pub(super) over: Option<&'a (Arc<Tex>, DXGI_FORMAT, bool)>,
    pub(super) size: [u32; 2],
    /// Where it lies in the window.
    pub(super) canvas: Canvas,
    pub(super) format: DXGI_FORMAT,
    pub(super) panes: &'a [Arc<Pane>],
    pub(super) bundle: bool,
}

/// Shows what waits, each at its time, for as long as there is a screen.
fn paces(screen: Weak<Mutex<State>>, wake: Arc<Condvar>) {
    /// How often the card is asked how far it is.
    const ASKS: Duration = Duration::from_micros(500);
    while let Some(screen) = screen.upgrade() {
        let mut s = lock(&screen);
        // SAFETY: a plain query.
        let done = unsafe { s.maker().fence.GetCompletedValue() };
        let now = Instant::now();
        let next = s.generated.pace.next(done, now);
        if !matches!(next, Next::Show(..)) && s.draws_ahead() {
            continue;
        }
        let sleeps = match next {
            Next::Nothing => Duration::from_millis(500),
            Next::Card => ASKS,
            Next::At(at) => {
                let left = at.saturating_duration_since(now);
                if left <= AWAKE {
                    drop(s);
                    while now.elapsed() < left {
                        std::thread::yield_now();
                    }
                    continue;
                }
                if s.generated.pace.makes() { ASKS.min(left - AWAKE) } else { left - AWAKE }
            }
            Next::Show(frame, one) => {
                if let Err(why) = s.put(&frame, one) {
                    // (The engine's own thread hands its frames over to this one, and hears of no failure here.)
                    ends_if_gone(&s.device, &format!("a generated frame: {why}"));
                    note(&mut s.whys, format!("a generated frame: {why}"));
                }
                continue;
            }
        };
        drop(wake.wait_timeout(s, sleeps));
    }
}

/// Records a copy of the first picture of `from`, which is at home, into `to`.
///
/// # Safety
/// An open list; both live until it has run, and `to` is to be copied into.
unsafe fn copy(list: &ID3D12GraphicsCommandList7, from: &ID3D12Resource, to: &ID3D12Resource) {
    let whole = |r: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed pointer nobody releases.
        pResource: unsafe { std::mem::transmute_copy(r) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    // SAFETY: the caller's.
    unsafe { list.CopyTextureRegion(&whole(to), 0, 0, 0, &whole(from), None) };
}

impl State {
    /// The lists that make the pictures: the numbers of the frames that wait are its.
    fn maker(&self) -> &Air {
        self.beside.as_ref().map_or(&self.air, |beside| &beside.air)
    }

    /// Whether the card is still at pictures.
    #[cfg(test)]
    pub(super) fn makes(&self) -> bool {
        // SAFETY: a plain query.
        unsafe { self.maker().fence.GetCompletedValue() < self.maker().n }
    }

    /// DLSS's pictures are made on a queue of their own from two to a frame on, if it takes one. (One to a frame gains nothing by it that could be measured: 39.1
    /// frames a second instead of 39.0, where two gain 4 %.) FSR's are not.
    pub(super) fn has_beside(&mut self, by: Generator, each: u32) -> Result<(), String> {
        // (Not tried under Wine.)
        let wanted = by == Generator::Dlss && each > 1 && !self.generated.not_beside && !crate::panels::on_wine();
        if wanted == self.beside.is_some() {
            return Ok(());
        }
        // (Frames that wait have numbers of the other lists'.)
        self.catch_up()?;
        self.generated.feature = None;
        // (So does the last look at them.)
        self.generated.steps.anew();
        if let Some(beside) = &mut self.beside {
            // (Its last pictures may still be on their way.)
            beside.settle()?;
            self.beside = None;
        }
        if wanted {
            match Beside::new(&self.device) {
                Ok(beside) => {
                    tracing::info!("frame generation: DLSS makes its pictures on a queue of its own, beside the next frame");
                    self.beside = Some(beside);
                }
                Err(why) => self.leaves_beside(&why),
            }
        }
        self.generated.pace.later = self.beside.is_some();
        Ok(())
    }

    /// From the next frame on they are made on the engine's queue.
    fn leaves_beside(&mut self, why: &str) {
        tracing::warn!("frame generation: not on a queue of its own but on the engine's from here on: {why}");
        self.generated.not_beside = true;
    }

    /// How many are made to each frame from here on; what changes is said, and what is not needed any more goes.
    pub(super) fn each(&mut self) -> u32 {
        generate::sweep();
        let now = generate::stands();
        let (count, who) = (now.0, now.1);
        let each = now.2.clone().unwrap_or(0);
        let g = &mut self.generated;
        if g.told.as_ref() != Some(&now) {
            match &now.2 {
                Ok(0) if g.told.is_some() => tracing::info!("frame generation: off"),
                Ok(0) => {}
                Ok(n) => tracing::info!("frame generation: on, {}x by {who} ({}x was asked for)", n + 1, count + 1),
                Err(why) => tracing::warn!("frame generation: off, {}x was asked for: {why}", count + 1),
            }
            g.told = Some(now);
        }
        if g.by.replace(who) != Some(who) {
            // (Lists that still use the other's have it.)
            (g.feature, g.refused, g.earlier, g.failures) = (None, None, None, 0);
            generate::refused(false);
        }
        if each != g.each || !matches!(who, Generator::Dlss) {
            g.rails = None;
        }
        if each != g.each {
            g.each = each;
            g.earlier = None;
            if each == 0 {
                // (Lists that still use them have them.)
                (g.pictures, g.feature, g.refused) = (Vec::new(), None, None);
                if let Some(beside) = &mut self.beside {
                    beside.copies = None;
                }
                generate::refused(false);
                generate::let_go();
            }
        }
        each
    }

    /// The thread that shows them, once there are any.
    pub(super) fn has_pacer(&mut self, of: &Arc<Mutex<State>>) {
        // (Intel's shows its own.)
        if self.generated.each == 0 || self.generated.paced || self.front.is_none() {
            return;
        }
        self.generated.paced = true;
        let (screen, wake) = (Arc::downgrade(of), self.generated.wake.clone());
        if let Err(e) = std::thread::Builder::new().name("pc-generated".into()).spawn(move || {
            // SAFETY: this thread's own priority.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
            paces(screen, wake);
        }) {
            generate::give_up(generate::stands().1, format!("no thread shows them: {e}"));
        }
    }

    /// Something is shown that is no turn's: the last frame that waits is shown now, and what was generated is left out.
    pub(super) fn catch_up(&mut self) -> Result<(), String> {
        let done = self.generated.pace.over().map_or(Ok(()), |frame| self.put(&frame, One::Real));
        // (What comes next goes into that buffer.)
        self.generated.drawn = None;
        done
    }

    /// Makes the pictures between the last frame and this one, and begins to show them. `false`: the frame is shown as it is. `plain`: it has to be.
    pub(super) fn generates(&mut self, of: &Engines, plain: bool) -> Result<bool, String> {
        let each = self.each();
        let previous = self.generated.rails.take();
        if each == 0 || self.front.is_none() {
            return Ok(false);
        }
        // (Whatever ends this early leaves the next frame without one before it.)
        let earlier = self.generated.earlier.take();
        let now = Instant::now();
        // (How long the frame took, for AMD's.)
        let milliseconds = self.generated.shown.replace(now).map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32() * 1000.0);
        if earlier.is_none() && let Some(Some(even)) = &mut self.generated.even {
            even.anew();
        }
        let Some((inputs, view)) = generate::take().filter(|_| !plain).and_then(|i| i.view.map(|view| (i, view))) else { return Ok(false) };
        let by = self.generated.by.unwrap_or(Generator::Dlss);
        let bright = of.format == DXGI_FORMAT_R16G16B16A16_FLOAT || of.bright && self.chain.as_ref().is_some_and(|c| c.white > 0.0);
        let made_for = Made {
            by,
            of: For { size: of.size, format: of.format, render: inputs.said.render },
            marks: if by == Generator::Fsr { fsrg::marks(&inputs.said, of.format, bright) } else { 0 },
        };
        if self.generated.refused == Some(made_for) {
            generate::refused(true);
            return Ok(false);
        }
        self.has_beside(by, each)?;
        // (With FSR's pictures Frame Warp stands aside.)
        let rests = super::markers::rests(super::markers::set(), bright, by == Generator::Dlss && warp::wanted());
        if self.generated.signs.replace(rests) != Some(rests) && let Some(why) = rests {
            tracing::info!("frame generation: the interface's signs lie where the engine drew them in every picture: {why}");
        }
        let pictures = match self.pictures(of, each, rests.is_none()) {
            Ok(pictures) => pictures,
            Err(why) => {
                generate::give_up(by, why);
                return Ok(false);
            }
        };
        let reset = inputs.said.reset || earlier.is_none();
        let bright_white = self.chain.as_ref().filter(|_| of.bright).map(|c| c.white);
        let aside = match &mut self.beside {
            Some(beside) => {
                let copies = beside.copies(&self.device, &inputs.copies)?;
                let i = beside.air.open(&self.device)?;
                Some((i, beside.air.all[i].list.clone(), copies))
            }
            None => None,
        };
        let n = self.air.open(&self.device)?;
        let list = self.air.all[n].list.clone();
        let opened = super::super::neural::asked();
        if opened {
            super::super::layouts::lay_open(&list, of.picture, true);
        }
        // SAFETY: an open list of ours; the engine's picture is in `COMMON` and kept with the list.
        let worked = unsafe { super::super::neural::over(&self.device, &list, &of.picture.resource, bright_white, &mut self.air.all[n].keeps) };
        if opened {
            super::super::layouts::lay_open(&list, of.picture, false);
        }
        // (Neural rendering's has the format of the engine's, or a kin the card copies.)
        let copies: Vec<_> = std::iter::once((worked.as_ref().map_or(&of.picture.resource, |w| &w.0), &pictures.real)).chain(of.over.map(|o| &o.0.resource).zip(pictures.over.as_ref())).collect();
        let into: Vec<_> = copies.iter().map(|&(_, to)| to).collect();
        let mut for_the_bundle = None;
        // SAFETY: an open list of ours; the engine's pictures are at home, as are ours, and all are kept with the list.
        unsafe {
            generate::turn(&list, &into, Lie::Home, Lie::CopiedInto);
            copies.iter().for_each(|(from, to)| copy(&list, from, to));
            generate::turn(&list, &into, Lie::CopiedInto, Lie::Home);
            if of.bundle {
                for_the_bundle = Some(super::copy_for_a_bundle(&self.device, &list, &pictures.real, super::AT_HOME, &mut self.air.all[n].keeps));
            }
        }
        // (What was gathered stays with the list that copies it.)
        let gathered = inputs.copies.clone();
        let mut inputs = inputs;
        if let Some((_, _, copies)) = &aside {
            // SAFETY: an open list of ours; both are kept with it, and nobody reads ours any more once it runs (it waits, below).
            unsafe { gathered.copy_into(&list, copies) };
            inputs.copies = copies.clone();
        }
        let by_whom = aside.as_ref().map_or(&list, |(_, list, _)| list);
        // (At 3840x2160 the engine may draw its interface into the picture: there is none to look at then.)
        let signs = pictures.over.as_ref().zip(of.over).filter(|_| rests.is_none());
        if signs.is_none() {
            self.generated.markers.rest();
        }
        // SAFETY: a plain question.
        let signals = [self.air.n + 1, unsafe { self.air.fence.GetCompletedValue() }];
        let moves = signs.is_some_and(|(over, (_, format, _))| {
            // SAFETY: an open list of ours; ours are at home, and kept with the list.
            let said = unsafe { self.generated.markers.record(&self.device, &list, (over, *format), &view, earlier.as_ref().filter(|_| !reset), &pictures.moves, signals) };
            match said {
                Ok(books) => self.air.all[n].keeps.push(Box::new(books)),
                Err(why) => {
                    note(&mut self.whys, format!("the interface's signs in generated pictures: {why}"));
                    return false;
                }
            }
            true
        });
        let mut keeps = warp::Keeps::new();
        let turned = warp::Picture { texture: &pictures.real, size: of.size, format: of.format };
        let field = if by == Generator::Dlss {
            self.warp.before_generated(&self.device, by_whom, turned, &inputs, &view, reset, &mut keeps)
        } else {
            self.warp.stands_aside();
            None
        };
        let feature = match self.generated.feature.clone().filter(|f| f.of == made_for) {
            Some(feature) => Ok(feature),
            None => Feature::new(&self.device, by_whom, made_for).map(Arc::new),
        };
        // Streamline owns its interpolation; we can correct only our own DLSS
        // midpoint, before the interface is added. Only pixel movements with
        // the camera jitter removed have been checked.
        let enabled = by == Generator::Dlss && each == 1 && field.is_none() && of.over.is_some()
            && matches!(of.format, DXGI_FORMAT_R10G10B10A2_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM)
            && matches!(inputs.copies.of[1], (w, h, format, ..) if (w, h, format) == (u64::from(inputs.said.render[0]), inputs.said.render[1], DXGI_FORMAT_R16G16_FLOAT.0))
            && inputs.said.vectors_size == inputs.said.render && inputs.said.vectors_scale == [1.0; 2] && !inputs.said.vectors_jittered
            && super::super::vipt::runs() && !super::super::vipt::split();
        let old = previous.filter(|r| r.of == made_for);
        let first = reset || old.is_none();
        let rails = if enabled && self.generated.rails_refused != Some(made_for) {
            old.or_else(|| match Rails::new(&self.device, made_for) {
                Ok(r) => {
                    tracing::info!("frame generation: VIPT thin edges, {:?}", made_for.of);
                    Some(Arc::new(r))
                }
                Err(why) => {
                    self.generated.rails_refused = Some(made_for);
                    tracing::warn!("frame generation: no VIPT thin edges: {why}");
                    None
                }
            })
        } else { None };
        let done = feature.as_ref().map_err(String::clone).and_then(|feature| {
            let field = field.as_ref().map(|f| &f.texture);
            let reads: Vec<_> = [&pictures.real, &inputs.copies.depth, &inputs.copies.vectors].into_iter().chain(field).collect();
            let into = if let Some(r) = rails.as_ref().filter(|_| !first) { std::slice::from_ref(&r.between) } else { &pictures.generated[..] };
            let writes: Vec<_> = into.iter().collect();
            let before = earlier.as_ref();
            let earlier = before.unwrap_or(&view);
            let (picture, inputs, view) = (&pictures.real, &inputs, &view);
            // SAFETY: as above; the feature is kept with the list too.
            unsafe {
                match &feature.library {
                    Library::Dlss(feature) => {
                        generate::turn(by_whom, &reads, Lie::Home, Lie::Read);
                        generate::turn(by_whom, &writes, Lie::Home, Lie::Written);
                        let done = dlssg::Work { feature, picture, into, inputs, view, earlier, reset, bright, field }.record(by_whom);
                        generate::turn(by_whom, &writes, Lie::Written, Lie::Home);
                        generate::turn(by_whom, &reads, Lie::Read, Lie::Home);
                        done
                    }
                    Library::Fsr(feature) => {
                        // (Never beside: [`State::has_beside`].)
                        let swap_chain = self.chain.as_ref().map_or(std::ptr::null_mut(), |c| c.swap.as_raw());
                        feature.record(&list, &fsrg::Work { swap_chain, picture, into, inputs, view, earlier: before, milliseconds, reset, bright })
                    }
                }
            }
        });
        if let Some(rails) = rails {
            if done.is_ok() {
                // SAFETY: the list is open, the generator restored the resources to home.
                unsafe { rails.record(&self.device, &list, &pictures, &inputs.copies.vectors, first) };
                self.generated.rails = Some(rails.clone());
            }
            keeps.push(Box::new(rails));
        }
        let looked = if done.is_ok() {
            // (In the list that makes them: on the engine's queue they are not there yet when they are made beside it.)
            let maker = self.maker();
            // SAFETY: a plain question.
            let signals = [maker.n + 1, unsafe { maker.fence.GetCompletedValue() }];
            let made: &[_] = if reset { &[] } else { &pictures.generated };
            // SAFETY: an open list of ours; ours are at home, and kept with the list.
            unsafe { self.generated.steps.look(&self.device, by_whom, (of.size, of.format), made, &pictures.real, signals) }
        } else {
            None
        };
        let flight = &mut self.air.all[n];
        flight.pictures.extend(std::iter::once(of.picture).chain(of.over.map(|o| &o.0)).cloned());
        let kept = (pictures.clone(), inputs.copies.clone(), feature.clone().ok(), field.clone(), looked);
        flight.keeps.push(Box::new((kept.clone(), gathered)));
        if aside.is_none() {
            flight.keeps.append(&mut keeps);
        }
        if let Some(front) = &self.front {
            // (The pictures it writes may be those of a frame that is on its way to the window.)
            front.air.before(&self.queue, front.air.n)?;
        }
        if let Some(beside) = &self.beside {
            // (So may those that are made at this moment, and what they are made of. They have had a whole frame's time: this hardly ever waits.)
            beside.air.before(&self.queue, beside.air.n)?;
        }
        self.air.fly(n, &self.queue)?;
        if let Some((i, ..)) = aside
            && let Some(beside) = &mut self.beside
        {
            self.air.before(&beside.queue, self.air.n)?;
            beside.air.all[i].keeps.push(Box::new(kept));
            beside.air.all[i].keeps.append(&mut keeps);
            beside.air.fly(i, &beside.queue)?;
        }
        let made = self.maker().n;
        if let Some(copy) = for_the_bundle {
            let white = bright_white.unwrap_or(0.0);
            self.bundle.shown(super::bundle::Shown { copy, fence: self.air.fence.clone(), n: self.air.n, size: of.size, format: of.format, white, interface: false });
        }
        let g = &mut self.generated;
        g.worked = worked;
        match feature {
            Ok(feature) => g.feature = Some(feature),
            // (On the engine's queue it may be taken.)
            Err(_) if self.beside.is_some() => {}
            Err(_) => g.refused = Some(made_for),
        }
        generate::refused(g.refused == Some(made_for));
        let frame = Arc::new(Frame { pictures, made, canvas: of.canvas, bright: of.bright, over_bright: of.over.is_some_and(|o| o.2), moves, bars: canvas::bars(of.size), panes: of.panes.to_vec() });
        if let Err(why) = done {
            ends_if_gone(&self.device, &format!("a generated frame: {why}"));
            if field.is_some() {
                // (It may be what DLSS does not take: the next goes without.)
                self.warp.refuses(of.size);
            }
            if self.beside.is_some() && !dlssg::never(&why) {
                self.leaves_beside(&why);
                self.turn(frame, 0);
                return Ok(true);
            }
            let g = &mut self.generated;
            g.failures += 1;
            if by == Generator::Dlss && dlssg::never(&why) {
                // (Where the player left it open who does it, AMD's goes on from the next frame.)
                generate::give_up(by, why.clone());
            } else if g.failures == ENOUGH {
                let help = if by == Generator::Dlss { " (a newer nvngx_dlssg.dll in the folder dlss beside the program may help)" } else { "" };
                generate::give_up(by, format!("{ENOUGH} failures one after the other, the last: {why}{help}"));
            }
            note(&mut self.whys, format!("a generated frame: {why}"));
            self.turn(frame, 0);
            return Ok(true);
        }
        g.failures = 0;
        g.earlier = Some(view);
        if reset {
            // (Between this and what was before there is nothing to be made: the engine's own is shown.)
            self.turn(frame, 0);
            return Ok(true);
        }
        if g.made == 0 {
            tracing::info!("frame generation: the first pictures are made: {}x by {by}, {:?}, interface {}", each + 1, made_for.of, if of.over.is_some() { "beside it" } else { "none or in the picture" });
        }
        g.made += u64::from(each);
        self.turn(frame, each);
        Ok(true)
    }

    /// The frame waits for its time with so many generated pictures.
    fn turn(&mut self, frame: Arc<Frame>, each: u32) {
        // (Reflex counts the engine's frames: this is where one is handed over.)
        let marked = reflex::present_begin();
        super::super::lead::whole(marked);
        let made = frame.made;
        self.generated.pace.plan(frame, each, made);
        reflex::present_end(marked);
        self.generated.wake.notify_one();
    }

    fn pictures(&mut self, of: &Engines, each: u32, signs: bool) -> Result<Arc<Pictures>, String> {
        let over = of.over.map(|(t, format, _)| ([t.title.width as u32, t.title.height], *format));
        let key = (of.size, of.format, each, over);
        let g = &mut self.generated;
        g.pictures.retain(|p| p.of == key && p.signs == signs);
        // (Of the frames that wait each has its own. What the card still has of one that waits no more is over before it writes there: [`Self::generates`].)
        let waits = |p: &Arc<Pictures>| g.pace.waiting().any(|frame| Arc::ptr_eq(&frame.pictures, p));
        if let Some(pictures) = g.pictures.iter().find(|p| !waits(p)) {
            return Ok(pictures.clone());
        }
        let texture = |size, format, flags| generate::texture(&self.device, &generate::plain(size, format, flags));
        let made = Arc::new(Pictures {
            real: texture(of.size, of.format, D3D12_RESOURCE_FLAG_NONE)?,
            generated: (0..each).map(|_| texture(of.size, of.format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)).collect::<Result<_, _>>()?,
            over: over.map(|(size, format)| texture(size, format, D3D12_RESOURCE_FLAG_NONE)).transpose()?,
            moves: over.filter(|_| signs).map_or(Ok(Vec::new()), |(size, _)| (0..each).map(|_| super::markers::moves(&self.device, size)).collect())?,
            of: key,
            signs,
        });
        self.generated.pictures.push(made.clone());
        Ok(made)
    }

    /// Draws what is shown next, if that is known and not done.
    fn draws_ahead(&mut self) -> bool {
        let Some((frame, one)) = self.generated.pace.ahead() else { return false };
        // (What was drawn may be of a frame that was left out since.)
        if self.generated.drawn.as_ref().is_some_and(|(of, which, _)| Arc::ptr_eq(of, &frame) && *which == one) {
            return false;
        }
        // (It is tried again when its time comes, and whoever does that says why it fails.)
        let Ok(until) = self.draw(&frame, one) else { return false };
        self.generated.drawn = Some((frame, one, until));
        true
    }

    /// One of a frame's pictures goes to the window.
    fn put(&mut self, frame: &Arc<Frame>, one: One) -> Result<(), String> {
        let until = match self.generated.drawn.take() {
            Some((of, which, until)) if Arc::ptr_eq(&of, frame) && which == one => until,
            _ => self.draw(frame, one)?,
        };
        let begins = Instant::now();
        self.chain.as_ref().ok_or("there is no window")?.present(true)?;
        let took = begins.elapsed();
        if let Some(Some(even)) = &mut self.generated.even {
            even.given(until, took);
        }
        frames::given(one != One::Real);
        Ok(())
    }

    /// One of a frame's pictures goes into the window's next buffer, with what lies over it. The signal behind the list that does it.
    fn draw(&mut self, frame: &Frame, one: One) -> Result<u64, String> {
        let chain = self.chain.as_ref().ok_or("there is no window")?;
        let front = self.front.as_mut().ok_or("the window has no queue of its own")?;
        let pictures = &frame.pictures;
        let texture = match one {
            One::Generated(i) => &pictures.generated[i],
            One::Real => &pictures.real,
        };
        let n = front.air.open(&self.device)?;
        let list = front.air.all[n].list.clone();
        // SAFETY: a plain query.
        let (buffer, view) = &chain.targets[unsafe { chain.swap.GetCurrentBackBufferIndex() } as usize];
        let over = pictures.over.as_ref().zip(pictures.of.3).map(|(t, (_, format))| Part { texture: t, format, bright: frame.over_bright });
        let moves = match one {
            One::Generated(i) if frame.moves => pictures.moves.get(i),
            _ => None,
        };
        let bars = if matches!(one, One::Generated(_)) { frame.bars } else { 0.0 };
        let laid = Laid { under: Part { texture, format: pictures.of.1, bright: frame.bright }, over, moves, bars, white: chain.white };
        // SAFETY: an open list of ours; the buffer, our pictures (kept with the list) and the panels' sheets live until it has run.
        unsafe {
            barrier(&list, buffer, Use::Shown, Use::Target);
            self.pass.draw(&self.device, &list, n as u32, *view, frame.canvas, pictures.of.0, chain.format, &laid, true)?;
            for pane in &frame.panes {
                let sheet = Sheet::of(&mut self.sheets, &self.device, pane, front.air.fence.GetCompletedValue());
                if let Err(why) = sheet.and_then(|at| self.pass.lay(&self.device, &list, chain.format, pane, at, chain.white)) {
                    note(&mut self.whys, format!("a panel: {why}"));
                }
            }
            barrier(&list, buffer, Use::Target, Use::Shown);
        }
        // SAFETY: a plain query.
        let (until, done) = (front.air.n + 1, unsafe { front.air.fence.GetCompletedValue() });
        let even = self.generated.even.get_or_insert_with(|| Even::new(&self.device, &front.queue).inspect_err(|e| tracing::warn!("frame generation: no times of its pictures: {e}")).ok());
        if let Some(even) = even {
            even.mark(&list, until, done);
        }
        front.air.all[n].keeps.push(Box::new(pictures.clone()));
        // (What makes them may not have run yet.)
        self.beside.as_ref().map_or(&self.air, |beside| &beside.air).before(&front.queue, frame.made)?;
        front.air.fly(n, &front.queue)?;
        self.sheets.iter_mut().filter(|s| s.until == u64::MAX).for_each(|s| s.until = front.air.n);
        Ok(front.air.n)
    }
}

// The front bars move twelve pixels, the ground behind them two. Both
// real frames agree on the midpoint but the interpolated one is grey.
#[cfg(test)]
#[test]
fn thin_edges_are_corrected_only_after_a_supported_pair() {
    use super::super::testgpu::{Gpu, committed};
    let Some(gpu) = Gpu::get() else { return };
    if include_bytes!(concat!(env!("OUT_DIR"), "/fg/rails.dxil")).is_empty() {
        return;
    }
    const SIZE: [u32; 2] = [128, 16];
    const PITCH: u32 = SIZE[0] * 4;
    let len = u64::from(PITCH * SIZE[1]);
    let upload = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, len, D3D12_RESOURCE_FLAG_NONE);
    for format in [DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM] {
        let of = Made { by: Generator::Dlss, of: For { size: SIZE, format, render: SIZE }, marks: 0 };
        let rails = Rails::new(&gpu.device, of).unwrap();
        let texture = |kind, flags| generate::texture(&gpu.device, &generate::plain(SIZE, kind, flags)).unwrap();
        let output = texture(format, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        let mv = texture(DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_NONE);
        let frame = Pictures {
            real: texture(format, D3D12_RESOURCE_FLAG_NONE),
            generated: vec![output],
            over: None,
            moves: Vec::new(),
            of: (SIZE, format, 1, None),
            signs: false,
        };
        let write = |tex: &ID3D12Resource, kind, pixel: &dyn Fn(u32) -> u32| {
            let bytes: Vec<u8> = (0..SIZE[0] * SIZE[1]).flat_map(|i| pixel(i % SIZE[0]).to_le_bytes()).collect();
            gpu.write_buffer(&upload, 0, &bytes);
            gpu.copy_rows(tex, &upload, kind, SIZE, PITCH, true);
        };
        let read = || {
            gpu.copy_rows(&frame.generated[0], &upload, format, SIZE, PITCH, false);
            gpu.read_buffer(&upload, 0, len)
        };
        let record = |reset| {
            // SAFETY: all the resources are at home. The helper waits for the fence.
            gpu.run(|l| unsafe { rails.record(&gpu.device, l, &frame, &mv, reset) });
        };
        let grey = if format == DXGI_FORMAT_R8G8B8A8_UNORM { 0xff808080u32 } else { 0xe0080200 };
        let bar = |x: u32| x % 10 < 3;
        let black = if format == DXGI_FORMAT_R8G8B8A8_UNORM { 0xff000000u32 } else { 0xc0000000 };
        let stripe = |x| if bar(x) { black } else { u32::MAX };
        write(&frame.generated[0], format, &|_| grey);
        write(&rails.between, format, &|_| grey);
        write(&frame.real, format, &|x| stripe(x + 12));
        write(&mv, DXGI_FORMAT_R16G16_FLOAT, &|x| if bar(x) { 0xca00 } else { 0xc000 });
        record(true);
        assert!(read().chunks_exact(4).all(|s| s == grey.to_le_bytes()));
        write(&frame.real, format, &stripe);
        record(false);
        let made = read();
        for x in 24..104 {
            let at = x as usize * 4;
            assert_eq!(made[at..at + 4], stripe(x + 6).to_le_bytes(), "at {x}");
        }
        write(&mv, DXGI_FORMAT_R16G16_FLOAT, &|_| 0xca00);
        record(false);
        assert!(read().chunks_exact(4).all(|s| s == grey.to_le_bytes()));
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}
