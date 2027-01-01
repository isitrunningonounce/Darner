use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::super::generate::tests::camera_turned;
use super::super::super::testgpu::{Gpu, committed};
use super::super::tests::{PLAIN, drawn_laid};
use super::super::{Canvas, Laid, Part, Pass};
use super::*;

const SIZE: [u32; 2] = [1920, 1080];
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;
const DEGREES: f32 = 50.0;
/// The camera turns so far in a frame.
const TURN: f32 = 4.5;

/// An interface at a time, in the engine's frames.
struct Interface(Vec<u32>);

impl Interface {
    /// A sign, or something else of this size, with a pattern of its own; it covers all but its corners.
    fn lay(&mut self, [x, y]: [f32; 2], [wide, high]: [i32; 2], colour: [u32; 3], covers: u32) {
        let (left, top) = (x.round() as i32 - wide / 2, y.round() as i32 - high / 2);
        for (i, j) in (0..high).flat_map(|j| (0..wide).map(move |i| (i, j))) {
            let (px, py) = (left + i, top + j);
            let corner = i.min(wide - 1 - i) + j.min(high - 1 - j) < 4;
            if corner || !(0..SIZE[0] as i32).contains(&px) || !(0..SIZE[1] as i32).contains(&py) {
                continue;
            }
            let lit = if (i / 5 + j / 7) % 2 == 0 { 255 } else { 120 };
            let [r, g, b] = colour.map(|c| c * lit / 255 * covers / 255);
            self.0[(py as u32 * SIZE[0] + px as u32) as usize] = r | g << 8 | b << 16 | covers << 24;
        }
    }

    /// `at`: of the signs, `now`: of what has to be as the engine drew it.
    fn of(at: f32, now: f32) -> Interface {
        let mut all = Interface(vec![0; (SIZE[0] * SIZE[1]) as usize]);
        // The map, and what goes on in it.
        all.lay([220.0, 860.0], [280, 260], [60, 90, 70], 200);
        all.lay([220.0 + now * 9.0, 860.0], [20, 20], [255, 255, 255], 255);
        // Texts, one of them another in each frame.
        (0..3).for_each(|n| all.lay([1700.0, 900.0 + n as f32 * 50.0], [240, 22], [255; 3], 255));
        all.lay([1700.0, 60.0], [80 + (now.rem_euclid(3.0) * 40.0) as i32, 24], [90, 255, 90], 255);
        // The middle.
        all.lay([960.0, 540.0], [26, 26], [255; 3], 255);
        // Of the world, far away: two that are alike, nearer to each other than they move, and one that fades.
        for (degrees, colour, covers) in [(6.0, [255, 80, 160], 255.0), (8.5, [255, 80, 160], 255.0), (-16.0, [80, 220, 120], 160.0 + 20.0 * at)] {
            all.lay([world(degrees, at), 400.0], [34, 34], colour, covers as u32);
        }
        // Behind the player: along the edge, against the world.
        all.lay([500.0 - at * 30.0, 200.0 + at * 14.0], [30, 30], [255, 160, 40], 255);
        all
    }
}

/// Where a place so many degrees to the right of the middle at the time nought is seen, at the height of the middle.
fn world(degrees: f32, at: f32) -> f32 {
    let half = (DEGREES.to_radians() / 2.0).tan() * 16.0 / 9.0;
    ((degrees - at * TURN).to_radians().tan() / half + 1.0) / 2.0 * SIZE[0] as f32
}

fn view(at: f32) -> View {
    camera_turned((-at * TURN).to_radians(), DEGREES, 16.0 / 9.0)
}

struct Window {
    gpu: Gpu,
    pass: Pass,
    over: ID3D12Resource,
    under: ID3D12Resource,
    markers: Markers,
    moves: Vec<ID3D12Resource>,
}

impl Window {
    fn new(each: u32) -> Option<Window> {
        let gpu = Gpu::get()?;
        let mut pass = Pass::new(&gpu.device).unwrap();
        pass.wanted = || PLAIN;
        let texture = || passes::texture(&gpu.device, SIZE, FORMAT).unwrap();
        let (over, under) = (texture(), texture());
        let moves = (0..each).map(|_| moves(&gpu.device, SIZE).unwrap()).collect();
        let w = Window { pass, over, under, markers: Markers::default(), moves, gpu };
        w.fill(&w.under, &vec![0xff40_3020; (SIZE[0] * SIZE[1]) as usize]);
        Some(w)
    }

    fn fill(&self, texture: &ID3D12Resource, texels: &[u32]) {
        let (pitch, bytes) = (SIZE[0] * 4, texels.iter().flat_map(|t| t.to_le_bytes()).collect::<Vec<_>>());
        let from = committed(&self.gpu.device, D3D12_HEAP_TYPE_DEFAULT, bytes.len() as u64, D3D12_RESOURCE_FLAG_NONE);
        self.gpu.write_buffer(&from, 0, &bytes);
        self.gpu.copy_rows(texture, &from, FORMAT, SIZE, pitch, true);
    }

    /// The engine has drawn the interface of a frame.
    fn frame(&mut self, n: f32, interface: &Interface, known: bool) {
        self.fill(&self.over, &interface.0);
        let (now, before) = (view(n), view(n - 1.0));
        let Window { gpu, markers, over, moves, .. } = self;
        // SAFETY: an open list; everything lives until it has run.
        gpu.run(|list| unsafe {
            markers.record(&gpu.device, list, (over, FORMAT), &now, known.then_some(&before), moves).unwrap();
        });
    }

    fn shown(&mut self, moves: Option<usize>) -> Vec<[u8; 4]> {
        let part = |texture| Part { texture, format: FORMAT, bright: false };
        let laid = Laid { under: part(&self.under), over: Some(part(&self.over)), moves: moves.map(|n| &self.moves[n]), white: 0.0 };
        let shot = drawn_laid(&self.gpu, &mut self.pass, Canvas::of(SIZE, None), FORMAT, SIZE, &laid);
        shot.rows.chunks(shot.pitch).flat_map(|row| row[..SIZE[0] as usize * 4].chunks_exact(4).map(|t| [t[0], t[1], t[2], t[3]])).collect()
    }

    /// What the window shows of an interface as it is.
    fn plain(&mut self, interface: &Interface) -> Vec<[u8; 4]> {
        self.fill(&self.over, &interface.0);
        self.shown(None)
    }
}

/// How many pixels are not alike. (A fading sign is a little more or less there.)
fn other(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 16)).count()
}

/// What goes with the world is on its way in the pictures between, each in its own part of it; the map, the texts and the middle are as the engine
/// drew them last. At the edges of a sign half a texel may be rounded the other way: that is a row of it.
#[test]
fn signs_are_on_their_way_and_all_else_stays() {
    let Some(mut w) = Window::new(3) else { return };
    w.frame(0.0, &Interface::of(0.0, 0.0), false);
    for n in 1..4 {
        let n = n as f32;
        w.frame(n, &Interface::of(n, n), true);
        let got: Vec<_> = (0..3).map(|i| w.shown(Some(i))).collect();
        let still = w.shown(None);
        for (i, got) in got.iter().enumerate() {
            let want = w.plain(&Interface::of(n - 1.0 + (i + 1) as f32 / 4.0, n));
            let (off, was) = (other(got, &want), other(&still, &want));
            println!("frame {n}, picture {}: {off} pixels are off, {was} without it", i + 1);
            assert!(was > 3000 && off < was / 4, "frame {n}, picture {}: {off} of {was}", i + 1);
        }
    }
    let said = w.gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// Nothing moves where there was nothing before (a cut), where all stands still, and where so much moves that it is no longer a few signs.
#[test]
fn signs_stay_where_nothing_says_how_they_moved() {
    let Some(mut w) = Window::new(1) else { return };
    let many = |n: i32| {
        let mut all = Interface(vec![0; (SIZE[0] * SIZE[1]) as usize]);
        (0..80).for_each(|i| all.lay([100.0 + (i % 10) as f32 * 150.0, 100.0 + (i / 10) as f32 * 100.0 + n as f32 * 12.0], [60, 20], [255, 255, 255], 255));
        all
    };
    let cases = [("a cut", Interface::of(0.0, 0.0), Interface::of(1.0, 1.0), false), ("still", Interface::of(2.0, 2.0), Interface::of(2.0, 2.0), true), ("a list", many(0), many(1), true)];
    for (name, before, now, known) in cases {
        w.frame(0.0, &before, false);
        w.frame(1.0, &now, known);
        let (got, still) = (w.shown(Some(0)), w.shown(None));
        assert_eq!(other(&got, &still), 0, "{name}");
    }
    let said = w.gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}
