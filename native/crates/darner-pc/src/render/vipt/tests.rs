//! What the light goes by, without a game: which arguments of the engine's ours find, which structures its rays take, and when it stands back. On the
//! card: every pipeline (`--ignored`, a driver takes minutes for them the first time).
use windows::Win32::Graphics::Direct3D12::ID3D12InfoQueue;
use windows::core::Interface;

use super::super::plan::Source;
use super::super::testgpu::Gpu;
use super::places::{Title, bindings, signature};
use super::tracer::JOBS;
use super::*;

/// Every program finds all it reads, for pictures of each size, on a signature whose one parameter without an entry of the engine's is our memory.
#[test]
fn every_program_beside_the_game_s_finds_its_arguments() {
    if !programs::there() {
        return;
    }
    for level in 0..world::SIZES.len() {
        for (title, names) in JOBS {
            let codes: Vec<_> = names.iter().map(|name| programs::code(name, level).unwrap()).collect();
            let (_, plan, ours) = signature(title, &codes).unwrap_or_else(|why| panic!("{names:?}: {why}"));
            let [stage] = &plan.stages[..] else { panic!("one stage") };
            assert!(stage.root_uavs.is_empty(), "nobody else sets our memory");
            let params = stage.srvs.iter().chain(&stage.uavs).map(|run| run.param).chain(stage.cbvs.iter().map(|c| c.param)).chain(stage.raw_srvs.iter().map(|r| r.param));
            assert!(params.into_iter().all(|p| p != ours), "{names:?}");
            // Two entries of one table never stand at one register.
            let mut places: Vec<_> = stage.uavs.iter().flat_map(|run| run.views.iter().map(|v| (run.param, v.0))).collect();
            let many = places.len();
            places.sort_unstable();
            places.dedup();
            assert_eq!(places.len(), many, "{names:?}");
        }
        for name in ["settings", "lampsDrawn", "guides"] {
            assert!(programs::code(name, level).is_ok_and(|code| code.starts_with(b"DXBC")), "{name}");
        }
        assert!(programs::code("nothing of the kind", level).is_err());
    }
    assert_eq!(Title::ALL.len(), JOBS.len());
}

/// A program beside the wrong one of the engine's is refused by name, not given what lies at that register there.
#[test]
fn a_program_beside_the_wrong_one_is_refused() {
    if !programs::there() {
        return;
    }
    let code = |name| programs::code(name, 0).unwrap();
    let why = bindings(&Title::TILES, &[code("gbufferFullA")]).err().expect("the lists of tiles have no surfaces");
    assert!(why.contains("has no place") && why.contains(&format!("{:016x}", Title::TILES.hash)), "{why}");
    // What begins off 16 bytes is only read with the word that says by how much.
    let with = bindings(&Title::MATERIALS, &[code("materials")]).unwrap();
    assert!(with.words.iter().any(|w| w.1 == Source::RawShifts) == !with.raw_srvs.is_empty() || with.raw_srvs.is_empty());
}

#[test]
fn each_of_the_game_s_programs_has_one_part() {
    use places::hash;
    let mut all: Vec<u64> = JOBS.iter().map(|b| b.0.hash).chain(hash::OF_PROBES).chain([hash::SUN_LAST]).chain(hash::MIRROR_TRACES).collect();
    let many = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), many);
    assert!(JOBS.iter().all(|b| knows(b.0.hash)) && knows(hash::SUN_LAST));
    // (Those are only left out.)
    assert!(!hash::OF_PROBES.iter().any(|h| knows(*h)) && !hash::MIRROR_TRACES.iter().any(|h| knows(*h)) && !knows(0));
}

#[test]
fn rays_only_go_through_what_is_built_and_of_now() {
    const STILL: u64 = 0x1000;
    const MOVES: u64 = 0x2000;
    let there = |at: u64| (at == STILL).then_some(7).or((at == MOVES).then_some(8));
    let of = |at, frame| choose(Named { frame: 100, at }, frame, there);
    let both = of([STILL, MOVES], 101).unwrap();
    assert_eq!((both.at, both.instances, both.second), ([STILL, MOVES], [7, 8], true));
    // Without the second, or with the first again, the first stands in for it and is not asked twice.
    for at in [[STILL, 0], [STILL, STILL], [STILL, 0x3000]] {
        let one = of(at, 100).unwrap();
        assert_eq!((one.at, one.instances, one.second), ([STILL; 2], [7; 2], false), "{at:x?}");
    }
    // Nothing near is built, or it is long gone, or nobody named any.
    assert!(of([0, MOVES], 100).is_err_and(|why| why.contains("not built")));
    assert!(of([0x3000, MOVES], 100).is_err_and(|why| why.contains("not built")));
    assert!(of([STILL, MOVES], 100 + BESIDE).is_ok() && of([STILL, MOVES], 101 + BESIDE).is_err_and(|why| why.contains("long gone")));
}

#[test]
fn a_frame_is_ours_only_behind_ray_reconstruction_and_with_room() {
    let here = Here::new();
    let level = 0;
    let begins = |size, frame| here.begins(level, size, frame);
    let quality = [1707, 960];
    assert!(begins(quality, 10).is_err_and(|why| why.contains("Ray Reconstruction")));
    here.pictured(quality, 10, true);
    let first = begins(quality, 11).unwrap();
    assert!(first.anew && first.groups == world::cover(quality));
    here.gathered(11, Ok(()));
    assert!(here.runs(11) && here.runs(12) && here.runs(11 + BESIDE) && !here.runs(12 + BESIDE));
    here.pictured(quality, 11, true);
    assert!(!begins(quality, 12).unwrap().anew);
    here.gathered(12, Ok(()));
    // Another size: what was kept is of the old one.
    here.pictured(quality, 12, true);
    assert!(begins([1280, 720], 13).unwrap().anew);
    // Larger than the memory there is: the game's own light, and nothing of its is left out any more.
    let refused = begins([5120, 2880], 13).err().unwrap();
    assert!(refused.contains("5120 x 2880"), "{refused}");
    here.gathered(13, Err(refused));
    assert!(!here.runs(13));
    // DLSS without it made the last one, or nobody made any for long.
    here.pictured(quality, 14, false);
    assert!(begins(quality, 15).is_err());
    here.pictured(quality, 20, true);
    assert!(begins(quality, 20 + UNSEEN).is_ok() && begins(quality, 21 + UNSEEN).is_err());
    // After a pause what was kept is old.
    here.gathered(28, Ok(()));
    here.pictured(quality, 40, true);
    assert!(begins(quality, 41).unwrap().anew);
}

/// What water mirrors is made where its rays begin, and put where the engine's last pass over it is: of the same frame, or the one recorded beside it.
#[test]
fn water_is_not_put_where_none_was_made() {
    let here = Here::new();
    assert!(!here.has_water(0) && !here.has_water(1));
    here.water_made(7);
    assert!(here.has_water(7) && here.has_water(8) && !here.has_water(9) && !here.has_water(5));
}

/// On, off and on again: what stood before does not count, and the reason is told once and then taken back.
#[test]
fn it_goes_and_comes_back_anew() {
    let here = Here::new();
    let quality = [1707, 960];
    let frame = |n| {
        here.pictured(quality, n, true);
        let begins = here.begins(0, quality, n + 1);
        here.gathered(n + 1, begins.as_ref().map(|_| ()).map_err(Clone::clone));
        begins.unwrap().anew
    };
    assert!(frame(1) && !frame(2));
    // (Off: no reason to tell, and nothing of ours is left out or put anywhere from now on.)
    here.stands_back(String::new());
    assert!(!here.runs(3) && held(&here.why).is_none());
    assert!(frame(3) && !frame(4) && here.runs(5));
    here.stands_back("a reason".into());
    assert_eq!(held(&here.why).as_deref(), Some("a reason"));
    assert!(!here.runs(5) && frame(5) && held(&here.why).is_none());
}

/// Its key is for looking at both in turn, so what it holds stays a while; the menu's Off gives it back at once, as nobody waits for it.
#[test]
fn off_by_the_key_it_can_come_back_at_once() {
    assert_eq!(stays(false, false), Duration::ZERO);
    assert_eq!((stays(false, true), stays(true, false), stays(true, true)), (COMPARES, IDLE, IDLE));
    assert!(COMPARES >= Duration::from_secs(30));
}

/// "VIPT on" is said when its light is on the screen, not when the key goes down; and if it does not come the player hears why.
#[test]
fn the_player_hears_what_came_of_the_key() {
    let here = Here::new();
    let nothing = String::new();
    assert_eq!((here.news(None, false), here.news(Some(&nothing), false)), (None, None));
    let missing = "it needs Ray Reconstruction: turn it on".to_owned();
    assert_eq!(here.news(Some(&missing), false).unwrap(), format!("Path tracing: {missing}"));
    assert!(here.news(None, true).is_some_and(|text| text.contains("refused")));
    here.gathered(2, Ok(()));
    assert_eq!(here.news(None, false).as_deref(), Some(WHOLE));
    here.split.store(true, Relaxed);
    assert_eq!(here.news(None, false).as_deref(), Some(BOTH));
    here.stands_back(String::new());
    assert_eq!(here.news(None, false), None);
}

#[test]
fn dawn_clears_comparison_water_and_history_even_if_night_returns_at_once() {
    let here = Here::new();
    let size = [1712, 960];
    here.open.store(true, Relaxed);
    here.split.store(true, Relaxed);
    here.pictured(size, 10, true);
    assert!(here.begins(0, size, 10).unwrap().anew);
    here.gathered(10, Ok(()));
    here.scenes_said(10, [5, 6]);
    here.water_made(10);
    here.pictured(size, 10, true);
    assert_ne!(here.compared.load(Relaxed), 0);
    assert!(!here.begins(0, size, 11).unwrap().anew);
    here.close_for_day();
    assert_eq!(here.divider(2560), 0);
    assert!(held(&here.named).is_none());
    assert!(!here.has_water(11) && !here.runs(11) && !here.open.load(Relaxed));
    assert!(here.begins(0, size, 11).unwrap().anew);
}

#[test]
fn the_shared_world_stays_off_a_second_queue() {
    assert!(check_queue(true, false, false).is_ok());
    assert!(check_queue(true, false, true).unwrap_err().contains("Split lighting work"));
    let here = Here::new();
    for (parallel, hint) in [(true, "Asynchronous compute"), (false, "one queue")] {
        let why = check_queue(false, parallel, false).unwrap_err().to_owned();
        assert!(why.contains(hint));
        here.stands_back(why.clone());
        assert_eq!(held(&here.why).as_deref(), Some(why.as_str()));
        assert!(here.news(Some(&why), false).unwrap().contains(hint));
        assert!(!here.open.load(Relaxed) && !here.runs(1) && held(&here.tracer).is_none());
    }
}

/// Side by side the engine's probes and mirrors are made as ever: its half of the picture needs them.
#[test]
fn beside_the_game_s_own_light_nothing_is_left_out() {
    let here = Here::new();
    here.pictured([1707, 960], 1, true);
    here.gathered(2, here.begins(0, [1707, 960], 2).map(|_| ()));
    assert!(here.runs(2) && here.leaves_out(2));
    here.split.store(true, Relaxed);
    assert!(here.runs(2) && !here.leaves_out(2));
}

#[test]
fn the_divider_follows_the_tiles_of_a_single_reconstructed_picture() {
    let here = Here::new();
    let render = [1704, 960];
    here.split.store(true, Relaxed);
    here.pictured(render, 1, true);
    assert_eq!(here.divider(2560), 0); // No gather.
    here.gathered(2, Ok(()));
    here.pictured(render, 2, true);
    here.split.store(false, Relaxed); // Menu changed while the picture waited.
    assert_eq!(here.divider(2560), 1274);
    assert_eq!(here.divider(2560), 0); // No stale line on the next present.
    here.pictured(render, 2, true);
    assert_eq!(here.divider(2560), 0);
    here.split.store(true, Relaxed);
    here.pictured(render, 2, false);
    assert_eq!(here.divider(2560), 0);
    here.gathered(3, Ok(()));
    here.pictured([1920, 1080], 3, true);
    assert_eq!(here.divider(3840), 1920);
    here.pictured(render, 100, true);
    assert_eq!(here.divider(2560), 0);
}

/// The game's own clock runs two seconds of ours for each of its minutes and goes over midnight: what is kept stays. A jump lets go of it, until the sky has followed.
#[test]
fn light_of_another_hour_is_let_go() {
    let here = Here::new();
    let quality = [1707, 960];
    here.pictured(quality, 1, true);
    let anew = |n| {
        let begins = here.begins(0, quality, n);
        here.gathered(n, begins.as_ref().map(|_| ()).map_err(Clone::clone));
        begins.unwrap().anew
    };
    assert!(anew(1));
    for (n, (h, m)) in [(2, (23, 58)), (3, (23, 59)), (4, (0, 3)), (5, (0, 4))] {
        here.clock(h, m);
        assert!(!anew(n), "{h}:{m}");
    }
    here.clock(12, 0);
    assert!(anew(6) && !anew(7));
    // (Back in time, too. The sky takes seconds to follow: then it goes again, and at last no more.)
    here.clock(9, 0);
    let at = held(&here.jumped).as_ref().unwrap().at;
    let after = |ms| here.hour_is_new(at + Duration::from_millis(ms));
    assert!(after(0) && !after(100) && after(1600) && !after(3900) && after(15000) && !after(15001) && after(30000));
    assert!(!after(60000) && held(&here.jumped).is_none());
    // Off when the time changed, and on ten seconds later: at once, and then for what is left of them. On after a minute: once.
    for (hour, on, left) in [(20, 10_000, [14_100, 22_100]), (4, 60_000, [0; 2])] {
        here.clock(hour, 0);
        let at = held(&here.jumped).as_ref().unwrap().at;
        let after = |ms| here.hour_is_new(at + Duration::from_millis(ms));
        assert!(after(on) && !after(on + 100));
        assert!(left == [0; 2] || left.iter().all(|&ms| after(ms) && !after(ms + 100)));
        assert!(!after(90_000) && held(&here.jumped).is_none());
    }
}

/// Passes beside the gather go by its size once that stands, and by the most there can be before.
#[test]
fn other_lists_wait_until_the_size_stands() {
    let here = Here::new();
    let quality = [1707, 960];
    here.pictured(quality, 0, true);
    for frame in 0..STANDS {
        assert_eq!(here.groups(0), world::most(0, held(&here.last).size), "frame {frame}");
        here.begins(0, quality, 1).unwrap();
    }
    assert_eq!(here.groups(0), world::cover(quality));
    // (The picture is of another size already.)
    here.pictured([1280, 720], 0, true);
    assert_ne!(here.groups(0), world::cover(quality));
}

/// Off, nothing is held and no recorder looks.
#[test]
fn off_it_is_nothing() {
    assert!(!settings::on() && !open() && !HERE.any.load(Relaxed) && held(&HERE.tracer).is_none());
    assert_eq!((status(), line()), ("Off".into(), String::new()));
}

#[test]
#[ignore = "a driver takes minutes for these programs the first time"]
fn every_pipeline_can_be_made() {
    let Some(gpu) = Gpu::get() else { return };
    if !programs::there() {
        return;
    }
    let level = std::env::var("DARNER_VIPT_LEVEL").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let began = Instant::now();
    let tracer = Tracer::make(&gpu.device, level, &|| false).unwrap();
    println!("made after {} ms", began.elapsed().as_millis());
    assert!(tracer.drawn.is_some() && tracer.world_at() != 0);
    assert!(JOBS.iter().all(|(title, names)| tracer.beside(title.hash).unwrap().runs(&names.iter().map(|n| (*n, [1; 3])).collect::<Vec<_>>()).len() == names.len()));
    // Given up while it is made, it is an error and not half of it.
    assert!(Tracer::make(&gpu.device, level, &|| true).is_err());
    // Turned off while it waits for room, it takes none.
    assert!(world::made(&gpu.device, 1 << 20, &|| true).is_err() && world::made(&gpu.device, 1 << 20, &|| false).is_ok());
    // With `HUSTLER_D3D_DEBUG=1` Direct3D's debug layer looked on.
    println!("the debug layer listens: {}", gpu.device.cast::<ID3D12InfoQueue>().is_ok());
    let said = gpu.complaints();
    assert!(said.is_empty(), "{said:#?}");
}

/// Exercise the real material sort with known and blocked rays in the same pack.
/// A padded third group must not touch the canaries after the last partial pack.
#[test]
#[ignore = "runs the shade pipeline on the card"]
fn shade_keeps_the_ray_index_and_leaves_known_results_alone() {
    use super::tracer::root;
    use windows::Win32::Graphics::Direct3D12::*;
    let Some(gpu) = Gpu::get() else { return };
    if !programs::there() {
        return;
    }
    let t = Tracer::make(&gpu.device, 0, &|| false).unwrap();
    let desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        NumDescriptors: 1,
        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        NodeMask: 0,
    };
    // SAFETY: this signature requires a visible heap. These rays use no textures.
    let heap: ID3D12DescriptorHeap = unsafe { gpu.device.CreateDescriptorHeap(&desc) }.unwrap();
    let put = |at, words: &[u32]| gpu.write_buffer(t.buffer(), at, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    // Standard size in shared.hlsli. A miss with prim = 1 is blocked (no sky).
    const PATHS: u64 = 86_971_520;
    const RAYS: u64 = 234_296_704;
    const FOUND: u64 = RAYS + 64 + (2 << 21) * 8;
    const KNOWN: u32 = 0x1000_0000;
    let one = 1f32.to_bits();
    put(0, &[8, 0, 0, 0, 8, 8]);
    put(128, &[one, 0, 0, one, 0, one, 0, 0, 0, 0, one, 0]);
    put(65536, &[one, u32::MAX, 64, 0]);
    put(PATHS, &[0, 0, 0, 1].repeat(768));
    for (count, stride) in [(1, 2), (31, 3), (64, 1), (255, 7), (256, 2), (299, 5), (512, 17)] {
        let known = |i: u32| i % stride == 1;
        put(RAYS, &[count]);
        put(RAYS + 64, &(0..768).flat_map(|i| [if known(i) { KNOWN } else { 0 }, 0x8000_8000]).collect::<Vec<_>>());
        gpu.write_buffer(t.buffer(), FOUND, &[0xab; 768 * 8]);
        // SAFETY: the tracer owns every buffer and the pipeline until the queue finishes.
        gpu.run(|list| unsafe {
            list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.SetComputeRootSignature(&t.signature);
            list.SetComputeRoot32BitConstants(root::WORDS, 16, [0u32; 16].as_ptr().cast(), 0);
            list.SetComputeRootUnorderedAccessView(root::WORLD, t.world_at());
            list.SetPipelineState(&t.own.shade);
            list.Dispatch(3, 1, 1);
        });
        for (i, result) in gpu.read_buffer(t.buffer(), FOUND, 768 * 8).chunks_exact(8).enumerate() {
            if (i as u32) < count && !known(i as u32) {
                assert_eq!(&result[..6], &[0, 0, 0, 0, 0xe2, 0x6c], "blocked {i}/{count}");
            } else {
                assert_eq!(result, &[0xab; 8], "untouched {i}/{count}");
            }
        }
    }
    let said = gpu.complaints();
    assert!(said.is_empty(), "{said:#?}");
}

/// One blind in an 8 by 8 tile. Moving it through the old 1.2 m cutoff must not turn
/// the lamp over to the game for the whole tile. A nearby opaque fitting still must.
#[test]
#[ignore = "runs the lamp selection shader on the card"]
fn a_blind_is_not_the_lamp_shade() {
    use super::tracer::root;
    use windows::Win32::Graphics::Direct3D12::*;
    let Some(gpu) = Gpu::get() else { return };
    if !programs::there() {
        return;
    }
    let t = Tracer::make(&gpu.device, 0, &|| false).unwrap();
    // The signature requires a visible heap even though this scene uses no textures.
    let desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        NumDescriptors: 1,
        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
        NodeMask: 0,
    };
    // SAFETY: the heap lives through all dispatches.
    let heap: ID3D12DescriptorHeap = unsafe { gpu.device.CreateDescriptorHeap(&desc) }.unwrap();
    // shared.hlsli, standard picture. A fixed camera looking down +Z, frame 8.
    const SUN: u64 = 75_563_008;
    const STUFF: u64 = 301_405_632;
    const READY: u64 = 346_216_128;
    const FIT: u64 = 413_476_032;
    let put = |at, words: &[u32]| gpu.write_buffer(t.buffer(), at, &words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
    let one = 1f32.to_bits();
    let scale = 0.01f32.to_bits();
    put(0, &[8, 0, 0, 0, 8, 8]);
    put(128, &[scale, 0, 0, one, 0, scale, 0, 0, 0, 0, one, 0]);
    put(READY + 16, &[0, 0, one, one, 0, 0]); // a point light
    put(READY + 16384, &[1]);
    let mut args = [0u32; 16];
    args[6] = 6; // lamps and gloss
    args[8] = 100f32.to_bits();
    args[15] = 2;
    let fitted = |distance: f32, thin: u32, coat: u32, outer: u32| {
        put(READY, &[0, 0, (3.0 + distance).to_bits(), 0.01f32.to_bits()]);
        put(65536, &[3f32.to_bits(), u32::MAX, 64, coat]); // a single pixel facing -Z
        put(SUN, &[0x8000_0000 | outer]); // the origin is known, no scene query
        put(STUFF, &[thin]);
        put(FIT, &[0xdead_beef]);
        // SAFETY: the tracer owns the constants' signature, pipeline and buffer through completion.
        gpu.run(|list| unsafe {
            list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.SetComputeRootSignature(&t.signature);
            list.SetComputeRoot32BitConstants(root::WORDS, 16, args.as_ptr().cast(), 0);
            list.SetComputeRootUnorderedAccessView(root::WORLD, t.world_at());
            list.SetPipelineState(&t.own.choose);
            list.Dispatch(1, 1, 1);
        });
        let word = u32::from_le_bytes(gpu.read_buffer(t.buffer(), FIT, 4).try_into().unwrap());
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:#?}");
        assert!(word == u32::MAX || word == 0xffff_ff00, "unexpected lamp list {word:08x}");
        word != u32::MAX
    };
    let thin = 32 << 26;
    assert!(fitted(0.1, 0, 0, 0));
    assert!(!fitted(0.3, 0, 0, 0)); // wall beyond the fitting
    assert!(fitted(0.1, thin, 0x8000_0000, 0)); // glossy coat
    assert!(fitted(0.1, thin, 0, 0x6000_0000)); // person
    for distance in [-1.21, -1.19, 0.1] {
        assert!(!fitted(distance, thin, 0, 0), "blind at {distance} m");
    }
    assert!(!fitted(0.1, thin | 0x0040_0000, 0x8000_0000, 0)); // velvet
    put(READY + 16, &[one, 0, 0, one, 0x3c00_0000, 2]); // a metre-long tube along X
    assert!(fitted(0.1, thin, 0, 0));
}

#[test]
fn mirror_lists_survive_comparison_and_raw_gets_its_format_first() {
    let order = |raw, split| tracer::mirror_jobs(raw, split).iter().map(|(name, groups)| {
        assert_eq!(*groups, [1; 3]);
        *name
    }).collect::<Vec<_>>();
    assert_eq!(order(true, false), ["gleamForm", "noTiles"]);
    assert_eq!(order(true, true), ["gleamForm"]);
    assert_eq!(order(false, false), ["noTiles"]);
    assert!(order(false, true).is_empty());
}

#[test]
#[ignore = "runs both mirror tile programs on the card"]
fn the_raw_format_is_written_before_tiles_are_cleared() {
    use super::super::plan::WordsAt;
    use super::super::testgpu::committed;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS;
    let Some(gpu) = Gpu::get() else { return };
    if !programs::there() {
        return;
    }
    let t = Tracer::make(&gpu.device, 0, &|| false).unwrap();
    let job = t.beside(places::hash::TILES).unwrap();
    let stage = &job.plan.stages[0];
    let words = stage.words.as_ref().unwrap();
    let WordsAt::Constants { param } = words.at else { panic!("the shifts are root constants") };
    let d = &gpu.device;
    let constants = committed(d, D3D12_HEAP_TYPE_DEFAULT, 1024, D3D12_RESOURCE_FLAG_NONE);
    let tiles = committed(d, D3D12_HEAP_TYPE_DEFAULT, 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
    let desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 2, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0,
    };
    // SAFETY: two disjoint 128 byte views of the tile counters, kept until the queue finishes.
    let heap: ID3D12DescriptorHeap = unsafe { d.CreateDescriptorHeap(&desc) }.unwrap();
    // SAFETY: the engine signature indexes both heaps. Neither program samples a texture.
    let samplers: ID3D12DescriptorHeap = unsafe {
        d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, ..desc })
    }.unwrap();
    let stride = unsafe { d.GetDescriptorHandleIncrementSize(desc.Type) } as usize;
    for i in 0..2 {
        let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV { FirstElement: i * 32, NumElements: 32, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
            },
        };
        // SAFETY: one slot of the heap above.
        unsafe {
            let mut slot = heap.GetCPUDescriptorHandleForHeapStart();
            slot.ptr += i as usize * stride;
            d.CreateUnorderedAccessView(&tiles, None, Some(&view), slot);
        }
    }
    let mut cb = [0u32; 172];
    cb[12..14].copy_from_slice(&[1712f32.to_bits(), 960f32.to_bits()]);
    cb[20..22].copy_from_slice(&[856f32.to_bits(), 480f32.to_bits()]);
    cb[168] = 1;
    gpu.write_buffer(&constants, 0, &cb.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>());
    // OFF_GLASS + 232 at the standard size, 24 bytes before the glass data.
    const FORM: u64 = 413_476_032 - (1 << 21) * 32 - 24;
    for (raw, split) in [(true, false), (true, true), (false, false), (false, true)] {
        gpu.write_buffer(&tiles, 0, &[1; 256]);
        gpu.write_buffer(t.buffer(), FORM, &[0; 20]);
        let calls = job.runs(tracer::mirror_jobs(raw, split));
        // SAFETY: all bindings are from this signature, and the same barrier separates the two dispatches as in the recorder.
        gpu.run(|list| unsafe {
            list.SetDescriptorHeaps(&[Some(heap.clone()), Some(samplers.clone())]);
            list.SetComputeRootSignature(&job.signature);
            list.SetComputeRoot32BitConstants(param, words.count, [0u32; 16].as_ptr().cast(), 0);
            list.SetComputeRootUnorderedAccessView(job.world, t.world_at());
            list.SetComputeRootConstantBufferView(stage.cbvs[0].param, constants.GetGPUVirtualAddress());
            for run in &stage.uavs {
                let mut slot = heap.GetGPUDescriptorHandleForHeapStart();
                slot.ptr += u64::from(run.views[0].1.entry == 10) * stride as u64;
                list.SetComputeRootDescriptorTable(run.param, slot);
            }
            for (_, state, _) in &calls {
                list.SetPipelineState(*state);
                list.Dispatch(1, 1, 1);
                tracer::next(list);
            }
        });
        let form = gpu.read_buffer(t.buffer(), FORM, 20);
        let fields = if raw { [1712u32, 960, 1, 0x50543237, 856 | 480 << 16] } else { [0; 5] };
        assert_eq!(form, fields.into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>());
        for counter in gpu.read_buffer(&tiles, 0, 256).chunks_exact(32) {
            assert_eq!(counter[..4], [u8::from(split); 4]);
            assert_eq!(counter[4..], [1; 28]);
        }
        let said = gpu.complaints();
        assert!(said.is_empty(), "{said:#?}");
    }
}

#[test]
fn one_substitute_does_not_count_as_a_new_rr_frame() {
    let here = Here::new();
    let size = [1712, 960];
    here.split.store(true, Relaxed);
    here.gathered(9, Ok(()));
    here.pictured(size, 9, true);
    here.substituted(size, 10, true);
    assert_eq!(here.divider(2560), 0);
    assert_eq!(here.denoised.load(Relaxed), 10);
    assert!(here.begins(0, size, 11).is_ok());
    here.substituted(size, 11, true);
    assert!(here.begins(0, size, 12).is_err());
    here.pictured(size, 12, true);
    here.substituted([1280, 720], 13, true);
    assert!(here.begins(0, [1280, 720], 14).is_err());
    here.pictured(size, 14, true);
    here.substituted(size, 15, false);
    assert!(here.begins(0, size, 16).is_err());
}

#[test]
fn changing_the_source_of_sun_shadows_starts_fresh_once() {
    let here = Here::new();
    let size = [1280, 720];
    here.pictured(size, 10, true);
    for (frame, cast, reset) in [(11, true, true), (12, false, true), (13, false, false), (14, true, true)] {
        here.shadows.store(cast, Relaxed);
        assert_eq!(here.begins(0, size, frame).unwrap().anew, reset);
        here.gathered(frame, Ok(()));
    }
}

/// Every entry ours read or write beside a program of the engine's is one it reads or writes too, or lies in the table all of them share. And both
/// near scenes are where [`super::record`] asks for them.
#[test]
#[ignore = "needs the pack of the game's programs"]
fn the_game_s_programs_have_those_entries_themselves() {
    use super::super::desc::Stage;
    use super::super::pack;
    let file = pack::tests::real();
    let pack = pack::Pack::open(&file).unwrap().with_raw(&file.with_file_name("render.raw.pack"));
    // What only the frame's own table has, which is the same for all of these: the scale of light for the surface of water, which the program that
    // begins its rays does not read, and the map of where waves throw light, whose number is taken down where the materials' are.
    // The optional lamp palette is on that table too. Check the actual entry in a pass that reads it.
    let palette = pack.program(0xc06a_a621_12ff_ba4c, Stage::Compute).unwrap();
    assert!(palette.bindings.raw_srvs.iter().any(|b| (b.slot, b.entry) == (0, 61)));
    const SHARED: [(u64, u8, u32); 4] = [(places::hash::WATER_RAYS[0], 0, 22), (places::hash::WATER_RAYS[1], 0, 22),
        (places::hash::MATERIALS, 0, 93), (places::hash::MATERIALS, 0, 61)];
    let mut missing = Vec::new();
    for title in Title::ALL {
        for hash in [Some(title.hash), pack.has_raw(title.hash, Stage::Compute).then(|| pack::raw_of(title.hash))].into_iter().flatten() {
            let program = pack.program(hash, Stage::Compute).unwrap_or_else(|why| panic!("{hash:016x}: {why}"));
            let b = &program.bindings;
            let mut has: Vec<(u8, u32)> = b.cbvs.iter().map(|c| (c.slot, c.entry)).chain(b.raw_srvs.iter().map(|r| (r.slot, r.entry))).collect();
            has.extend(b.srvs.iter().chain(&b.uavs).map(|v| (v.1.slot, v.1.entry)).chain(b.slot_entries.iter().copied()));
            let of = |(slot, entry)| (title.hash, slot, entry);
            missing.extend(title.entries().filter(|e| !has.contains(e)).map(of).filter(|m| !SHARED.contains(m)).map(|(h, slot, entry)| format!("{h:016x} {slot}:{entry}")));
        }
    }
    assert!(missing.is_empty(), "{missing:?}");
    let rays = pack.program(places::hash::PROBE_TRACE, Stage::Compute).unwrap();
    let scenes: Vec<_> = rays.bindings.structures.iter().map(|s| (s.slot, s.entry)).collect();
    assert_eq!(scenes[..2], [(1, 1), (1, 3)]);
    for left_out in places::hash::OF_PROBES.iter().chain(&places::hash::MIRROR_TRACES) {
        assert!(pack.has(*left_out, Stage::Compute), "{left_out:016x}");
    }
}
