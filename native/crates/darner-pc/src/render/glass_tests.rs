//! Draws with the material of a bottle that lacks its numbers, and with others: what light comes through, with the row off and on.
use super::super::super::glass::{NOUGHT, made_whole};
use super::super::super::testgpu::committed;
use super::*;

const BLOCK: u8 = 3;
const TABLE_OF_MATERIAL: u8 = 2;
/// The four programs of such glass, and one that is not. (Here all have the same code.)
const SUMS: [u64; 5] = [0xa781_0462_95be_83b0, 0x15af_7ff0_4863_3380, 0x2cc6_2cb6_a171_9300, 0xc6e6_d280_e4df_fde1, 0x52];
const OTHER: usize = 4;

/// One test at a time has the row.
static ON: Mutex<()> = Mutex::new(());

/// Turns the row as the menu does.
fn ask(on: bool) {
    assert!(crate::rows::set("glass_color", if on { "1" } else { "0" }));
}

/// The title's sum for the light through glass, for eight points in a row, by their own colour and the cosine of the slant they are seen at: the brown of
/// these bottles and something nearly white, each straight on and at 60 degrees; a quarter of white, nearly from the side; (240, 240, 128) of 255 straight
/// on and at 60 degrees; and a little less than a quarter of white, nearly from the side. The material's texture says 1 for the thickness.
const THROUGH: &str = "
    cbuffer Material : register(b128, space1) { float4 m[21]; };
    RWByteAddressBuffer o : register(u4, space1);
    float4 main(float4 at : SV_Position, float4 colour : TEXCOORD0) : SV_Target {
        const float4 all[8] = { float4(0.03, 0.007, 0, 1), float4(0.03, 0.007, 0, 0.5), float4(0.95, 0.95, 0.95, 1), float4(0.95, 0.95, 0.95, 0.5),
            float4(0.25, 0.25, 0.25, 0.02), float4(0.8714, 0.8714, 0.2159, 1), float4(0.8714, 0.8714, 0.2159, 0.5), float4(0.2475, 0.2475, 0.2475, 0.02) };
        uint2 p = uint2(at.xy);
        float3 own = all[p.x & 7].rgb, takes = m[11].rgb * ((own - 1) * m[11].w + 1) + m[12].rgb * (1 - own * m[12].w);
        float slant = all[p.x & 7].w, t = max(0, m[13].w + m[13].x);
        t = max(0, abs(m[14].y) * (min(m[14].x, (m[14].y > 0 ? 1 / slant : slant) * t) - t) + t);
        uint3 c = uint3(saturate(exp2(-1.4427 * takes * t)) * 255 + 0.5);
        o.Store(4 * (p.y * 8 + p.x), c.x | c.y << 8 | c.z << 16 | (m[20].w == 83 ? 0x40000000 : 0));
        return colour; }";
/// All light at each of the eight, and what comes through (red in the lowest byte) with the numbers the bottle lacked. The last tells all seven: with any
/// of them left out it would be another.
const ALL: [u32; 8] = [0x40ff_ffff; 8];
const BROWN: [u32; 8] = [0x4005_021c, 0x4000_0000, 0x40ff_ffff, 0x40ff_ffff, 0x40ff_ffff, 0x4094_ffff, 0x4026_ffff, 0x4025_174c];
/// What does with those of the other model, where the own colour does not count.
const WHOLE: [u32; 8] = [0x4005_0215, 0x4000_0000, 0x4005_0215, 0x4000_0000, 0x4000_0000, 0x4005_0215, 0x4000_0000, 0x4000_0000];
/// The numbers of the copy that are not the title's.
const GIVEN: [(usize, f32); 7] = [(48, 500.0), (49, 1000.0), (50, 800.0), (51, 4.0), (52, 0.005), (56, 0.1), (57, 2.5)];

/// A material of our own that takes nothing and has no thickness. The other numbers are their places.
fn lacking() -> [f32; 84] {
    std::array::from_fn(|i| if NOUGHT.contains(&i) { 0.0 } else { i as f32 })
}

struct Bottles {
    d: Desk,
    /// One for each of [`SUMS`].
    pipelines: [usize; 5],
}

impl Bottles {
    /// A desk that draws one triangle over 8 x 16 points.
    fn new(name: &str) -> Option<Bottles> {
        let code: Vec<_> = [("vs_6_0", PLACES), ("ps_6_0", THROUGH)].iter().map_while(|(profile, source)| compiled(profile, source)).collect();
        let Ok([places, through]) = <[Vec<u8>; 2]>::try_from(code) else { return None };
        let pixel = Data { cbvs: vec![[128, u32::from(TABLE_OF_MATERIAL), 0]], roots: [vec![128], vec![], vec![ROOT_UAV]], ..Data::of(PIXEL) }.written();
        let vertex = Data { words: vec![[0, u32::from(BLOCK), FROM_CONSTANTS, 1]], ..Data::of(VERTEX) }.written();
        let mut programs = vec![(0x51, 1, 0, vertex, places)];
        programs.extend(SUMS.map(|sum| (sum, 2, 0, pixel.clone(), through.clone())));
        let mut d = Desk::new(name, &programs, &SUMS.map(|sum| drawing(3, sum, true)))?;
        let pipelines = [1usize, 2, 3, 4, 5].map(|object| {
            let p = d.m.take(0x40);
            put(p + 0x1d, 0x80u8);
            put(p + 0x38, object);
            p
        });
        let table = d.layout(1, &[], &[], &[(1, 0)]);
        let layout = d.m.take(0x90);
        put(layout + 0x30, table);
        put(layout + 0x50, [TABLE_OF_MATERIAL, 0xff, 0xff, 0xff]);
        put(layout + 0x56, [BLOCK, 2]);
        put(layout + 0x5a, [ROOT_UAV, 1]);
        d.set(at::LAYOUT, layout);
        d.set(Pipe::Graphics.values().3, RESULTS);
        d.set(Pipe::Graphics.values().1, [0u32, 0.5f32.to_bits()]);
        let [colour, depth] = [(28, TARGET), (40, DEPTH)].map(|(format, flags)| api::plain([3, 0, 0, 0, 8, 0, 16, 1 | 1 << 16, format, 1, 0, 0, flags, 0u32], 0));
        let (onto, deep) = (d.onto(0, colour, false, None), d.onto(0, depth, true, None));
        d.set(at::TARGETS, onto);
        d.set(at::TARGET_COUNT, 1u32);
        d.set(at::DEPTH, deep);
        d.set(at::VIEWPORT, [0f32, 0.0, 8.0, 16.0, 0.0, 1.0]);
        d.set(at::TOPOLOGY, 4u8);
        d.write(HIGH, &[-1.0f32, 1.0, 3.0, 1.0, -1.0, -3.0].map(f32::to_bits));
        let corners = d.m.take(0x40);
        put(corners + 0x38, HIGH);
        put(corners + 8, 64u32);
        put(corners + 0xc, 8u16);
        d.set(at::VERTEX, [corners, corners]);
        d.set(at::VERTEX_COUNT, 2u32);
        d.set(at::VERTEX_PLACE, [8u64, 16]);
        Some(Bottles { d, pipelines })
    }

    /// Where material `i` lies: every other one between two multiples of 256, as in the game's files.
    fn place(i: usize) -> u64 {
        HIGH + 0x1000 + 0x200 * i as u64 + 0x50 * (i as u64 % 2)
    }

    /// Draws the `n`th row of the picture with a program and a material of so many bytes.
    fn draw(&mut self, n: usize, program: usize, material: usize, bytes: u32) {
        let (d, n) = (&mut self.d, n as i32);
        d.set(at::PIPELINE, self.pipelines[program]);
        d.constants(1, Self::place(material), bytes);
        d.set(at::SCISSOR, [0, n, 8, 1]);
        d.raise(engine::table_bits(0) | engine::PIPELINE);
        // SAFETY: the context is as the engine leaves it before a draw, and this is its thread.
        unsafe { d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 }) };
    }

    /// What came through at the first so many rows. The list ends with it.
    fn through(&mut self, count: usize) -> Vec<[u32; 8]> {
        self.d.results(8 * count).chunks(8).map(|c| c.try_into().unwrap()).collect()
    }

    fn end(mut self) {
        self.d.rec.segment();
        self.d.r.frame();
        self.d.quiet();
    }
}

/// The copy is the title's material but for seven numbers. Any other material stays as it is.
#[test]
fn a_copy_has_seven_other_numbers_and_the_rest_as_it_was() {
    let bytes = |m: [f32; 84]| -> [u8; 336] { m.map(f32::to_le_bytes).concat().try_into().unwrap() };
    let (mut copy, mut shall) = (bytes(lacking()), lacking());
    GIVEN.iter().for_each(|&(i, v)| shall[i] = v);
    assert!(made_whole(&mut copy) && copy == bytes(shall));
    assert!(!made_whole(&mut copy) && copy == bytes(shall), "it lacks nothing any more");
    let mut other = lacking();
    other[83] = 82.0;
    copy = bytes(other);
    assert!(!made_whole(&mut copy) && copy == bytes(other));
}

#[test]
fn only_the_material_that_lacks_its_numbers_gets_them_and_only_when_asked() {
    let _one = ON.lock().unwrap_or_else(|e| e.into_inner());
    ask(false);
    let Some(mut b) = Bottles::new("bottles") else { return };
    let with = |changes: &[(usize, f32)]| {
        let mut m = lacking();
        changes.iter().for_each(|&(i, v)| m[i] = v);
        m
    };
    let taken = [(48, 500.0), (49, 1000.0), (50, 800.0), (51, 0.0)];
    let whole = [&taken[..], &[(52, 0.005), (56, 0.1), (57, 2.5)]].concat();
    // (The third says what comes through as the title has it.)
    let cases = [
        ("the bottle", 0, ALL, lacking(), 336),
        ("the bottle, by the second program", 1, ALL, lacking(), 336),
        ("the bottle, by the third", 2, ALL, lacking(), 336),
        ("the bottle, by the fourth", 3, ALL, lacking(), 336),
        ("the same material with another program", OTHER, ALL, lacking(), 336),
        ("a longer one that begins alike", 0, ALL, lacking(), 352),
        ("one that has all of it", 0, WHOLE, with(&whole), 336),
        ("something taken and no thickness", 0, ALL, with(&taken), 336),
        ("the same of its own colour", 0, ALL, with(&[(44, 1.0), (45, 1.0), (46, 1.0), (47, 0.0)]), 336),
        ("a thickness alone", 0, ALL, with(&[(52, 0.005)]), 336),
        ("a thickness by its texture alone", 0, ALL, with(&[(55, 0.005)]), 336),
        ("nought for both, and another number elsewhere", 0, ALL, with(&[(60, 60.5)]), 336),
    ];
    for (i, case) in cases.iter().enumerate() {
        b.d.write(Bottles::place(i), &case.3.map(f32::to_bits));
    }
    // (Off again after it was on: nothing of ours is left.)
    for on in [false, true, false] {
        ask(on);
        cases.iter().enumerate().for_each(|(i, case)| b.draw(i, case.1, i, case.4));
        // Those of the four programs that are as long. Off, none is looked at.
        assert_eq!(b.d.rec.glass.len(), if on { 10 } else { 0 });
        for ((i, (what, _, title, m, _)), found) in cases.iter().enumerate().zip(b.through(cases.len())) {
            let shall = if on && i < 4 { BROWN } else { *title };
            assert_eq!(found, shall, "{on}, {what}: {found:08x?}, not {shall:08x?}");
            let mut own = [0f32; 84];
            // SAFETY: as long as a material, and nobody writes it.
            assert!(unsafe { b.d.r.space.read(Bottles::place(i), own.as_mut_ptr().cast(), 336) });
            assert_eq!(own, *m, "{what}: the title's own numbers");
        }
    }
    b.end();
}

/// The row may be turned between two draws, and a material may come again in a list.
#[test]
fn the_row_counts_from_the_next_draw_on_also_in_the_midst_of_a_list() {
    let _one = ON.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut b) = Bottles::new("bottles-again") else { return };
    b.d.write(Bottles::place(0), &lacking().map(f32::to_bits));
    b.d.write(Bottles::place(1), &[&lacking()[..80], &[1.0, 1.0, 1.0, 83.0]].concat().iter().map(|v| v.to_bits()).collect::<Vec<_>>());
    // Whether the row is on, the program and the material, and whether it is brown.
    let draws = [(false, 0, 0, false), (true, 0, 0, true), (true, 0, 0, true), (false, 0, 0, false), (true, OTHER, 0, false), (true, 0, 1, false), (true, 0, 0, true), (false, 0, 1, false), (false, 0, 0, false)];
    for (n, (on, program, material, _)) in draws.into_iter().enumerate() {
        ask(on);
        b.draw(n, program, material, 336);
    }
    ask(false);
    for (n, (found, (.., brown))) in b.through(draws.len()).into_iter().zip(draws).enumerate() {
        assert_eq!(found, if brown { BROWN } else { ALL }, "draw {n}: {found:08x?}");
    }
    b.end();
}

/// What the row costs the processor for each of many draws, and the card for all of them.
#[test]
#[ignore = "a measurement"]
fn what_the_bottles_cost() {
    const DRAWS: usize = 9000;
    let _one = ON.lock().unwrap_or_else(|e| e.into_inner());
    ask(false);
    let Some(Bottles { mut d, pipelines }) = Bottles::new("bottles-cost") else { return };
    // Sixteen materials of glass, half of them the bottle.
    for i in 0..16 {
        let mut m = lacking();
        m[60] += (i % 2 * i) as f32;
        d.write(Bottles::place(i), &m.map(f32::to_bits));
    }
    d.set(at::SCISSOR, [0i32, 0, 1, 1]);
    // (Bound beforehand: each stands for what the engine binds by itself.)
    let materials: Vec<usize> = (0..16)
        .map(|i| {
            d.constants(1, Bottles::place(i), 336);
            // SAFETY: a place in the context.
            unsafe { get::<usize>(d.ctx + at::CONSTANT + 8) }
        })
        .collect();
    let mut queries = None;
    let desc = D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 };
    // SAFETY: plain creations and questions.
    let rate = unsafe {
        d.gpu.device.CreateQueryHeap(&desc, &mut queries).unwrap();
        d.gpu.queue.GetTimestampFrequency().unwrap() as f64
    };
    let queries: ID3D12QueryHeap = queries.unwrap();
    let times = committed(&d.gpu.device, D3D12_HEAP_TYPE_DEFAULT, 16, D3D12_RESOURCE_FLAG_NONE);
    // Every how many draws one is of glass; the others are by a program that is not.
    for (what, every) in [("none of glass", usize::MAX), ("one in 100 of glass", 100), ("all of glass", 1)] {
        let mut took = [vec![], vec![]];
        for turn in 0..64 {
            ask(turn % 2 == 1);
            // SAFETY: as in the tests above; the times are read when the list has run.
            unsafe {
                assert!(d.rec.begin());
                d.rec.list().EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                let since = std::time::Instant::now();
                for n in 0..DRAWS {
                    d.set(at::PIPELINE, pipelines[if n % every == every - 1 { 0 } else { OTHER }]);
                    d.set(at::CONSTANT + 8, materials[n / every % 16]);
                    d.raise(engine::table_bits(0) | engine::PIPELINE);
                    d.rec.draw(Work::Vertices { count: 3, instances: 1, first: 0 });
                }
                let cpu = since.elapsed().as_secs_f64();
                d.rec.list().EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                d.rec.list().ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
                d.rec.segment();
                d.r.frame();
                let t: Vec<u64> = d.gpu.read_buffer(&times, 0, 16).chunks(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
                took[turn % 2].push((cpu * 1e9 / DRAWS as f64, (t[1] - t[0]) as f64 / rate * 1e3));
            }
        }
        for (row, of) in ["off", "on"].iter().zip(took) {
            let (mut cpu, mut card): (Vec<f64>, Vec<f64>) = of.into_iter().unzip();
            [&mut cpu, &mut card].into_iter().for_each(|all| all.sort_by(f64::total_cmp));
            println!("{what}, {row}: {:.0} ns a draw for the processor (from {:.0}), {:.3} ms of the card for {DRAWS} (from {:.3})", cpu[16], cpu[0], card[16], card[0]);
        }
    }
    ask(false);
}
