//! Structures from the engine's records to what rays hit in them: built, brought up to date, made smaller, traced, and the corners of what was
//! hit looked up.
use super::super::super::rays::{ALLOW_COMPACTION, ALLOW_UPDATE, Inputs, TOP};
use super::super::super::records;
use super::*;

const TRACES: u64 = 0x7ace;
/// A ray for each of eight places along x, two apart. For each: how far away it hit and what (a hundred numbers of instances, geometries and
/// triangles), and the hit triangle's corners as they are kept in the pool.
const RAYS: &str = "
    RaytracingAccelerationStructure scene : register(t248, space1);
    RWByteAddressBuffer places : register(u248, space1);
    RWByteAddressBuffer pool : register(u254, space1);
    RWByteAddressBuffer o : register(u4, space1);
    [numthreads(8, 1, 1)] void main(uint n : SV_DispatchThreadID) {
        RayDesc ray;
        ray.Origin = float3(2 * n + 0.25, 0.25, -10);
        ray.Direction = float3(0, 0, 1);
        ray.TMin = 0;
        ray.TMax = 1000;
        RayQuery<RAY_FLAG_FORCE_OPAQUE> q;
        q.TraceRayInline(scene, 0, 0xff, ray);
        q.Proceed();
        uint2 hit = 0;
        float3 corner[3] = { float3(0, 0, 0), float3(0, 0, 0), float3(0, 0, 0) };
        uint all = 0;
        if (q.CommittedStatus() == COMMITTED_TRIANGLE_HIT) {
            uint g = q.CommittedGeometryIndex(), t = q.CommittedPrimitiveIndex();
            hit = uint2(asuint(q.CommittedRayT()), q.CommittedInstanceID() * 10000 + g * 100 + t);
            uint at = places.Load(4 * q.CommittedInstanceIndex());
            if (at == 0xffffffff) all = 0xffffffff;
            else {
                uint count = pool.Load(at), first = pool.Load(at + 4 + 4 * g);
                all = pool.Load(at + 4 + 4 * count);
                for (uint c = 0; c < 3; ++c) corner[c] = asfloat(pool.Load3(at + 4 * (count + 2) + 36 * (first + t) + 12 * c));
            }
        }
        o.Store2(48 * n, hit);
        o.Store(48 * n + 8, all);
        for (uint c = 0; c < 3; ++c) o.Store3(48 * n + 12 + 12 * c, asuint(corner[c]));
    }";

#[derive(Debug, PartialEq, Clone, Copy)]
struct Hit {
    far: f32,
    what: u32,
    all: u32,
    corners: [[f32; 3]; 3],
}
const MISS: Hit = Hit { far: 0.0, what: 0, all: 0, corners: [[0.0; 3]; 3] };

/// Where the test has its things, behind [`HIGH`].
const INSTANCES: u64 = HIGH + 0x4000;
const SIZES: u64 = RESULTS + 0x4000;

struct Scene {
    d: Desk,
    program: usize,
}

impl Scene {
    fn new() -> Option<Scene> {
        let code = compiled("cs_6_6", RAYS)?;
        let data = Data {
            stage: COMPUTE,
            roots: [vec![], vec![248], vec![ROOT_UAV, 248, 254]],
            raw_srvs: vec![[248, u32::from(TABLE_A), 1, 1]],
            ..Data::default()
        };
        let object = Object { programs: vec![(5, TRACES)], parts: vec![] };
        let mut d = Desk::new("rays", &[(TRACES, 3, 0, data.written(), code)], &[object])?;
        // (On cards that are not AMD's only if it is asked for.)
        d.r.rays.files_small.store(true, Relaxed);
        let table = d.layout(2, &[(3, 1)], &[], &[]);
        let program = d.m.take(0x130);
        put(program + 0x108, [0xffu8, 0xff, TABLE_A, 0xff]);
        put(program + 0xe8 + 16, table);
        put(program + 0x10e, [CONSTANTS, 1]);
        put(program + 0x112, [ROOT_UAV, 1]);
        put(program + 0x120, 1usize);
        d.set(at::PROGRAM, program);
        let (_, _, _, unordered) = Pipe::Compute.values();
        d.set(unordered, RESULTS);
        Some(Scene { d, program })
    }

    /// A geometry of triangles in the engine's own words.
    fn geometry(&self, formats: [u32; 2], counts: [u32; 2], transform: u64, numbers_at: u64, corners_at: u64, stride: u64) -> [u64; 7] {
        let both = |a: [u32; 2]| u64::from(a[0]) | u64::from(a[1]) << 32;
        [1 << 32, transform, both(formats), both(counts), numbers_at, corners_at, stride]
    }

    /// The engine's record of a structure, and memory for it as the engine takes it.
    fn record(&mut self, flags: u32, geometries: &[[u64; 7]], size_to: usize) -> (usize, u64) {
        let list = self.d.m.take(56 * geometries.len());
        geometries.iter().enumerate().for_each(|(i, g)| put(list + 56 * i, *g));
        self.record_of(Inputs::new(1, flags, geometries.len() as u32, list as u64), size_to)
    }

    fn record_of(&mut self, of: Inputs, size_to: usize) -> (usize, u64) {
        let record = self.d.m.take(0x40);
        put(record + 0x20, size_to);
        put(record + 0x28, of);
        // SAFETY: what was just written.
        let sizes = unsafe { self.d.r.rays.sizes_of(record + 0x28) };
        put(record, sizes);
        (record, self.d.r.rays.take(sizes[0]).expect("memory for a structure"))
    }

    /// A buffer of the engine's that takes a size.
    fn size_object(&mut self, at: u64) -> usize {
        let object = self.d.m.take(0x40);
        put(object + 0x38, at);
        object
    }

    /// Instances (an identity moved along x, its number, its structure) and a structure of them, bound to the program.
    fn top(&mut self, instances: &[(f32, u32, u64)]) -> u64 {
        let (record, to) = self.record_of(Inputs::new(TOP, 8, instances.len() as u32, INSTANCES), 0);
        self.top_at(record, to, instances);
        to
    }

    /// The same where there is memory for it already.
    fn top_at(&mut self, record: usize, to: u64, instances: &[(f32, u32, u64)]) {
        for (i, &(x, number, of)) in instances.iter().enumerate() {
            let rows = [1.0, 0.0, 0.0, x, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0].map(f32::to_bits);
            let mut words = rows.to_vec();
            words.extend([number | 0xff << 24, 0, of as u32, (of >> 32) as u32]);
            self.d.write(INSTANCES + 64 * i as u64, &words);
        }
        // SAFETY: records of the test's.
        unsafe { self.d.rec.build(&[record], &[to], &[]) };
        self.show(to);
    }

    /// The view of a structure, bound to the program.
    fn show(&mut self, at: u64) {
        let mut desc = [0u32; 10];
        (desc[1], desc[4], desc[5]) = (11, at as u32, (at >> 32) as u32);
        let words = records::of_object(false, Name::default(), Some(&desc), records::NOWHERE).expect("a view of a structure");
        assert_eq!(records::structure_of(&words), Some(at));
        let record = self.d.m.of(words);
        self.d.bind(0, 3, record);
        self.d.raise(engine::DISPATCH_MASK);
    }

    fn hits(&mut self) -> Vec<Hit> {
        // SAFETY: the context is as the engine leaves it before a dispatch, and this is its thread.
        unsafe { self.d.rec.dispatch([1, 1, 1], None) };
        let float = |w: &u32| f32::from_bits(*w);
        let hit = |w: &[u32]| Hit { far: float(&w[0]), what: w[1], all: w[2], corners: std::array::from_fn(|c| std::array::from_fn(|i| float(&w[3 + 3 * c + i]))) };
        self.d.results(96).chunks(12).map(hit).collect()
    }
}

/// A triangle over the first ray's place, `x` to the right, `z` away, with its corners in this order.
fn corners(x: f32, z: f32) -> [[f32; 3]; 3] {
    [[x, 0.0, z], [x + 1.0, 0.0, z], [x, 1.0, z]]
}
fn hit(what: u32, z: f32, all: u32, x: f32) -> Hit {
    Hit { far: z + 10.0, what, all, corners: corners(x, z) }
}

#[test]
fn rays_hit_what_the_engine_described() {
    rays_hit_what_was_described();
}

/// The same with the care AMD's driver wants, which changes nothing of what is hit.
#[test]
fn rays_hit_what_the_engine_described_on_a_card_of_amds() {
    use super::super::super::card::{Radeon, TEST_RADEON};
    TEST_RADEON.set(Some(Radeon::Rdna2));
    rays_hit_what_was_described();
}

fn rays_hit_what_was_described() {
    let Some(mut s) = Scene::new() else { return };
    // Nothing is shown, and then something nobody built: rays hit nothing.
    assert_eq!(s.hits(), [MISS; 8]);
    let unbuilt = s.d.r.rays.take(4096).expect("memory for a structure");
    s.show(unbuilt);
    assert_eq!((s.hits(), s.d.r.rays.counts.early.load(Relaxed)), (vec![MISS; 8], 1));
    s.d.quiet();
    let floats = |c: &[[f32; 3]]| c.iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();

    // Plain: two triangles in one geometry, and one in another, moved by a transform of the record's (3 to the right and 1 away).
    let (plain, numbers) = (HIGH + 0x100, HIGH + 0x400);
    s.d.write(plain, &floats(&[corners(0.0, 5.0), corners(2.0, 6.0)].concat()));
    s.d.write(numbers, &[1 << 16, 2 | 3 << 16, 4 | 5 << 16]);
    let moved = s.d.m.of([1.0f32, 0.0, 0.0, 4.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    let first = s.geometry([57, 6], [6, 6], 0, numbers, plain, 12);
    let second = s.geometry([0, 6], [0, 3], moved as u64, 0, plain, 12);
    let flags = ALLOW_UPDATE | ALLOW_COMPACTION | 4;
    let size = s.size_object(SIZES);
    s.d.write(SIZES, &[77, 77]);
    let (a, a_at) = s.record(flags, &[first, second], size);
    // The console's: small corners behind their head (z, y, x in steps), triangles packed in two blocks.
    let small = HIGH + 0x800;
    let head = [1.0f32.to_bits(), 0, (-1f32).to_bits(), 0, 0.5f32.to_bits(), 0.25f32.to_bits(), 1f32.to_bits(), 0];
    let one = |[x, y, z]: [f32; 3]| {
        let n = [((z - 1.0) / 0.5) as u32, (y / 0.25) as u32, (x + 1.0) as u32];
        [n[0] << 8 | n[1] & 0xff, n[2] << 16 | n[1] >> 8]
    };
    s.d.write(small, &head);
    let own: Vec<u32> = [corners(0.0, 3.0), corners(1.0, 4.0)].concat().into_iter().flat_map(one).collect();
    s.d.write(small + 32, &own);
    let packed = HIGH + 0xc04;
    // Two blocks: the numbers of the first begin at 1, those of the second at 4. Triangle 0 from the second, 1 from the first.
    let blocks = [2, 2, 9, 0, 1, 0, 0, 0, 4, 0, 0, 1 << 21 | 1 << 7 | 2 << 14, 1 << 7 | 2 << 14];
    s.d.write(packed, &blocks);
    s.d.write(packed + 52, &[7, 1 | 2 << 16, 3 | 4 << 16, 5]);
    let own = s.geometry([53, 16], [6, 6], 0, packed, small + 32, 8);
    let (b, b_at) = s.record(4, &[own], 0);
    // SAFETY: records of the test's.
    unsafe { s.d.rec.build(&[a, b], &[a_at, b_at], &[0, 0]) };
    s.top(&[(0.0, 1, a_at), (8.0, 2, b_at), (12.0, 3, 0)]);
    let want = [
        hit(10000, 5.0, 3, 0.0),
        hit(10001, 6.0, 3, 2.0),
        // (What is kept is where it lies in its structure: moved by the geometry's transform, not by the instance's.)
        hit(10100, 6.0, 3, 4.0),
        MISS,
        Hit { corners: corners(0.0, 3.0), ..hit(20001, 3.0, 2, 0.0) },
        MISS,
        MISS,
        MISS,
    ];
    // Numbers of the packed ones: block 0 from 1 on: 1, 2, 3 (of 0-based corners 1, 2, 3); block 1 from 4 on.
    let got = s.hits();
    assert_eq!(got[..4], want[..4]);
    assert!(got[4].what / 10000 == 2 && got[4].all == 2, "{:?}", got[4]);
    assert_eq!(got[5..], want[5..]);
    // SAFETY: a program of the test's.
    assert_eq!(unsafe { get::<usize>(s.program + 0x120) }, 1);

    // Its smaller size is where the engine reads it, for the one that can be.
    let size = s.d.memory(SIZES, 2);
    // SAFETY: the record of the test's.
    let whole = unsafe { get::<u64>(a) };
    assert!(size[1] == 0 && size[0] > 0x40 && u64::from(size[0]) <= whole, "{size:?} of {whole}");

    // Moved corners: brought up to date.
    s.d.write(plain, &floats(&corners(0.0, 7.5)));
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[a], &[a_at], &[1]) };
    s.top(&[(0.0, 1, a_at)]);
    let got = s.hits();
    assert_eq!((got[0], got[1], got[2]), (hit(10000, 7.5, 3, 0.0), want[1], hit(10100, 8.5, 3, 4.0)));

    // Made smaller; the first one goes. It can still be brought up to date.
    let small = s.d.r.rays.take(size[0].into()).unwrap();
    // SAFETY: as above.
    unsafe { s.d.rec.make_small(&[a_at], &[small]) };
    s.top(&[(0.0, 4, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (hit(40000, 7.5, 3, 0.0), Hit { what: 40001, ..want[1] }));
    assert!(s.d.r.rays.given_back(a_at, ""));
    (0..8).for_each(|_| s.d.r.frame());
    s.d.write(plain, &floats(&corners(0.0, 2.0)));
    // SAFETY: as above.
    unsafe { s.d.rec.build(&[a], &[small], &[1]) };
    s.top(&[(2.0, 5, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (MISS, hit(50000, 2.0, 3, 0.0)));
    s.d.rec.tell();
    let line = s.d.r.rays.line();
    assert!(line.contains("2 built (0 of the game's files, 0 in place of an update), 2 brought up to date, 4 of instances (6 instances), 1 made smaller; 2 buffers unpacked"), "{line}");

    // Instances the card's builder must not see (it may never come back from them): of a structure that was given back, of memory nothing was
    // built in, of an address that is not ours or in the middle of ours, and one that lies nowhere. The good one behind them is hit.
    let unbuilt = s.d.r.rays.take(0x1000).unwrap();
    s.top(&[(0.0, 1, a_at), (0.0, 2, unbuilt), (0.0, 3, HIGH), (0.0, 4, small + 8), (f32::NAN, 5, small), (2.0, 6, small)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (MISS, hit(60000, 2.0, 3, 0.0)));
    s.d.rec.segment();
    s.d.quiet();
}

/// Corners that are no numbers yet when a structure is built, as those of a body nobody has laid out: what an update makes of them once they are is
/// the card's to say (the API lets it leave them out for good). Built anew they are hit.
#[test]
fn a_structure_built_too_early_is_whole_once_it_is_built_anew() {
    let Some(mut s) = Scene::new() else { return };
    let plain = HIGH + 0x100;
    let laid = |z: f32| [corners(0.0, z), corners(2.0, z)].concat().iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>();
    let own = s.geometry([0, 6], [0, 6], 0, 0, plain, 12);
    for (before, what) in [([f32::NAN; 18].map(f32::to_bits), "no numbers"), ([0; 18], "noughts")] {
        let (a, at) = s.record(ALLOW_UPDATE | 8, &[own], 0);
        s.d.write(plain, &before);
        // SAFETY: records of the test's, here and below.
        unsafe { s.d.rec.build(&[a], &[at], &[0]) };
        s.top(&[(0.0, 1, at)]);
        assert_eq!(s.hits()[..2], [MISS; 2], "{what}");
        s.d.write(plain, &laid(5.0));
        unsafe { s.d.rec.build(&[a], &[at], &[1]) };
        s.top(&[(0.0, 1, at)]);
        let updated = s.hits()[..2].iter().filter(|h| **h != MISS).count();
        println!("built of {what}, then brought up to date: {updated} of 2 triangles are hit");
        unsafe { s.d.rec.build(&[a], &[at], &[0]) };
        s.top(&[(0.0, 1, at)]);
        assert_eq!(s.hits()[..2], [hit(10000, 5.0, 2, 0.0), hit(10001, 5.0, 2, 2.0)], "{what}");
    }
    s.d.rec.segment();
    s.d.quiet();
}

/// Where a structure was given back a structure of instances may lie next. An instance that still names the first is left out then, and the others are
/// hit. (With it the card's builder made a structure in which nothing was hit.)
#[test]
fn an_instance_of_a_structure_of_instances_is_left_out() {
    let Some(mut s) = Scene::new() else { return };
    let plain = HIGH + 0x100;
    s.d.write(plain, &corners(0.0, 5.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    let own = s.geometry([0, 6], [0, 3], 0, 0, plain, 12);
    let (a, at) = s.record(4, &[own], 0);
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[a], &[at], &[0]) };
    let of_instances = s.top(&[(2.0, 1, at)]);
    assert_eq!(s.hits()[1].what, 10000);
    s.top(&[(0.0, 2, of_instances), (2.0, 3, at)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (MISS, hit(30000, 5.0, 1, 0.0)));
    // Of the very one that is built.
    let (record, to) = s.record_of(Inputs::new(TOP, 8, 2, INSTANCES), 0);
    s.top_at(record, to, &[(0.0, 4, to), (2.0, 5, at)]);
    let got = s.hits();
    assert_eq!((got[0], got[1]), (MISS, hit(50000, 5.0, 1, 0.0)));
    s.d.rec.segment();
    s.d.quiet();
}

/// Structures of the game's files get as small as they can: built at their full size, and copied from there to where they stay. The engine has one
/// address for each all the time, and rays hit them at any moment of it.
#[test]
fn structures_of_files_end_up_as_small_as_they_get() {
    files_end_up_small();
}

#[test]
fn structures_of_files_end_up_as_small_as_they_get_on_a_card_of_amds() {
    use super::super::super::card::{Radeon, TEST_RADEON};
    TEST_RADEON.set(Some(Radeon::Rdna2));
    files_end_up_small();
}

fn files_end_up_small() {
    let Some(mut s) = Scene::new() else { return };
    let plain = HIGH + 0x1000;
    let many: Vec<u32> = (0..64).flat_map(|i| corners(0.0, 5.0 + i as f32)).flatten().map(f32::to_bits).collect();
    s.d.write(plain, &many);
    let own = s.geometry([0, 6], [0, 192], 0, 0, plain, 12);
    let file = |s: &mut Scene, flags: u32| {
        let (record, unused) = s.record(flags, &[own], 0);
        s.d.r.rays.given_back(unused, "");
        // SAFETY: a record of the test's.
        let at = unsafe { s.d.r.rays.take_of_file(record + 0x28) }.expect("memory for a structure");
        // SAFETY: as above.
        unsafe { s.d.rec.unpack(&[at], &[record]) };
        at
    };
    // What rays hit in a structure of these instances, which goes at once.
    let shot = |s: &mut Scene, instances: &[(f32, u32, u64)]| {
        let top = s.top(instances);
        let hits = s.hits();
        assert!(s.d.r.rays.given_back(top, ""));
        hits
    };
    let lies = |s: &Scene, at| s.d.r.rays.lies(at).expect("a structure");
    let quiet = s.d.r.rays.used();
    let all: Vec<u64> = (0..6).map(|_| file(&mut s, 4)).collect();
    let moving = file(&mut s, 4 | ALLOW_UPDATE);
    let shown: Vec<_> = all.iter().chain([&moving]).enumerate().map(|(i, &at)| (2.0 * i as f32, i as u32 + 1, at)).collect();
    let want: Vec<_> = (1..=7).map(|n| hit(10000 * n, 5.0, 64, 0.0)).collect();
    let (whole, before) = (lies(&s, moving).1, lies(&s, all[0]));
    assert_eq!(before.1, whole, "nobody knows yet how small it gets");
    // From frame to frame: they are where they were, on the way, and where they stay.
    let mut stages = Vec::new();
    for _ in 0..24 {
        assert_eq!(shot(&mut s, &shown)[..7], want);
        stages.push(lies(&s, all[0]));
        s.d.r.frame();
    }
    stages.dedup();
    let after = stages[stages.len() - 1];
    assert!(stages.len() == 2 && stages[0] == before && after.0 != before.0 && after.1 > 256 && after.1 < whole, "{stages:x?}");
    // One behind the other, and what they took first is free.
    let mut places: Vec<_> = all.iter().map(|&at| lies(&s, at)).collect();
    places.sort_unstable();
    assert!(places.windows(2).all(|w| w[0].0 + w[0].1.next_multiple_of(256) == w[1].0), "{places:x?}");
    assert_eq!(lies(&s, moving), (moving, whole), "one that is brought up to date stays as it is");
    assert_eq!(all.iter().map(|&at| s.d.r.rays.at(at).unwrap().1.unwrap().small).collect::<Vec<_>>(), [true; 6]);
    // Given back at every moment of that: nothing is left behind, and another under the same address is itself.
    for wait in 0..20 {
        let at = file(&mut s, 4);
        for _ in 0..wait {
            assert_eq!(shot(&mut s, &[(0.0, 9, at)])[0], hit(90000, 5.0, 64, 0.0), "{wait}");
            s.d.r.frame();
        }
        assert!(s.d.r.rays.given_back(at, "") && s.d.r.rays.lies(at).is_none());
    }
    assert_eq!(shot(&mut s, &shown)[..7], want);
    for at in all.iter().chain([&moving]) {
        assert!(s.d.r.rays.given_back(*at, ""));
    }
    s.d.rec.segment();
    (0..24).for_each(|_| s.d.r.frame());
    assert_eq!(s.d.r.rays.used(), quiet);
    s.d.quiet();
}

/// A structure of a file: 64 triangles behind each other from `z` on, built by a list that ran.
fn file_of_many(s: &mut Scene, z: f32) -> u64 {
    let plain = HIGH + 0x1000;
    let many: Vec<u32> = (0..64).flat_map(|i| corners(0.0, z + i as f32)).flatten().map(f32::to_bits).collect();
    s.d.write(plain, &many);
    let own = s.geometry([0, 6], [0, 192], 0, 0, plain, 12);
    let (record, unused) = s.record(4, &[own], 0);
    s.d.r.rays.given_back(unused, "");
    // SAFETY: a record of the test's.
    let at = unsafe { s.d.r.rays.take_of_file(record + 0x28) }.expect("memory for a structure");
    // SAFETY: as above.
    unsafe { s.d.rec.unpack(&[at], &[record]) };
    // (It reads the corners when its list runs.)
    s.d.rec.end();
    at
}

/// A structure of instances of two files, which have moved since, and what rays hit in it.
fn top_from_before(s: &mut Scene) -> (Vec<u64>, u64, [Hit; 2]) {
    let mut all = vec![file_of_many(s, 5.0), file_of_many(s, 5.0)];
    let before = s.d.r.rays.lies(all[0]).unwrap();
    let top = s.top(&[(0.0, 1, all[0]), (2.0, 2, all[1])]);
    let want = [hit(10000, 5.0, 64, 0.0), hit(20000, 5.0, 64, 0.0)];
    for n in 0..40 {
        assert_eq!(s.hits()[..2], want, "frame {n}");
        all.push(file_of_many(s, 30.0));
        s.d.r.frame();
    }
    assert_ne!(s.d.r.rays.lies(all[0]).unwrap(), before, "it moved long ago");
    (all, top, want)
}

/// The engine leaves off building one, but its programs go on reading it for a thousand frames: a game in play did so.
#[test]
fn a_structure_of_instances_that_is_read_keeps_the_places_it_names() {
    let Some(mut s) = Scene::new() else { return };
    let quiet = s.d.r.rays.used();
    let (mut all, top, want) = top_from_before(&mut s);
    for n in 0..1000 {
        if n % 10 == 0 {
            assert_eq!(s.hits()[..2], want, "frame {n}");
        }
        if n % 100 == 0 {
            all.push(file_of_many(&mut s, 30.0));
        }
        s.d.r.frame();
    }
    s.d.quiet();
    assert!(s.d.r.whys.lock().unwrap().is_empty());
    s.d.rec.segment();
    all.into_iter().chain([top]).for_each(|at| assert!(s.d.r.rays.given_back(at, "")));
    (0..24).for_each(|_| s.d.r.frame());
    assert_eq!(s.d.r.rays.used(), quiet);
}

/// One that is neither built nor read holds old places back until it is built again by us, which needs a list that builds something, but not for good.
#[test]
fn a_forgotten_structure_of_instances_costs_no_memory_for_good() {
    let Some(mut s) = Scene::new() else { return };
    let (_, _, want) = top_from_before(&mut s);
    let (held, waited) = (s.d.r.rays.used().0, s.d.r.rays.old_most().0);
    assert!(waited > 0);
    (0..500).for_each(|_| s.d.r.frame());
    assert_eq!(s.hits()[..2], want, "read again");
    (0..700).for_each(|_| s.d.r.frame());
    let another = file_of_many(&mut s, 30.0);
    (0..24).for_each(|_| s.d.r.frame());
    s.d.rec.segment();
    assert!(s.d.r.rays.given_back(another, ""));
    (0..24).for_each(|_| s.d.r.frame());
    s.d.quiet();
    assert!(s.d.r.rays.used().0 + waited <= held, "{} and {waited} of {held}", s.d.r.rays.used().0);
}

/// The player stops at the map: nothing is built, nothing moves, and nobody reads it for longer than one is said to be in use. A session in play had it
/// empty 71 times in the first frames after that.
#[test]
fn a_structure_of_instances_is_there_at_once_after_a_long_pause() {
    let Some(mut s) = Scene::new() else { return };
    let (_, _, want) = top_from_before(&mut s);
    (0..2000).for_each(|_| s.d.r.frame());
    for n in 0..200 {
        assert_eq!(s.hits()[..2], want, "frame {n} after it");
        file_of_many(&mut s, 30.0);
        s.d.r.frame();
    }
    s.d.quiet();
    assert!(s.d.r.whys.lock().unwrap().is_empty());
}

/// What did not wait for it is gone, and nothing has moved since: it is built again all the same.
#[test]
fn a_structure_of_instances_that_was_lost_comes_back_though_nothing_moves() {
    let Some(mut s) = Scene::new() else { return };
    let (_, _, want) = top_from_before(&mut s);
    s.d.r.rays.old_at_most(1);
    (0..100).for_each(|_| s.d.r.frame());
    assert_eq!(s.hits()[..2], [MISS; 2]);
    assert_eq!(std::mem::take(&mut *s.d.r.whys.lock().unwrap()).into_keys().collect::<Vec<_>>(), ["a structure of instances from long ago"]);
    s.d.r.rays.old_at_most(256 << 20);
    // (A list that builds something takes it along, and it is shown when the card is through with that.)
    file_of_many(&mut s, 30.0);
    (0..8).for_each(|_| s.d.r.frame());
    assert_eq!(s.hits()[..2], want);
    s.d.quiet();
}

/// The engine gives an address out again: its programs still name it, and there are triangles now.
#[test]
fn rays_do_not_go_through_a_structure_of_triangles() {
    let Some(mut s) = Scene::new() else { return };
    let plain = HIGH + 0x100;
    s.d.write(plain, &corners(0.0, 5.0).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
    let own = s.geometry([0, 6], [0, 3], 0, 0, plain, 12);
    let (a, at) = s.record(4, &[own], 0);
    // SAFETY: a record of the test's.
    unsafe { s.d.rec.build(&[a], &[at], &[0]) };
    let (top, want) = (s.top(&[(0.0, 1, at)]), [hit(10000, 5.0, 1, 0.0), MISS]);
    assert_eq!(s.hits()[..2], want);
    assert!(s.d.r.whys.lock().unwrap().is_empty());
    s.show(at);
    assert!(s.hits().iter().all(|hit| *hit == MISS));
    assert_eq!(std::mem::take(&mut *s.d.r.whys.lock().unwrap()).into_keys().collect::<Vec<_>>(), ["a structure of triangles where a program wants one of instances"]);
    s.show(top);
    assert_eq!(s.hits()[..2], want);
    s.d.quiet();
}

/// Old places wait for one that is read, but not for any number of bytes.
#[test]
fn old_places_do_not_wait_when_they_are_too_many() {
    let Some(mut s) = Scene::new() else { return };
    s.d.r.rays.old_at_most(1);
    let all = [file_of_many(&mut s, 5.0), file_of_many(&mut s, 5.0)];
    s.top(&[(0.0, 1, all[0]), (2.0, 2, all[1])]);
    for _ in 0..40 {
        s.hits();
        // (What moves goes along with what is built.)
        file_of_many(&mut s, 30.0);
        s.d.r.frame();
    }
    assert_eq!(s.hits()[..2], [MISS; 2]);
    let whys = std::mem::take(&mut *s.d.r.whys.lock().unwrap());
    assert_eq!(whys.into_keys().collect::<Vec<_>>(), ["a structure of instances from long ago"]);
    assert!(s.d.r.rays.old_most().1 > 0, "nobody says that they did not wait");
    s.d.quiet();
}

/// A town goes by while the engine's programs read one it no longer builds: a session in play had it empty 20,245 times, as all that had moved since
/// waited for it, and that was too much.
#[test]
fn a_structure_of_instances_that_is_read_for_long_is_built_again_by_us() {
    let Some(mut s) = Scene::new() else { return };
    let quiet = s.d.r.rays.used();
    let (mut all, top, want) = top_from_before(&mut s);
    // (What moves in some 250 frames, and a quarter of what moves in all.)
    s.d.r.rays.old_at_most(512 << 10);
    for n in 0..1000 {
        if n % 4 == 0 {
            all.push(file_of_many(&mut s, 30.0));
        }
        assert_eq!(s.hits()[..2], want, "frame {n}");
        s.d.r.frame();
    }
    s.d.quiet();
    assert!(s.d.r.whys.lock().unwrap().is_empty());
    assert_eq!(s.d.r.rays.old_most().1, 0, "bytes that did not wait");
    // The engine has it built again, at any moment of ours: its own is shown at once.
    for n in 0..90 {
        all.push(file_of_many(&mut s, 30.0));
        if n >= 60 && n % 3 == 0 {
            let x = [0.0, 2.0][n % 2];
            let (record, unused) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
            s.d.r.rays.given_back(unused, "");
            s.top_at(record, top, &[(x, 7, all[0])]);
        }
        if n >= 60 {
            let hits = s.hits();
            assert_eq!(hits[..2], [[hit(70000, 5.0, 64, 0.0), MISS], [MISS, hit(70000, 5.0, 64, 0.0)]][(n - n % 3) % 2], "frame {n}");
        } else {
            assert_eq!(s.hits()[..2], want, "frame {n}");
        }
        s.d.r.frame();
    }
    // It goes while ours may be on its way, and nothing of it stays behind.
    s.d.rec.segment();
    all.into_iter().chain([top]).for_each(|at| assert!(s.d.r.rays.given_back(at, "")));
    (0..24).for_each(|_| s.d.r.frame());
    assert_eq!(s.d.r.rays.used(), quiet);
    s.d.quiet();
}

/// While a world loads the engine shows a structure of instances for hundreds of frames without having it built again. What it names stays where it was
/// then, or nothing of it is shown.
#[test]
fn a_structure_of_instances_finds_files_where_they_were_when_it_was_built() {
    let Some(mut s) = Scene::new() else { return };
    let file = file_of_many;
    let quiet = s.d.r.rays.used();
    let all = [file(&mut s, 5.0), file(&mut s, 5.0)];
    let before = s.d.r.rays.lies(all[0]).unwrap();
    let top = s.top(&[(0.0, 1, all[0]), (2.0, 2, all[1])]);
    let want = [hit(10000, 5.0, 64, 0.0), hit(20000, 5.0, 64, 0.0)];
    let mut others = Vec::new();
    for n in 0..40 {
        assert_eq!(s.hits()[..2], want, "frame {n}");
        others.push(file(&mut s, 30.0));
        s.d.r.frame();
    }
    assert_ne!(s.d.r.rays.lies(all[0]).unwrap(), before, "it moved long ago");
    (0..700).for_each(|_| s.d.r.frame());
    s.d.quiet();
    assert_eq!(s.hits()[..2], want, "after a pause");
    let next = s.top(&[(0.0, 1, all[0]), (2.0, 2, all[1])]);
    assert_eq!(s.hits()[..2], want);
    s.d.rec.segment();
    for at in others.into_iter().chain(all).chain([top, next]) {
        assert!(s.d.r.rays.given_back(at, ""));
    }
    (0..24).for_each(|_| s.d.r.frame());
    assert_eq!(s.d.r.rays.used(), quiet);
    s.d.quiet();
}

impl Scene {
    /// A structure of one of the game's files with 64 triangles, one behind the other from `z` on: its address, and the record it is unpacked from.
    fn of_file(&mut self, z: f32) -> (u64, usize) {
        let plain = HIGH + 0x1000;
        let many: Vec<u32> = (0..64).flat_map(|i| corners(0.0, z + i as f32)).flatten().map(f32::to_bits).collect();
        self.d.write(plain, &many);
        let own = self.geometry([0, 6], [0, 192], 0, 0, plain, 12);
        let (record, unused) = self.record(4, &[own], 0);
        self.d.r.rays.given_back(unused, "");
        // SAFETY: a record of the test's.
        let at = unsafe { self.d.r.rays.take_of_file(record + 0x28) }.expect("memory for a structure");
        self.unpack(at, record);
        (at, record)
    }

    fn unpack(&mut self, at: u64, record: usize) {
        // SAFETY: a record of the test's.
        unsafe { self.d.rec.unpack(&[at], &[record]) };
    }

    /// What was recorded since the last list went is never run: the engine's list began anew.
    fn waste(&mut self) {
        let open = self.d.rec.open.take().expect("a list");
        // SAFETY: a list of the test's.
        unsafe { open.list.Close() }.unwrap();
        self.d.r.lists.waste(open);
        self.d.rec.tracker.forget();
        self.d.rec.worked = false;
    }

    fn lies(&self, at: u64) -> (u64, u64) {
        self.d.r.rays.lies(at).expect("a structure")
    }

    /// Nothing of all that is left behind.
    fn all_back(&mut self, all: &[u64], quiet: (u64, usize)) {
        self.d.rec.segment();
        all.iter().for_each(|&at| assert!(self.d.r.rays.given_back(at, "")));
        (0..24).for_each(|_| self.d.r.frame());
        assert_eq!(self.d.r.rays.used(), quiet);
        self.d.quiet();
    }
}

/// A list that never runs builds nothing, and tells nobody how small it would be: the engine has the structure built again, and that one counts.
#[test]
fn a_file_unpacked_in_a_list_that_never_ran_is_unpacked_again() {
    let Some(mut s) = Scene::new() else { return };
    let quiet = s.d.r.rays.used();
    let (at, record) = s.of_file(5.0);
    let before = s.lies(at);
    s.waste();
    s.unpack(at, record);
    s.d.quiet();
    s.d.rec.end();
    let (tops, top) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    for n in 0..24 {
        s.top_at(tops, top, &[(0.0, 1, at)]);
        assert_eq!(s.hits()[0], hit(10000, 5.0, 64, 0.0), "frame {n}");
        s.d.r.frame();
    }
    assert!(s.lies(at).1 < before.1);
    s.all_back(&[at, top], quiet);
}

/// A copy in a list that never runs is none: the structure stays where it is, and is copied again.
#[test]
fn a_file_moves_only_with_a_list_that_ran() {
    let Some(mut s) = Scene::new() else { return };
    let quiet = s.d.r.rays.used();
    let (at, _) = s.of_file(5.0);
    s.d.rec.end();
    let before = s.lies(at);
    let (tops, top) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    for n in 0..30 {
        s.top_at(tops, top, &[(0.0, 1, at)]);
        s.waste();
        // (Looked at before any ray goes there: in memory nobody wrote the card could be lost.)
        assert_eq!(s.lies(at), before, "frame {n}");
        s.d.r.frame();
    }
    for n in 0..24 {
        s.top_at(tops, top, &[(0.0, 1, at)]);
        assert_eq!(s.hits()[0], hit(10000, 5.0, 64, 0.0), "frame {n}");
        s.d.r.frame();
    }
    assert!(s.lies(at).1 < before.1);
    s.all_back(&[at, top], quiet);
}

/// A structure of instances is as old as the last list that ran and built it: what that one names stays.
#[test]
fn an_old_place_stays_when_the_list_that_would_forget_it_never_ran() {
    let Some(mut s) = Scene::new() else { return };
    let quiet = s.d.r.rays.used();
    let (at, _) = s.of_file(5.0);
    let before = s.lies(at);
    let one = [(0.0, 1, at)];
    let (old, old_at) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    s.top_at(old, old_at, &one);
    assert_eq!(s.hits()[0], hit(10000, 5.0, 64, 0.0));
    let (other, other_at) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    let frames = |s: &mut Scene| {
        for _ in 0..24 {
            s.top_at(other, other_at, &one);
            s.d.rec.end();
            s.d.r.frame();
        }
    };
    frames(&mut s);
    assert!(s.lies(at).1 < before.1, "it has moved");
    let both = s.d.r.rays.used().0;
    s.top_at(old, old_at, &one);
    s.waste();
    frames(&mut s);
    assert_eq!(s.d.r.rays.used().0, both, "the first place is still named");
    s.show(old_at);
    assert_eq!(s.hits()[0], hit(10000, 5.0, 64, 0.0));
    s.top_at(old, old_at, &one);
    assert_eq!(s.hits()[0], hit(10000, 5.0, 64, 0.0));
    frames(&mut s);
    assert_eq!(s.d.r.rays.used().0, both - before.1.next_multiple_of(256));
    s.all_back(&[at, old_at, other_at], quiet);
}

/// Where there is no room for the copy the structure stays as it is and rays hit it there; it moves when there is some.
#[test]
fn a_file_waits_for_room_to_move() {
    let Some(mut s) = Scene::new() else { return };
    let quiet = s.d.r.rays.used();
    let (at, _) = s.of_file(5.0);
    let before = s.lies(at);
    let (tops, top) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    let frames = |s: &mut Scene, count: usize| {
        for n in 0..count {
            s.top_at(tops, top, &[(0.0, 1, at)]);
            assert_eq!(s.hits()[0], hit(10000, 5.0, 64, 0.0), "frame {n}");
            s.d.r.frame();
        }
    };
    // (What was given back above is free again.)
    s.d.rec.end();
    (0..24).for_each(|_| s.d.r.frame());
    let rest = s.d.r.rays.take_the_rest();
    frames(&mut s, 40);
    assert_eq!(s.lies(at), before);
    s.d.r.rays.leave_the_rest(rest);
    frames(&mut s, 100);
    assert!(s.lies(at).1 < before.1);
    s.all_back(&[at, top], quiet);
}

/// `DARNER_PC_RENDER_SMALL_FILES=0`: structures of files lie where their address says, at their full size, as before.
#[test]
fn structures_of_files_stay_as_they_are_built_if_that_is_wanted() {
    let Some(mut s) = Scene::new() else { return };
    let quiet = s.d.r.rays.used();
    s.d.r.rays.files_small.store(false, Relaxed);
    let (at, _) = s.of_file(5.0);
    let before = s.lies(at);
    let (tops, top) = s.record_of(Inputs::new(TOP, 8, 1, INSTANCES), 0);
    for n in 0..24 {
        s.top_at(tops, top, &[(0.0, 1, at)]);
        assert_eq!(s.hits()[0], hit(10000, 5.0, 64, 0.0), "frame {n}");
        s.d.r.frame();
    }
    assert_eq!((before.0, s.lies(at)), (at, before));
    assert!(s.d.r.rays.at(at).unwrap().1.unwrap().flags & ALLOW_COMPACTION == 0);
    s.all_back(&[at, top], quiet);
}

/// Lists of several recorders run one after the other on the card, so their builds work in the same buffer, whichever was recorded first.
#[test]
fn recorders_build_in_one_buffer() {
    two_recorders_build();
}

/// There no more than four builds of a batch run beside each other.
#[test]
fn recorders_build_in_one_buffer_on_a_card_of_amds() {
    use super::super::super::card::{Radeon, TEST_RADEON};
    TEST_RADEON.set(Some(Radeon::Rdna2));
    two_recorders_build();
}

fn two_recorders_build() {
    let Some(mut s) = Scene::new() else { return };
    let mut other = Recorder::new(s.d.r.clone(), s.d.ctx, false, Arc::default()).unwrap();
    let many: Vec<(f32, usize, u64)> = (0..12)
        .map(|i| {
            let (at, z) = (HIGH + 0x1000 * (i + 1), 5.0 + i as f32);
            s.d.write(at, &corners(0.0, z).iter().flatten().map(|f| f.to_bits()).collect::<Vec<_>>());
            let own = s.geometry([0, 6], [0, 3], 0, 0, at, 12);
            let (record, to) = s.record(4, &[own], 0);
            (z, record, to)
        })
        .collect();
    let both = |of: &[(f32, usize, u64)]| -> (Vec<usize>, Vec<u64>) { of.iter().map(|&(_, record, to)| (record, to)).unzip() };
    let (first, second) = (both(&many[..6]), both(&many[6..]));
    // One list is still being recorded while the other is recorded and runs, and while somebody else needs a larger buffer.
    // SAFETY: records of the test's.
    unsafe {
        s.d.rec.build(&first.0, &first.1, &[]);
        other.build(&second.0, &second.1, &[]);
    }
    let counts = &s.d.r.rays.counts;
    assert_eq!((counts.benches.load(Relaxed), counts.bench_bytes.load(Relaxed)), (1, 64 << 20));
    other.end();
    s.d.r.rays.bench((64 << 20) + 1, u64::MAX - 7).unwrap();
    (0..20).for_each(|_| s.d.r.rays.frame());
    s.d.rec.end();
    for three in many.chunks(3) {
        s.top(&[(0.0, 1, three[0].2), (2.0, 2, three[1].2), (4.0, 3, three[2].2)]);
        let seen = s.hits();
        for (i, &(z, ..)) in three.iter().enumerate() {
            assert_eq!(seen[i], hit(10000 * (i as u32 + 1), z, 1, 0.0), "{z}");
        }
    }
    other.segment();
    s.d.rec.segment();
    s.d.quiet();
}
