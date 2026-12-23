use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A pace after some frames of `every` milliseconds, and when the last of them was.
fn steady(every: u64) -> (Pace, Instant) {
    let start = Instant::now();
    let mut pace = Pace::default();
    (0..=20).for_each(|i| pace.frame(start + ms(i * every)));
    (pace, start + ms(20 * every))
}

#[test]
fn a_frame_s_pictures_come_at_even_steps_and_its_own_last() {
    for each in 1..=3 {
        let (mut pace, now) = steady(24);
        pace.plan(now, each, 7);
        assert!(!pace.begins(6, now + ms(1)), "the first is not made yet");
        assert!(pace.begins(7, now + ms(2)));
        let step = ms(24) / (each + 1);
        for k in 1..=each {
            let at = now + ms(2) + step * k;
            assert_eq!(pace.next(), Some(at));
            assert_eq!(pace.due(at - Duration::from_micros(1)), None);
            assert_eq!(pace.due(at), Some(if k == each { One::Real } else { One::Generated(k as usize) }));
        }
        assert!(pace.next().is_none() && !pace.over());
    }
}

#[test]
fn a_card_that_is_late_does_not_put_the_engine_s_own_behind_the_next_frame() {
    for each in 1..=3 {
        let (mut pace, now) = steady(30);
        pace.plan(now, each, 7);
        assert!(pace.begins(0, now + ms(29)));
        let last = pace.waiting.back().unwrap();
        assert!(last.1 == One::Real && last.0 < now + ms(30), "{each}");
    }
}

#[test]
fn late_pictures_are_left_out_but_never_the_engine_s_own() {
    let (mut pace, now) = steady(24);
    pace.plan(now, 3, 1);
    assert!(pace.begins(1, now));
    assert_eq!(pace.due(now + ms(13)), Some(One::Generated(2)));
    assert_eq!(pace.due(now + ms(13)), None);
    assert!(pace.over(), "the next frame comes before it was shown");
    pace.plan(now, 3, 1);
    assert!(pace.begins(1, now));
    assert_eq!(pace.due(now + ms(90)), Some(One::Real));
    assert_eq!((pace.due(now + ms(90)), pace.over()), (None, false));
}

#[test]
fn one_hitch_hardly_changes_the_steps() {
    let (mut pace, now) = steady(20);
    pace.frame(now + ms(5000));
    assert!(pace.every <= ms(90));
    (1..=8).for_each(|i| pace.frame(now + ms(5000 + 20 * i)));
    assert!(pace.every < ms(21) && pace.every >= ms(20));
}

#[test]
fn what_is_asked_for_is_what_the_card_offers_at_the_most() {
    assert_eq!(allowed((3, Generator::Dlss), &Ok(1)), Ok(1));
    assert_eq!(allowed((2, Generator::Dlss), &Ok(3)), Ok(2));
    let none = Err("an old card".to_owned());
    assert_eq!(allowed((0, Generator::Dlss), &none), Ok(0));
    assert_eq!(allowed((1, Generator::Dlss), &none), none);
    assert!(allowed((1, Generator::Later("FSR")), &Ok(3)).is_err());
}

const SAID: Said =
    Said { render: [64, 32], vectors_size: [64, 32], vectors_scale: [1.0; 2], jitter: [0.0; 2], reset: false, planes: [900.0, 0.2], fov: 1.0, inverted: true, vectors_jittered: false };

#[test]
fn inputs_reach_the_present_after_their_list_and_keep_a_reset() {
    let Some(gpu) = crate::render::testgpu::Gpu::get() else { return };
    let one = || texture(&gpu.device, &plain([64, 32], DXGI_FORMAT_R16G16_FLOAT, D3D12_RESOURCE_FLAG_NONE)).unwrap();
    let copies = Arc::new(Copies { depth: one(), vectors: one(), of: [(64, 32, 34); 2] });
    let inputs = |x: f32, reset| Inputs { copies: copies.clone(), said: Said { reset, jitter: [x, 0.0], ..SAID }, view: None, consumed: Default::default() };
    let mut way = Way { pending: Vec::new(), ran: None };
    let x = |i: &Option<Inputs>| i.as_ref().map(|i| (i.said.jitter[0], i.said.reset));
    way.recorded(10, inputs(1.0, true));
    way.recorded(11, inputs(2.0, false));
    way.ran(9);
    assert_eq!(x(&way.ran), None, "another list");
    way.ran(10);
    assert_eq!(x(&way.ran), Some((1.0, true)));
    way.ran(11);
    assert_eq!(x(&way.ran.take()), Some((2.0, true)), "nobody showed the first");
    way.ran(11);
    assert_eq!(x(&way.ran), None);
    (0..50).for_each(|n| way.recorded(n, inputs(0.0, false)));
    assert_eq!(way.pending.len(), 8);
}

fn camera_at(at: [f32; 3], yaw: f32) -> Camera {
    let (s, c) = yaw.sin_cos();
    Camera { matrix: [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [at[0], at[1], at[2], 1.0]], near: 0.2, far: 900.0, degrees: 60.0, aspect: 1.5 }
}

/// For whoever turns a picture.
pub(in super::super) const SAID_SMALL: Said = Said { render: [640, 360], vectors_size: [640, 360], ..SAID };

/// For whoever tries the window with it.
pub(in super::super) const SAID_LARGE: Said = Said { render: [1280, 720], vectors_size: [1280, 720], ..SAID };

pub(in super::super) fn view_at(x: f32) -> View {
    View::of(&camera_at([x, 0.0, 0.0], 0.0), [900.0, 0.2], 60f32.to_radians(), true).unwrap()
}

#[test]
fn a_point_is_where_the_other_camera_sees_it() {
    let fov = 60f32.to_radians();
    let view = |at, yaw| View::of(&camera_at(at, yaw), [900.0, 0.2], fov, true).unwrap();
    let (a, b) = (view([10.0, 2.0, 5.0], 0.1), view([10.5, 2.0, 4.0], 0.15));
    let through = |p: [f64; 4], m: &M4| -> [f64; 4] { std::array::from_fn(|j| (0..4).map(|i| p[i] * m[i][j]).sum()) };
    let flat = |p: [f64; 4]| [p[0] / p[3], p[1] / p[3], p[2] / p[3]];
    let sees = |v: &View, p| flat(through(through(p, &v.from_world), &v.to_clip));
    let point = [12.0, 3.0, -20.0, 1.0];
    let (from, want) = (sees(&a, point), sees(&b, point));
    assert!(from[2] > 0.0 && from[2] < 1.0);
    let got = flat(through([from[0], from[1], from[2], 1.0], &a.to(&b)));
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5), "{got:?} {want:?}");
    // Not the upscaler's camera, or none at all.
    assert!(View::of(&camera_at([0.0; 3], 0.0), [900.0, 0.1], fov, true).is_none());
    assert!(View::of(&camera_at([0.0; 3], 0.0), [900.0, 0.2], fov * 1.1, true).is_none());
    assert!(View::of(&camera_at([f32::NAN; 3], 0.0), [900.0, 0.2], fov, true).is_none());
}
