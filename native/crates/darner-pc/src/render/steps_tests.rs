use super::super::generate::{plain, texture};
use super::super::testgpu::{Gpu, committed};
use super::*;

#[test]
fn points_of_each_format_are_read() {
    assert_eq!(point(DXGI_FORMAT_R8G8B8A8_UNORM, &[255, 0, 51, 9]), [255.0, 0.0, 51.0]);
    assert_eq!(point(DXGI_FORMAT_R10G10B10A2_UNORM, &(1023u32 | 1023 << 20).to_le_bytes()), [255.0, 0.0, 255.0]);
    // (1, 0 and 3 as halves.)
    let halves: Vec<u8> = [0x3c00u16, 0, 0x4200, 0x3c00].iter().flat_map(|h| h.to_le_bytes()).collect();
    assert_eq!(point(DXGI_FORMAT_R16G16B16A16_FLOAT, &halves), [127.5, 0.0, 191.25]);
    assert_eq!(bytes(DXGI_FORMAT_R32_FLOAT), None);
}

#[test]
fn each_look_counts_alike() {
    assert_eq!(shares(&[vec![1.0, 1.0, 2.0], vec![50.0, 50.0, 100.0]]), (vec![25, 25, 50], 102.0));
    assert_eq!(shares(&[]), (vec![], 0.0));
}

/// Stripes that move to the right: pictures at a third and two thirds of the way, and two that are the same.
#[test]
fn pictures_that_are_alike_are_told_from_even_ones() {
    let Some(gpu) = Gpu::get() else { return };
    const SIZE: [u32; 2] = [640, 360];
    const PITCH: u32 = 640 * 4;
    let format = DXGI_FORMAT_R8G8B8A8_UNORM;
    let upload = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, u64::from(PITCH) * 360, D3D12_RESOURCE_FLAG_NONE);
    let drawn = |shift: u32| {
        let t = texture(&gpu.device, &plain(SIZE, format, D3D12_RESOURCE_FLAG_NONE)).unwrap();
        // (A slope of 64 points up and one down: what changes is as much as the shift.)
        let rows: Vec<u8> = (0..360).flat_map(|_| (0..640u32).flat_map(|x| [((x + 640 - shift) % 128).abs_diff(64) as u8 * 3; 4])).collect();
        gpu.write_buffer(&upload, 0, &rows);
        gpu.copy_rows(&t, &upload, format, SIZE, PITCH, true);
        t
    };
    let mut steps = Steps::default();
    let mut got = Vec::new();
    for made in [[4, 8], [6, 6]] {
        let (first, made, last) = (drawn(0), made.map(drawn), drawn(12));
        steps.frames = EVERY;
        // SAFETY: textures at home that live until the list has run, which `run` waits for.
        gpu.run(|l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &[], &first, [1, 0]) }.is_some()));
        gpu.run(|l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &made, &last, [2, 1]) }.is_some()));
        // SAFETY: as above.
        gpu.run(|l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &made, &last, [3, 1]) }.is_none(), "the card is not through"));
        assert!(steps.looks.is_empty());
        // SAFETY: as above.
        gpu.run(|l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &made, &last, [4, 2]) }.is_none()));
        got.push(shares(&steps.looks).0);
        steps.looks.clear();
    }
    assert!(got[0].iter().all(|s| (31..=36).contains(s)), "{got:?}");
    assert_eq!(got[1], [50, 0, 50]);
    // A frame with nothing made before it ends a look that had begun.
    let one = drawn(0);
    steps.frames = EVERY;
    // SAFETY: as above.
    gpu.run(|l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &[], &one, [5, 4]) }.is_some()));
    // SAFETY: as above.
    gpu.run(|l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &[], &one, [6, 5]) }.is_none()));
    assert!(matches!(steps.now, Now::Waits));
    // On a queue beside the engine's, whose signals begin at one again: what was begun on the other is not waited for.
    let kind = D3D12_COMMAND_LIST_TYPE_COMPUTE;
    let (first, made, last) = (drawn(0), [4, 8].map(drawn), drawn(12));
    (steps.now, steps.frames) = (Now::Whole(2, 5000), EVERY);
    steps.anew();
    assert!(matches!(steps.now, Now::Waits) && steps.frames == 0);
    steps.frames = EVERY;
    // SAFETY: as above.
    gpu.run_as(kind, |l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &[], &first, [1, 0]) }.is_some()));
    // SAFETY: as above.
    gpu.run_as(kind, |l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &made, &last, [2, 1]) }.is_some()));
    // SAFETY: as above.
    gpu.run_as(kind, |l| assert!(unsafe { steps.look(&gpu.device, l, (SIZE, format), &made, &last, [3, 2]) }.is_none()));
    assert!(shares(&steps.looks).0.iter().all(|s| (31..=36).contains(s)), "{:?}", steps.looks);
    let said = gpu.complaints();
    assert!(said.is_empty(), "{}", said.join(" | "));
}
