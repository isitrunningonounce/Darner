use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::super::super::generate::tests::{camera_tilted, camera_turned};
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
    view: fn(f32) -> View,
}

impl Window {
    fn new(each: u32) -> Option<Window> {
        let gpu = Gpu::get()?;
        let mut pass = Pass::new(&gpu.device).unwrap();
        pass.wanted = || PLAIN;
        let texture = || passes::texture(&gpu.device, SIZE, FORMAT).unwrap();
        let (over, under) = (texture(), texture());
        let moves = (0..each).map(|_| moves(&gpu.device, SIZE).unwrap()).collect();
        let w = Window { pass, over, under, markers: Markers::default(), moves, view, gpu };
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
        let (now, before) = ((self.view)(n), (self.view)(n - 1.0));
        let Window { gpu, markers, over, moves, .. } = self;
        // SAFETY: an open list; everything lives until it has run.
        gpu.run(|list| unsafe {
            markers.record(&gpu.device, list, (over, FORMAT), &now, known.then_some(&before), moves, [1, 0]).unwrap();
        });
    }

    fn shown(&mut self, moves: Option<usize>) -> Vec<[u8; 4]> {
        let part = |texture| Part { texture, format: FORMAT, bright: false };
        let laid = Laid { under: part(&self.under), over: Some(part(&self.over)), moves: moves.map(|n| &self.moves[n]), bars: 0.0, white: 0.0 };
        let shot = drawn_laid(&self.gpu, &mut self.pass, Canvas::of(SIZE, None), FORMAT, SIZE, &laid, 0, true);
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
    // (What goes another way than the camera's turn has to have gone it before.)
    w.frame(-1.0, &Interface::of(-1.0, -1.0), false);
    w.frame(0.0, &Interface::of(0.0, 0.0), true);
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

impl Window {
    /// Frames one after the other, and of each: what is off with the signs on their way half a frame before, and what without.
    fn plays(&mut self, frames: std::ops::Range<i32>, of: impl Fn(f32) -> Interface) -> Vec<(i32, usize, usize, usize)> {
        let first = frames.start;
        frames
            .filter_map(|n| {
                self.frame(n as f32, &of(n as f32), n != first);
                let (got, still) = (self.shown(Some(0)), self.shown(None));
                let want = self.plain(&of(n as f32 - 0.5));
                (n != first).then(|| (n, other(&got, &still), other(&got, &want), other(&still, &want)))
            })
            .collect()
    }

    /// What is counted for the log: frames, parts, moved, left, too many.
    fn counted(&self) -> [u32; COUNTS] {
        let books = self.markers.books.as_ref().unwrap();
        let bytes = self.gpu.read_buffer(&books.tally, 0, COUNTS as u64 * 4);
        std::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..][..4].try_into().unwrap()))
    }
}

fn empty() -> Interface {
    Interface(vec![0; (SIZE[0] * SIZE[1]) as usize])
}

/// Two that look alike and cross: each is on its way while it is clear which is which. Where they could be each other both lie where the engine drew
/// them, and never anywhere else.
#[test]
fn two_alike_that_cross_are_never_taken_for_each_other() {
    let Some(mut w) = Window::new(1) else { return };
    let of = |at: f32| {
        let mut all = empty();
        for (x, y) in [(600.0 + at * 30.0, 500.0), (1000.0 - at * 30.0, 540.0)] {
            all.lay([x, y], [30, 30], [255, 160, 40], 255);
        }
        all
    };
    let all = w.plays(0..14, of);
    println!("frame, moved, off, off without it: {all:?}");
    assert!(all.iter().all(|&(_, moved, off, was)| moved == 0 || off < was / 4), "{all:?}");
    assert!(all.iter().filter(|a| a.1 > 0).count() >= 5, "hardly ever on their way: {all:?}");
    let said = w.gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A row of signs that are alike goes on by nearly as much as they lie apart: each comes to lie by where its neighbour was, and is not taken for it.
#[test]
fn a_row_of_alike_is_not_taken_for_its_neighbours() {
    let Some(mut w) = Window::new(1) else { return };
    w.view = |_| view(0.0);
    let of = |at: f32| {
        let mut all = empty();
        (0..4).for_each(|n| all.lay([400.0 + n as f32 * 80.0 + at * 66.0, 500.0], [30, 30], [255, 160, 40], 255));
        all
    };
    let all = w.plays(0..6, of);
    println!("frame, moved, off, off without it: {all:?}");
    assert!(all.iter().all(|&(_, moved, off, was)| moved == 0 || off < was / 4), "{all:?}");
    let said = w.gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// Where a sign turns back it lies where the engine drew it, and so it does when it moves for the first time; before and after it is on its way.
#[test]
fn a_sign_that_turns_back_stays_for_that_picture() {
    let Some(mut w) = Window::new(1) else { return };
    let of = |at: f32| {
        let mut all = empty();
        all.lay([500.0 + 40.0 * (if at > 4.0 { 8.0 - at } else { at }), 300.0], [30, 30], [255, 160, 40], 255);
        all
    };
    let all = w.plays(0..8, of);
    println!("frame, moved, off, off without it: {all:?}");
    for (n, moved, off, was) in all {
        if n == 1 || n == 5 {
            assert_eq!(moved, 0, "frame {n}");
        } else {
            assert!(moved > 0 && off < was / 4, "frame {n}: {off} of {was}");
        }
    }
    // (Parts are counted from the first frame on; the two that stayed were left for a doubt.)
    let counted = w.counted();
    assert_eq!(counted, [8, 8, 5, 2, 0]);
    assert!(line(counted).is_some() && line([300, 900, 0, 0, 0]).is_none());
}

/// What changes in its place does not slide, whichever side of it stands still, while the camera turns: numbers, a bar that fills, lines of text, and
/// a list that scrolls, by a row at once or slowly.
#[test]
fn what_changes_in_its_place_does_not_slide() {
    let Some(mut w) = Window::new(1) else { return };
    let wide = |at: f32| [96.0, 88.0, 92.0, 84.0, 94.0, 86.0, 90.0, 98.0][at as usize % 8];
    let text = |all: &mut Interface, left: f32, y: f32, wide: f32| all.lay([left + (wide / 2.0).floor(), y], [wide as i32, 22], [255; 3], 255);
    type Draws<'a> = (&'a str, Box<dyn Fn(&mut Interface, f32) + 'a>);
    let cases: [Draws; 9] = [
        ("a number, its left side stands", Box::new(|all, at| text(all, 300.0, 200.0, wide(at)))),
        ("a number, its right side stands", Box::new(|all, at| text(all, 400.0 - wide(at), 200.0, wide(at)))),
        ("a number, its middle stands", Box::new(|all, at| text(all, 400.0 - wide(at) / 2.0, 200.0, wide(at)))),
        ("a bar that fills", Box::new(|all, at| text(all, 300.0, 200.0, 200.0 + at * 6.0))),
        ("a bar that fills slowly", Box::new(|all, at| text(all, 300.0, 200.0, 200.0 + at * 2.0))),
        ("a plate that grows to both sides", Box::new(|all, at| text(all, 300.0 - at, 200.0, 200.0 + at * 6.0))),
        ("lines of text", Box::new(|all, at| (0..2).for_each(|n| text(all, 960.0 - 2.0 * wide(at + n as f32), 900.0 + n as f32 * 40.0, 4.0 * wide(at + n as f32))))),
        ("a list that goes on by a row", Box::new(|all, at| (0..5).for_each(|n| text(all, 1500.0, 300.0 + n as f32 * 50.0, 100.0 + (n as f32 + at) % 7.0 * 20.0)))),
        ("a list that scrolls slowly", Box::new(|all, at| (0..5).for_each(|n| text(all, 1500.0, 300.0 + n as f32 * 50.0 - at * 9.0, 100.0 + n as f32 * 20.0)))),
    ];
    for (name, draws) in cases {
        let all = w.plays(0..7, |at| {
            let mut all = empty();
            // (The half frames are not asked for here.)
            draws(&mut all, at.ceil().max(0.0));
            all
        });
        assert!(all.iter().all(|a| a.1 == 0), "{name}: {all:?}");
    }
    let said = w.gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// A sign and the distance written below it go up and down together where the camera looks up or down. That is no list: the camera's turn says so.
#[test]
fn a_sign_and_its_text_are_on_their_way_where_the_camera_looks_up() {
    let Some(mut w) = Window::new(1) else { return };
    const TILT: f32 = 1.5;
    w.view = |at| camera_tilted((at * TILT).to_radians(), DEGREES, 16.0 / 9.0);
    let of = |at: f32| {
        let high = (1.0 - (4.0 - at * TILT).to_radians().tan() / (DEGREES.to_radians() / 2.0).tan()) / 2.0 * SIZE[1] as f32;
        let mut all = empty();
        all.lay([700.0, high], [30, 30], [255, 80, 160], 255);
        all.lay([700.0, high + 80.0], [64, 18], [255; 3], 255);
        all
    };
    let all = w.plays(0..6, of);
    println!("frame, moved, off, off without it: {all:?}");
    assert!(all.iter().all(|&(_, moved, off, was)| moved > 0 && off < was / 4), "{all:?}");
    let said = w.gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// The arrow of a place out of sight turns as it goes along the edge, so its sides do not go the very same way: wider by 4, lower by 4 in a frame.
#[test]
fn an_arrow_that_turns_as_it_goes_is_on_its_way() {
    let Some(mut w) = Window::new(1) else { return };
    let of = |at: f32| {
        let mut all = empty();
        let turned = (at * 4.0).round() as i32;
        all.lay([300.0 + at * 100.0, 300.0 - at * 14.0], [52 + turned, 76 - turned], [255, 160, 40], 255);
        all
    };
    let all = w.plays(0..6, of);
    println!("frame, moved, off, off without it: {all:?}");
    // (What moves for the first time stays.)
    assert!(all[1..].iter().all(|a| a.1 > 0), "{all:?}");
    let said = w.gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}

/// While nothing moves there is nothing to say, and it is looked again soon; only after the first line it is seldom.
#[test]
fn the_log_waits_for_the_first_sign_that_moves() {
    let Some(mut w) = Window::new(1) else { return };
    let of = |at: f32| {
        let mut all = empty();
        all.lay([500.0 + 40.0 * at, 300.0], [30, 30], [255, 160, 40], 255);
        all
    };
    let mut looks = |w: &mut Window, frames: [f32; 4]| {
        for (n, at) in frames.into_iter().enumerate() {
            if n == 2 {
                w.markers.frames = SAID_AFTER[0] - 1;
            }
            w.frame(at, &of(at), true);
        }
        // (The list that copied the counts has run: the next one reads them.)
        assert!(w.markers.counted.is_some());
        w.markers.counted = Some(0);
        w.frame(frames[3], &of(frames[3]), true);
        w.markers.said
    };
    assert_eq!(looks(&mut w, [0.0; 4]), 0);
    assert_eq!(looks(&mut w, [1.0, 2.0, 3.0, 4.0]), 1);
}

/// Where they are not drawn on their way, and that what is known goes then.
#[test]
fn signs_rest_where_they_are_switched_off_or_not_tried() {
    assert_eq!([None, Some("1"), Some("")].map(|set| rests(set, false, false)), [None; 3]);
    assert!(["0", " off "].iter().all(|set| rests(Some(set), false, false).is_some()));
    assert!(rests(None, true, false).is_some() && rests(Some("1"), false, true).is_some());
    let mut markers = Markers { counted: Some(3), frames: 7, ..Default::default() };
    markers.rest();
    assert!(markers.books.is_none() && markers.counted.is_none() && markers.frames == 0);
}
