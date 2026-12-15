use super::*;
use crate::dlss::framewarp::tests::test_view;

const POSITION: [f64; 3] = [4200.0, -3000.0, 23.0];
const SIZE: [u32; 2] = [33, 19];
const SCALE: [f32; 2] = [1.0 / 1920.0, -1.0 / 1080.0];

/// Reference independent of the shader matrices. Construct a world ray from
/// the source camera axes and project it onto the destination camera axes.
fn project(from: &View, to: &View, [u, v]: [f64; 2]) -> [f64; 2] {
    let x = (u * 2.0 - 1.0) / from.to_clip[0][0];
    let y = (1.0 - v * 2.0) / from.to_clip[1][1];
    let ray =
        [0, 1, 2].map(|i| x * from.to_world[0][i] + y * from.to_world[1][i] - from.to_world[2][i]);
    let dot = |axis: usize| (0..3).map(|i| ray[i] * to.to_world[axis][i]).sum::<f64>();
    let w = -dot(2);
    [
        0.5 + 0.5 * dot(0) * to.to_clip[0][0] / w,
        0.5 - 0.5 * dot(1) * to.to_clip[1][1] / w,
    ]
}

#[test]
fn rotation_maps_both_directions_in_normalized_uv() {
    let view = test_view(POSITION, 0.0, 0.0);
    let target = test_view(POSITION, 0.019, 0.011);
    let cb = constants(&view, &target, SIZE, SCALE).unwrap();
    assert_eq!(cb.identity, 0);
    let map = |m: &[f32; 16], [u, v]: [f64; 2]| {
        let c = |i: usize| {
            (2.0 * u - 1.0) * f64::from(m[i])
                + (1.0 - 2.0 * v) * f64::from(m[i + 4])
                + f64::from(m[i + 12])
        };
        [0.5 + 0.5 * c(0) / c(3), 0.5 - 0.5 * c(1) / c(3)]
    };
    for uv in [[0.0, 0.0], [0.5, 0.5], [0.95, 0.07], [1.0, 1.0]] {
        let source = map(&cb.target_to_rendered, uv);
        let shown = map(&cb.rendered_to_target, uv);
        let round_trip = map(&cb.rendered_to_target, source);
        for i in 0..2 {
            assert!((source[i] - project(&target, &view, uv)[i]).abs() < 1e-6);
            assert!((shown[i] - project(&view, &target, uv)[i]).abs() < 1e-6);
            assert!((round_trip[i] - uv[i]).abs() < 1e-6);
        }
    }
    let [u, v] = map(&cb.target_to_rendered, [0.5, 0.5]);
    assert!(u > 0.5 && v < 0.5);
    assert_eq!(constants(&view, &view, SIZE, SCALE).unwrap().identity, 1);
}

#[test]
fn rejects_translation_projection_changes_invalid_scale_and_singular_views() {
    let view = test_view(POSITION, 0.0, 0.0);
    let rejected = |target: &View| constants(&view, target, SIZE, SCALE).is_none();
    let mut target = view;
    target.to_world[3][0] += 0.001;
    assert!(rejected(&target));
    let mut target = view;
    target.to_clip[0][0] *= 1.1;
    assert!(rejected(&target));
    let mut target = view;
    target.from_world[0][0] = f64::NAN;
    assert!(rejected(&target));
    assert!(rejected(&test_view(POSITION, 1.5, 0.0)));
    for bad in [0.0, f32::NAN, f32::INFINITY] {
        assert!(constants(&view, &view, SIZE, [1.0, bad]).is_none());
    }
}

#[test]
fn field_extent_and_root_layout() {
    assert_eq!(field_size([65, 37]), Some(SIZE));
    assert_eq!(field_size([1, 1]), Some([1, 1]));
    assert_eq!(field_size([1920, 1080]), Some([960, 540]));
    assert_eq!(field_size([0, 2]), None);
    assert_eq!(field_size([u32::MAX, 2]), None);
    assert_eq!(WORDS, 36);
    assert_eq!(std::mem::offset_of!(Constants, size), 128);
    assert_eq!(std::mem::offset_of!(Constants, identity), 136);
}

#[test]
fn field_shader_compiles() {
    host::compile(SOURCE, s!("main"), s!("cs_5_1")).expect("distortion shader");
}
