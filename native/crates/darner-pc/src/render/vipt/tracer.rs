//! The passes of ours, ready to run: their pipelines, the memory they share, and in which order they follow each other. It is made whole or not at
//! all, beside the game, and for pictures of one size ([`super::world`]).
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

use super::super::card;
use super::super::plan::Plan;
use super::super::rays::own_buffer;
use super::places::{self, Title};
use super::settings::{self, at};
use super::{programs, world};
use crate::d3d::err;

/// The root parameters of our own programs, by the signature they are compiled with (`RS` in `trace.hlsl`).
pub(in crate::render) mod root {
    pub const WORDS: u32 = 0;
    pub const WORLD: u32 = 1;
    /// Where the triangles of each instance are: of the first scene, and of the second.
    pub const INSTANCES: [u32; 2] = [2, 8];
    /// The triangles.
    pub const POOL: u32 = 3;
    /// The world again, or the counts of groups ([`super::ORDERS`]).
    pub const ORDERS: u32 = 4;
    pub const SCENES: [u32; 2] = [5, 7];
    /// How far into its view each buffer begins.
    pub const SHIFTS: u32 = 6;
}

/// The bytes of a buffer of counts of groups, which the card itself writes and takes.
const ORDERS: u64 = 256;

/// Every program with a signature of ours, by what [`Tracer`] calls it.
macro_rules! own {
    ($($field:ident: $name:literal,)*) => {
        pub(in crate::render) struct Own { $(pub(in crate::render) $field: ID3D12PipelineState,)* }
        impl Own {
            const NAMES: &[&str] = &[$($name),*];
            fn of(mut take: impl FnMut(&str) -> Result<ID3D12PipelineState, String>) -> Result<Own, String> {
                Ok(Own { $($field: take($name)?,)* })
            }
        }
    };
}
own! {
    settings: "settings", ready: "ready", grid: "grid",
    far_keep: "farKeep", far_age: "farAge", far_add: "farAdd",
    hints: "hints",
    cells_find: "cellsFind", cells_aim: "cellsAim", cells_settle: "cellsSettle",
    tally: "tally", tally_more: "tallyMore", tally_none: "tallyNone",
    aim: "aim", shoot: "shoot", shade: "shade", shade_heavy: "shadeHeavy", leaf_sun: "leafSun", go_on: "goOn", settle: "settle",
    choose: "choose", look: "look", mix: "mix", even_find: "evenFind", even: "even", skin: "skin", fog: "fog",
    sun_trace: "sunTrace", sun_compose: "sunCompose",
    glass_find: "glassFind", glass_tally: "glassTally", glass_trace: "glassTrace", glass_mix: "glassMix",
    water_find: "waterFind", water_tally: "waterTally", water_trace: "waterTrace", water_mix: "waterMix",
}

/// Behind the mirror classification dispatch. Raw RR needs the picture description
/// even in a comparison, when both halves still need the engine's lists.
pub(in crate::render) fn mirror_jobs(raw: bool, split: bool) -> &'static [(&'static str, [u32; 3])] {
    const FORM: (&str, [u32; 3]) = ("gleamForm", [1; 3]);
    const CLEAR: (&str, [u32; 3]) = ("noTiles", [1; 3]);
    match (raw, split) {
        (true, false) => &[FORM, CLEAR],
        (true, true) => &[FORM],
        (false, false) => &[CLEAR],
        (false, true) => &[],
    }
}

/// A program that runs on what one of the engine's was given, by name and numbers of groups.
pub(in crate::render) type Run<'a> = (&'static str, &'a ID3D12PipelineState, [u32; 3]);

/// What ours run on beside one of the engine's programs: one signature for all of them.
pub(in crate::render) struct Beside {
    title: &'static Title,
    pub(in crate::render) signature: ID3D12RootSignature,
    /// (Recorders know plans by their address, also after they are gone: these stay.)
    pub(in crate::render) plan: &'static Plan,
    /// The parameter of our memory.
    pub(in crate::render) world: u32,
    states: Vec<(&'static str, ID3D12PipelineState)>,
}

impl Beside {
    /// Those of `runs` that there are. (Without the ones that may be missing, [`optional`], little is.)
    pub(in crate::render) fn runs(&self, runs: &[(&'static str, [u32; 3])]) -> Vec<Run<'_>> {
        runs.iter().filter_map(|&(name, groups)| Some((name, &self.states.iter().find(|s| s.0 == name)?.1, groups))).collect()
    }
}

/// Ours, by the engine's program they run beside: before it, then behind it.
pub(in crate::render) const JOBS: [(&Title, &[&str]); 25] = [
    (&Title::PROBE_TRACE, &["records"]),
    (&Title::LIGHTS, &["lampsBegin", "lampsMask", "lampsCopy", "sky", "clouds", "skyFine"]),
    (&Title::SUN_RECORDS, &["sunRecords"]),
    (&Title::MATERIALS, &["materials"]),
    (&Title::SERIES, &["series"]),
    (&Title::LAMP_SHADOWS, &["nightInputs"]),
    (&Title::PANES, &["glassInputs", "glassPut"]),
    (&Title::PANES_RAW, &["glassInputs", "glassPut"]),
    (&Title::WATER_RAYS, &["waterBegin", "waterInputs"]),
    (&Title::WATER_RAYS_SEEN, &["waterBegin", "waterInputs"]),
    (&Title::WATERS, &["waterPut"]),
    (&Title::WATERS_RAW, &["waterPutRaw"]),
    (&Title::SUN_FIRST, &["sunInputs"]),
    (&Title::GATHER_A, &["gbufferFullA", "lampsSame", "begin", "paintA"]),
    (&Title::GATHER_B, &["gbufferFullB", "lampsSame", "begin", "paintB"]),
    (&Title::HAZE, &["farLamps", "fogLight"]),
    (&Title::MOTION, &["putLight", "putWaves"]),
    (&Title::MATTER, &["matter"]),
    (&Title::GLEAM_FILTER, &["putGleam"]),
    (&Title::GLEAM_RAW, &["putGleamRaw"]),
    (&Title::GLEAM_BLUR, &["putGleamB"]),
    (&Title::CONES, &["wideCone"]),
    (&Title::PROBES, &["noProbes"]),
    (&Title::TILES, &["gleamForm", "noTiles"]),
    (&Title::LAMP_TILES, &["lampsNone", "lampsKnown", "lampsTaken"]),
];

/// Whether the light can do without this one: the play of waves on hulls, lamps far off in the haze, the varnish of cars.
fn optional(name: &str) -> bool {
    matches!(name, "putWaves" | "farLamps" | "paintA" | "paintB")
}

/// The lamps the engine draws one by one ([`super::Drawn`]): on a signature of their own.
pub(in crate::render) struct Drawn {
    pub(in crate::render) signature: ID3D12RootSignature,
    pub(in crate::render) state: ID3D12PipelineState,
}

/// Counts of groups that one set of passes writes and runs by. (Glass and water have their own: the engine may run them beside others.)
#[derive(Clone, Copy)]
pub(in crate::render) enum Orders {
    Paths,
    Glass,
    Water,
}

pub(in crate::render) struct Tracer {
    /// Which of [`world::SIZES`].
    pub(in crate::render) level: usize,
    world: world::World,
    pub(in crate::render) signature: ID3D12RootSignature,
    pub(in crate::render) own: Own,
    beside: Vec<Beside>,
    /// Without it only those lamps are missing.
    pub(in crate::render) drawn: Option<Drawn>,
    orders: [ID3D12Resource; 3],
    indirect: ID3D12CommandSignature,
}

// SAFETY: D3D12's objects are free-threaded.
unsafe impl Send for Tracer {}
// SAFETY: as above, and nothing here changes once it is made.
unsafe impl Sync for Tracer {}

impl Tracer {
    /// Beside this one of the engine's programs.
    pub(in crate::render) fn beside(&self, hash: u64) -> Option<&Beside> {
        self.beside.iter().find(|b| b.title.hash == hash)
    }
    pub(in crate::render) fn world_at(&self) -> u64 {
        // SAFETY: a live buffer.
        unsafe { self.world.buffer.GetGPUVirtualAddress() }
    }
    /// The memory of the paths, to copy from.
    pub(in crate::render) fn buffer(&self) -> &ID3D12Resource {
        &self.world.buffer
    }
    fn orders_at(&self, which: Orders) -> u64 {
        // SAFETY: as above.
        unsafe { self.orders[which as usize].GetGPUVirtualAddress() }
    }

    /// Makes all of it. The first time a driver sees these programs it takes a minute and more, so this is a thread's work; `given_up` stops it.
    pub(in crate::render) fn make(device: &ID3D12Device, level: usize, given_up: &(dyn Fn() -> bool + Sync)) -> Result<Tracer, String> {
        let signature = signature_in(device, programs::code("settings", level)?)?;
        let mut beside = Vec::with_capacity(JOBS.len());
        for (title, names) in JOBS {
            beside.push(signature_beside(device, title, names, level)?);
        }
        let drawn_code = programs::code("lampsDrawn", level)?;
        let drawn = signature_in(device, drawn_code).inspect_err(|e| tracing::warn!("VIPT: the lamps that are drawn are left out: {e}")).ok();

        // Every pipeline, by the signature it is made on.
        let mut wanted: Vec<(&'static str, &ID3D12RootSignature)> = Own::NAMES.iter().map(|&name| (name, &signature)).collect();
        JOBS.iter().zip(&beside).for_each(|((_, names), b)| wanted.extend(names.iter().map(|&name| (name, &b.signature))));
        wanted.extend(drawn.iter().map(|s| ("lampsDrawn", s)));
        let mut made = pipelines(device, &wanted, level, given_up)?;

        let mut next = made.drain(..);
        let mut take = |name: &'static str| next.next().unwrap_or_else(|| Err("not made".into())).map_err(|e| format!("{name}: {e}"));
        let mut ours = Vec::with_capacity(Own::NAMES.len());
        for &name in Own::NAMES {
            ours.push((name, take(name)?));
        }
        for ((_, names), b) in JOBS.iter().zip(&mut beside) {
            for &name in *names {
                match take(name) {
                    Ok(state) => b.states.push((name, state)),
                    Err(why) if optional(name) => tracing::warn!("VIPT: goes without {why}"),
                    Err(why) => return Err(why),
                }
            }
        }
        let drawn = drawn.clone().zip(drawn.as_ref().and_then(|_| take("lampsDrawn").ok())).map(|(signature, state)| Drawn { signature, state });
        drop(next);
        let own = Own::of(|name| ours.iter().find(|o| o.0 == name).map(|o| o.1.clone()).ok_or_else(|| format!("{name} was not made")))?;

        let orders = || own_buffer(device, ORDERS);
        let argument = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
        let desc = D3D12_COMMAND_SIGNATURE_DESC { ByteStride: 12, NumArgumentDescs: 1, pArgumentDescs: &argument, NodeMask: 0 };
        let mut indirect: Option<ID3D12CommandSignature> = None;
        // SAFETY: a description of one argument that lives for the call.
        unsafe { device.CreateCommandSignature(&desc, None, &mut indirect) }.map_err(err("an indirect signature"))?;
        // (Last: it is half a gigabyte and more, and is not wanted if any of the rest is refused.)
        let world = world::made(device, world::size_for(world::SIZES[level]), given_up)?;
        Ok(Tracer { level, world, signature: signature.clone(), own, beside, drawn, orders: [orders()?, orders()?, orders()?], indirect: indirect.ok_or("no indirect signature")? })
    }
}

/// The signature a program was compiled with.
fn signature_in(device: &ID3D12Device, code: &[u8]) -> Result<ID3D12RootSignature, String> {
    // SAFETY: a program of ours, which holds one.
    unsafe { device.CreateRootSignature(0, code) }.map_err(err("a program's own root signature"))
}

fn signature_beside(device: &ID3D12Device, title: &'static Title, names: &[&'static str], level: usize) -> Result<Beside, String> {
    let codes = names.iter().map(|name| programs::code(name, level)).collect::<Result<Vec<_>, _>>()?;
    let (bytes, plan, world) = places::signature(title, &codes)?;
    // SAFETY: bytes the serializer made.
    let signature = unsafe { device.CreateRootSignature(0, &bytes) }.map_err(err("a root signature beside the engine's"))?;
    Ok(Beside { title, signature, plan: Box::leak(Box::new(plan)), world, states: Vec::with_capacity(names.len()) })
}

type State = Result<ID3D12PipelineState, String>;

/// The pipelines of `wanted`, in its order. Some threads make them, behind those of the game.
fn pipelines(device: &ID3D12Device, wanted: &[(&'static str, &ID3D12RootSignature)], level: usize, given_up: &(dyn Fn() -> bool + Sync)) -> Result<Vec<State>, String> {
    let next = AtomicUsize::new(0);
    let made: Mutex<Vec<Option<State>>> = Mutex::new(wanted.iter().map(|_| None).collect());
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 3).clamp(1, 4);
    let work = || {
        // SAFETY: this thread's own.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        while !given_up() {
            let i = next.fetch_add(1, Relaxed);
            let Some(&(name, signature)) = wanted.get(i) else { return };
            let state = programs::code(name, level).and_then(|code| pipeline(device, signature, code));
            made.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(state);
        }
    };
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(work);
        }
    });
    let made = made.into_inner().unwrap_or_else(|e| e.into_inner());
    made.into_iter().collect::<Option<Vec<_>>>().ok_or_else(|| "nobody wants it any more".into())
}

fn pipeline(device: &ID3D12Device, signature: &ID3D12RootSignature, code: &[u8]) -> State {
    let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: std::mem::ManuallyDrop::new(Some(signature.clone())),
        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
        ..Default::default()
    };
    // SAFETY: the description names a program and a signature that live for the call.
    let made = unsafe { device.CreateComputePipelineState::<ID3D12PipelineState>(&desc) };
    // SAFETY: the reference taken above, given back once.
    unsafe { std::mem::ManuallyDrop::drop(&mut desc.pRootSignature) };
    made.map_err(err("its pipeline"))
}

// ---- What follows what ----------------------------------------------------------------------------------------------------------------------

fn global(list: &ID3D12GraphicsCommandList7, from: (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS), to: (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS)) {
    let one = D3D12_GLOBAL_BARRIER { SyncBefore: from.0, SyncAfter: to.0, AccessBefore: from.1, AccessAfter: to.1 };
    let group = D3D12_BARRIER_GROUP { Type: D3D12_BARRIER_TYPE_GLOBAL, NumBarriers: 1, Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &one } };
    // SAFETY: a list of the caller's; the barrier lives for the call.
    unsafe { list.Barrier(&[group]) };
}

const WRITTEN: (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS) = (D3D12_BARRIER_SYNC_COMPUTE_SHADING, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS);
const COUNTED: (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS) = (D3D12_BARRIER_SYNC_EXECUTE_INDIRECT, D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT);
const ANYTHING: (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS) = (D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_ACCESS_COMMON);

/// What the engine's work before ours wrote is seen by ours, and the other way round.
pub(in crate::render) fn all_is_seen(list: &ID3D12GraphicsCommandList7) {
    global(list, ANYTHING, ANYTHING);
}

/// What one of ours wrote is seen by the next.
pub(in crate::render) fn next(list: &ID3D12GraphicsCommandList7) {
    global(list, WRITTEN, WRITTEN);
}

/// An open list with our signature and its arguments set, and who is told what comes next (for the times of passes).
pub(in crate::render) struct Steps<'a> {
    pub(in crate::render) tracer: &'a Tracer,
    pub(in crate::render) list: &'a ID3D12GraphicsCommandList7,
    pub(in crate::render) mark: &'a mut dyn FnMut(&'static str),
}

impl Steps<'_> {
    /// # Safety
    /// As the type says.
    unsafe fn go(&self, state: &ID3D12PipelineState, [x, y, z]: [u32; 3]) {
        // SAFETY: the caller's.
        unsafe {
            self.list.SetPipelineState(state);
            self.list.Dispatch(x, y, z);
        }
        next(self.list);
    }

    unsafe fn word(&self, at: u32, value: u32) {
        // SAFETY: the caller's: one of the sixteen.
        unsafe { self.list.SetComputeRoot32BitConstants(root::WORDS, 1, (&raw const value).cast(), at) };
    }

    /// A program that writes how many groups the next ones need.
    unsafe fn count(&self, state: &ID3D12PipelineState) {
        // SAFETY: the caller's.
        unsafe { self.go(state, [1, 1, 1]) };
        global(self.list, WRITTEN, COUNTED);
    }

    /// One that runs as many as were counted at this place.
    unsafe fn counted(&self, orders: Orders, state: &ID3D12PipelineState, at: u64) {
        // SAFETY: the caller's; counts of ours that a program before this one wrote.
        unsafe {
            self.list.SetPipelineState(state);
            self.list.ExecuteIndirect(&self.tracer.indirect, 1, &self.tracer.orders[orders as usize], at, None, 0);
        }
        next(self.list);
    }

    /// What lies in the row of rays goes its way: what each meets, its colour, the sun behind leaves, and on from where nothing is known yet.
    unsafe fn rays(&mut self, names: [&'static str; 4]) {
        let own = &self.tracer.own;
        // SAFETY: the caller's.
        unsafe {
            self.list.SetComputeRootUnorderedAccessView(root::ORDERS, self.tracer.orders_at(Orders::Paths));
            (self.mark)(names[0]);
            self.count(&own.tally);
            self.counted(Orders::Paths, &own.shoot, 0);
            (self.mark)(names[1]);
            self.counted(Orders::Paths, &own.shade, 48);
            self.count(&own.tally_more);
            self.counted(Orders::Paths, &own.shade_heavy, 64);
            (self.mark)(names[2]);
            self.count(&own.tally_more);
            self.counted(Orders::Paths, &own.leaf_sun, 16);
            (self.mark)(names[3]);
            self.counted(Orders::Paths, &own.go_on, 32);
        }
    }

    /// The lamps far off, and what a frame begins with.
    unsafe fn begin(&self) {
        let own = &self.tracer.own;
        // SAFETY: the caller's.
        unsafe {
            self.go(&own.far_keep, [512, 1, 1]);
            self.go(&own.far_age, [8, 1, 1]);
            self.go(&own.far_add, [8, 1, 1]);
            self.go(&own.ready, [1, 1, 1]);
        }
    }

    /// Which lamps are near each place of the world.
    unsafe fn grid(&self) {
        // SAFETY: the caller's.
        unsafe { self.go(&self.tracer.own.grid, [48 / 8, 48 * 12 / 8, 1]) };
    }

    /// All the light of a frame, from what the picture shows to what lies in our memory for the engine's passes to take. `words`: those that are set.
    ///
    /// # Safety
    /// As the type says; what the picture shows is in the memory ("gbufferFull").
    pub(in crate::render) unsafe fn paths(&mut self, words: &[u32; 16], [w, h]: [u32; 2]) {
        let own = &self.tracer.own;
        let every = [w, h, 1];
        // SAFETY: the caller's.
        unsafe {
            (self.mark)("VIPT begin");
            self.go(&own.settings, [1, 1, 1]);
            self.begin();
            (self.mark)("VIPT hints");
            self.go(&own.hints, [256, (world::HINTS / 256) as u32, 1]);
            (self.mark)("VIPT lamp grid");
            self.grid();
            (self.mark)("VIPT cells find");
            self.go(&own.cells_find, [(world::CELLS / 64) as u32, 1, 1]);
            (self.mark)("VIPT cells aim");
            let lit = [64, (world::CELLS_LIT / 64 / 64) as u32, 1];
            self.go(&own.cells_aim, lit);
            self.rays(["VIPT cells shoot", "VIPT cells shade", "VIPT cells leaf sun", "VIPT cells go on"]);
            (self.mark)("VIPT cells settle");
            self.go(&own.cells_settle, lit);
            self.go(&own.tally_none, [1, 1, 1]);
            (self.mark)("VIPT aim");
            self.go(&own.aim, every);
            let whole = words[at::WHOLE as usize];
            for part in 0..world::RAYS as u32 {
                self.word(at::WHOLE, whole | part << 24);
                self.rays(["VIPT shoot", "VIPT shade", "VIPT leaf sun", "VIPT go on"]);
            }
            self.word(at::WHOLE, whole);
            (self.mark)("VIPT settle");
            self.go(&own.settle, every);
            (self.mark)("VIPT choose");
            self.go(&own.choose, every);
            (self.mark)("VIPT look");
            self.go(&own.look, every);
            // The haze has nothing to do with the picture: it runs beside "mix".
            (self.mark)("VIPT haze and mix");
            // (Side by side the engine's probes run, and light its haze on both sides.)
            if words[at::SPLIT as usize] == 0 {
                self.word(at::BOUNCES, words[at::BOUNCES as usize].min(2));
                self.word(at::HEDGE, settings::HAZE.to_bits());
                self.list.SetPipelineState(&own.fog);
                self.list.Dispatch(16, 9, 6);
                self.word(at::BOUNCES, words[at::BOUNCES as usize]);
                self.word(at::HEDGE, words[at::HEDGE as usize]);
            }
            self.go(&own.mix, every);
            (self.mark)("VIPT even");
            self.go(&own.even_find, every);
            self.go(&own.even, every);
            (self.mark)("VIPT skin");
            self.go(&own.skin, every);
        }
    }

    /// What glass or water in front of the picture mirrors.
    ///
    /// # Safety
    /// As the type says; what is known of it is in the memory ("glassInputs", "waterInputs").
    pub(in crate::render) unsafe fn panes(&mut self, water: bool, [w, h]: [u32; 2]) {
        let own = &self.tracer.own;
        let (orders, name) = if water { (Orders::Water, "VIPT water") } else { (Orders::Glass, "VIPT glass") };
        let [find, tally, trace, mix] = if water {
            [&own.water_find, &own.water_tally, &own.water_trace, &own.water_mix]
        } else {
            [&own.glass_find, &own.glass_tally, &own.glass_trace, &own.glass_mix]
        };
        // SAFETY: the caller's.
        unsafe {
            self.list.SetComputeRootUnorderedAccessView(root::ORDERS, self.tracer.orders_at(orders));
            (self.mark)(name);
            self.begin();
            self.grid();
            self.go(find, [w, h, 1]);
            self.count(tally);
            self.counted(orders, trace, 0);
            // (Not every pixel of water has a ray, but each is mixed.)
            self.counted(orders, mix, if water { 16 } else { 0 });
        }
    }

    /// The sun's shade: a ray for each pixel the engine found lit, and ours over its own.
    ///
    /// # Safety
    /// As the type says; what the engine's passes for it read is in the memory ("sunInputs").
    pub(in crate::render) unsafe fn sun(&mut self, [w, h]: [u32; 2], cast: bool) {
        let own = &self.tracer.own;
        // SAFETY: the caller's.
        unsafe {
            (self.mark)("VIPT sun");
            self.go(&own.sun_trace, [w, h, 1]);
            // With the game's shadows sunTrace only records them for the paths and RR.
            if cast {
                self.go(&own.sun_compose, [w, h, 1]);
            }
        }
    }
}

/// How much memory this card has.
pub(in crate::render) fn memory() -> u64 {
    card::get().map_or(0, |c| c.memory)
}
