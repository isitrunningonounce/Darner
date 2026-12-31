//! Who makes the generated pictures, what Streamline is told of a frame, and when it is left alone.
use super::generate::tests::{SAID_LARGE, view_at};
use super::*;

/// For a test whose window nobody sees.
pub(super) static IN_FRONT: AtomicBool = AtomicBool::new(false);

pub(in super::super) fn in_front() {
    IN_FRONT.store(true, Relaxed);
}

const PLAIN: Start = Start { wish: Wish::Auto, nvidia: true, card: Arch::Blackwell, unlocker: false, others: false, wine: false, generates: true, upscaled: true, warp: false, unfinished: false };

#[test]
fn the_row_says_who() {
    assert_eq!([None, Some(""), Some("auto"), Some("x")].map(wish), [Wish::Auto; 4]);
    assert_eq!([Some("ngx"), Some(" NGX\r"), Some("darner")].map(wish), [Wish::Own; 3]);
    assert_eq!([Some("streamline"), Some("SL")].map(wish), [Wish::Streamline; 2]);
}

#[test]
fn it_is_left_when_it_stands_still_again_and_again() {
    let start = Instant::now();
    // The seconds it said so, in players' runs; whether that is too often by the last of them.
    let after = |seconds: &[f64]| {
        let mut late = Late::default();
        let mut when = None;
        for s in seconds {
            late.again(start + Duration::from_secs_f64(*s));
            when = when.or(late.too_often().then_some(*s));
        }
        when
    };
    assert_eq!(after(&[0.0, 48.6, 48.6, 51.4, 51.4, 59.1, 59.1, 62.2, 62.2, 63.8, 63.8]), Some(63.8));
    assert_eq!(after(&[0.0, 1.3, 3.0, 4.4, 6.0, 7.6]), Some(6.0));
    assert_eq!(after(&[0.0, 30.1, 50.1, 55.1, 60.2, 65.2]), Some(65.2));
    // A world is loaded; now and then.
    assert_eq!(after(&[0.0, 0.5, 1.0, 1.6, 2.4, 3.2, 4.1]), None);
    assert_eq!(after(&[0.0, 90.3]), None);
    assert_eq!(after(&[0.0, 20.0, 40.0, 65.0, 85.0, 105.0]), None);
}

#[test]
fn the_log_says_why_there_are_no_pictures() {
    assert_eq!(off_for(0, false, true), "none are wanted now");
    assert_eq!(off_for(1, true, true), "another window is in front");
    assert!(off_for(1, false, false).starts_with("the frame has nothing pictures are made of"));
    assert_eq!(off_for(1, false, true), "the frame's camera is not known");
}

#[test]
fn by_itself_it_is_streamline_on_cards_that_have_it() {
    let ada = Start { card: Arch::Ada, ..PLAIN };
    for start in [PLAIN, ada] {
        assert_eq!(stays_out(&start), None, "{start:?}");
    }
    let older = Start { card: Arch::AmpereTuring, ..PLAIN };
    assert_eq!(stays_out(&Start { unlocker: true, others: true, ..older }), None);
    // Nothing of it is loaded for any of these.
    for start in [
        Start { nvidia: false, card: Arch::Other, ..PLAIN },
        Start { card: Arch::Other, ..PLAIN },
        older,
        Start { unlocker: true, ..older },
        Start { others: true, ..older },
        Start { unlocker: true, ..ada },
        Start { wine: true, ..PLAIN },
        Start { warp: true, ..PLAIN },
        Start { unfinished: true, ..PLAIN },
        Start { generates: false, ..PLAIN },
        Start { upscaled: false, ..PLAIN },
        Start { wish: Wish::Own, ..PLAIN },
    ] {
        assert!(stays_out(&start).is_some(), "{start:?}");
    }
}

#[test]
fn chosen_by_name_it_is_tried_wherever_it_could_be() {
    let named = Start { wish: Wish::Streamline, ..PLAIN };
    for start in [
        named,
        Start { card: Arch::Ada, unlocker: true, ..named },
        Start { card: Arch::AmpereTuring, ..named },
        Start { warp: true, wine: true, ..named },
    ] {
        assert_eq!(stays_out(&start), None, "{start:?}");
    }
    assert!(stays_out(&Start { nvidia: false, ..named }).is_some());
    assert!(stays_out(&Start { generates: false, ..named }).is_some());
    assert!(stays_out(&Start { upscaled: false, ..named }).is_some());
    // It ended the last start: not again and again.
    assert!(stays_out(&Start { unfinished: true, ..named }).is_some_and(|why| why.contains("Pick Streamline again")));
}

#[test]
fn its_first_pictures_come_when_the_world_has_stood_for_a_while() {
    let begin = Instant::now();
    let at = |ms: u64| begin + Duration::from_millis(ms);
    // Frames of 16 ms after a load whose first ones are long.
    let mut calm = Calm::default();
    assert!(!calm.waits());
    assert!([0, 1160, 1380].iter().all(|&ms| !calm.stands(at(ms))) && calm.waits());
    let came = (1..).map(|n| 1380 + 16 * n).find(|&ms| calm.stands(at(ms))).unwrap();
    assert!((4160..4400).contains(&came), "{came}");
    assert!(!calm.waits());
    // It is there from then on: a menu or a long frame does not send it away.
    assert!(calm.stands(at(60_000)) && calm.stands(at(61_000)));
    // A menu between starts it over.
    let mut calm = Calm::default();
    assert!((0..100).all(|n| !calm.stands(at(16 * n))));
    assert!((0..180).all(|n| !calm.stands(at(5000 + 16 * n))));
    assert!(calm.stands(at(8010)));
    // Where every frame is long it comes all the same.
    let mut calm = Calm::default();
    assert_eq!((0..).map(|n| 300 * n).find(|&ms| calm.stands(at(ms))), Some(15_000));
}

#[test]
fn all_of_its_files_have_to_be_there_and_signed() {
    let root = std::env::temp_dir().join(format!("darner-streamline-{}", std::process::id()));
    let (own, models) = (root.join("streamline"), root.join("dlss"));
    std::fs::create_dir_all(&own).unwrap();
    std::fs::create_dir_all(&models).unwrap();
    let put = |folder: &Path, file: &str| std::fs::write(folder.join(file), b"x").unwrap();
    let all = [own.clone(), models.clone()];
    assert!(files(&all, |_| true).unwrap_err().contains(INTERPOSER));
    put(&own, INTERPOSER);
    PLUGINS[..3].iter().for_each(|f| put(&own, f));
    assert!(files(&all, |_| true).unwrap_err().contains("sl.pcl.dll"));
    put(&own, "sl.pcl.dll");
    assert!(files(&all, |_| true).unwrap_err().contains(MODEL));
    put(&models, MODEL);
    assert_eq!(files(&all, |_| true), Ok(own.clone()));
    assert!(files(&all, |f| !f.ends_with("sl.reflex.dll")).unwrap_err().contains("sl.reflex.dll"));
    // Windows does not take these for signed.
    assert!(files(&all, nvidia_files::signed).unwrap_err().contains("not signed"));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn an_end_at_its_first_pictures_or_two_before_them_are_enough() {
    assert_eq!(Tries::read("1 2\n"), Tries { starts: 1, pictures: 2 });
    assert_eq!([Tries::read(""), Tries::read("x")], [Tries::default(); 2]);
    assert!(!Tries { starts: 1, pictures: 0 }.too_many());
    assert!(Tries { starts: 2, pictures: 0 }.too_many() && Tries { starts: 0, pictures: 1 }.too_many());
    // The player's own end is none, and what is on disk says so.
    let folder = std::env::temp_dir().join(format!("darner-streamline-tries-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    remembers_in(&folder);
    let kept = || Tries::read(&std::fs::read_to_string(folder.join("streamline-tries.txt")).unwrap());
    tries(|t| (t.starts, t.pictures) = (1, 1));
    assert!(kept().too_many());
    // A start without it, ended well: what its pictures did is still known, whatever else went wrong is not held against it.
    ended(false);
    assert_eq!(kept(), Tries { starts: 0, pictures: 1 });
    assert!(kept().too_many());
    ended(true);
    assert_eq!(kept(), Tries::default());
    tries(|t| t.pictures = 1);
    picked();
    assert_eq!(kept(), Tries::default());
    *held(&TRIES) = None;
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_frames_constants_are_those_of_our_own_way() {
    let (now, before) = (view_at(1.0), view_at(0.5));
    let said = Said { jitter: [0.25, -0.5], vectors_scale: [-1280.0, 720.0], vectors_size: [1280, 720], inverted: true, vectors_jittered: true, reset: false, ..SAID_LARGE };
    let c = constants(&said, &now, Some(&before));
    assert_eq!((c.jitter_offset, c.mvec_scale), ([0.25, -0.5], [-1.0, 1.0]));
    assert_eq!((c.clip_to_prev_clip, c.prev_clip_to_clip), (single(&now.to(&before)), single(&before.to(&now))));
    assert_ne!(c.clip_to_prev_clip, single(&now.to(&now)));
    assert_eq!((c.camera_view_to_clip, c.camera_pos, c.camera_near, c.camera_far), (single(&now.to_clip), now.axes()[3], now.near, now.far));
    assert_eq!((c.depth_inverted, c.camera_motion_included, c.motion_vectors_jittered, c.reset), (abi::TRUE, abi::TRUE, abi::TRUE, abi::FALSE));
    // Nought is no scale, as for NGX.
    assert_eq!(constants(&Said { vectors_scale: [0.0; 2], ..said }, &now, None).mvec_scale, [1.0 / 1280.0, 1.0 / 720.0]);
    // Nothing before it, or the engine says so.
    assert_eq!(constants(&said, &now, None).reset, abi::TRUE);
    assert_eq!(constants(&Said { reset: true, ..said }, &now, Some(&before)).reset, abi::TRUE);
}

#[test]
fn a_frames_tags_name_their_parts_and_clear_what_is_gone() {
    let mut resources = [16usize, 32, 48, 64].map(|p| abi::Resource::texture(p as *mut c_void, HOME));
    let sizes = [[1280, 720], [1280, 720], [2560, 1440]];
    let of = |all: &[abi::ResourceTag]| all.iter().map(|t| (t.kind, t.extent.width, t.resource.is_null(), t.lifecycle)).collect::<Vec<_>>();
    let until = abi::VALID_UNTIL_PRESENT;
    let whole = abi::Extent::sized([2560, 1440]);
    let (none, plain) = (Had::default(), Had { plain: true, ..Had::default() });
    let mut tags = |now, before| tags(&mut resources, sizes, whole, now, before);
    let two = [(abi::BUFFER_DEPTH, 1280, false, until), (abi::BUFFER_MOTION_VECTORS, 1280, false, until)];
    assert_eq!(of(&tags(none, none)), two);
    assert_eq!(of(&tags(plain, none))[2], (abi::BUFFER_HUDLESS_COLOR, 2560, false, until));
    assert_eq!(of(&tags(none, plain))[2], (abi::BUFFER_HUDLESS_COLOR, 2560, true, until));
    let field = abi::BUFFER_BIDIRECTIONAL_DISTORTION_FIELD;
    let turned = Had { field: Some([1280, 720]), ..none };
    assert_eq!(of(&tags(turned, none))[2], (field, 1280, false, until));
    assert_eq!(of(&tags(plain, Had { plain: true, ..turned }))[3], (field, 2560, true, until));
    assert_eq!(HOME, D3D12_RESOURCE_STATE_COMMON.0 as u32);
}

#[test]
fn black_beside_the_picture_is_named_and_what_comes_after_it() {
    let mut resources = [16usize, 32, 48, 64].map(|p| abi::Resource::texture(p as *mut c_void, HOME));
    let sizes = [[1280, 720], [1280, 720], [2560, 1600]];
    let (part, whole) = (abi::Extent::part([0, 80], [2560, 1440]), abi::Extent::sized([2560, 1600]));
    assert_eq!((part.left, part.top, part.width, part.height), (0, 80, 2560, 1440));
    let (none, bars) = (Had::default(), Had { plain: true, field: None, bars: true });
    let mut of = |shown, now, before| tags(&mut resources, sizes, shown, now, before).iter().skip(2).map(|t| (t.kind, t.extent, t.resource.is_null())).collect::<Vec<_>>();
    // The picture without the interface lies in its texture as in the window.
    assert_eq!(of(part, bars, none), [(abi::BUFFER_HUDLESS_COLOR, part, false), (abi::BUFFER_BACKBUFFER, part, true)]);
    // A window it fills again: all of the buffer, once.
    assert_eq!(of(whole, none, bars), [(abi::BUFFER_HUDLESS_COLOR, whole, true), (abi::BUFFER_BACKBUFFER, whole, true)]);
    assert!(of(whole, none, none).is_empty());
}

#[test]
fn a_full_card_is_a_warning_and_no_failure() {
    assert!(fine(abi::RESULT_OK) && fine(abi::RESULT_WARN_OUT_OF_VRAM));
    assert!(!fine(abi::RESULT_WARN_OUT_OF_VRAM - 1) && !fine(1));
}

#[test]
fn pictures_the_engine_makes_anew_are_seen_once() {
    let [balanced, quality] = [[(1992, 832, 40, 1, 1), (1992, 832, 34, 1, 1)], [(2296, 960, 40, 1, 1), (2296, 960, 34, 1, 1)]];
    let mut pictures = Pictures::default();
    // (The first are no change.)
    assert!(!pictures.change(1, None) && !pictures.change(1, Some(quality)) && !pictures.change(1, Some(quality)));
    // Another size, with and without a new start of the upscaler.
    assert!(pictures.change(2, Some(balanced)) && !pictures.change(2, Some(balanced)));
    assert!(pictures.change(2, Some(quality)) && !pictures.change(2, Some(quality)));
    // The same size anew, and the frames without any that a load has between.
    assert!(pictures.change(3, None) && !pictures.change(3, None) && !pictures.change(3, Some(quality)));
}

#[test]
fn another_window_in_front_holds_it_and_two_presents_bring_it_back() {
    let mut focus = Focus::default();
    assert!(!focus.holds(true));
    assert!(focus.holds(false));
    assert!(focus.holds(true));
    assert!(focus.holds(false) && focus.holds(true));
    assert!(!focus.holds(true) && !focus.holds(true));
}

#[test]
fn fewer_than_asked_for_is_named_whoever_holds_it_back() {
    // The card or its driver makes one to a frame, and it is not told to make more.
    assert_eq!(short(2, 1, None), Some([3, 2]));
    // It is told, and by its own count makes fewer.
    assert_eq!(short(3, 3, Some(1)), Some([4, 2]));
    assert_eq!([short(1, 1, None), short(3, 3, None)], [None, None]);
}

#[test]
fn a_switch_of_windows_in_its_way_is_named() {
    assert_eq!(has(abi::RESULT_OK, "Reflex"), Ok(()));
    let off = has(abi::RESULT_OS_DISABLED_HWS, "DLSS frame generation").unwrap_err();
    assert!(off.contains("Hardware-accelerated GPU scheduling is off") && off.contains("Display > Graphics and restart"), "{off}");
    let other = has(abi::RESULT_ADAPTER_NOT_SUPPORTED, "DLSS frame generation").unwrap_err();
    assert!(other.starts_with("DLSS frame generation is not to be had through it: ") && !other.contains("scheduling"), "{other}");
    // Who left it to Darner hears of the switch, too; of the rest only who chose Streamline.
    let said = [format!("Streamline: {off}"), format!("Streamline: {other}"), String::new()];
    assert_eq!(said.each_ref().map(|why| worth_saying(false, why)), [true, false, false]);
    assert_eq!(said.each_ref().map(|why| worth_saying(true, why)), [true, true, false]);
}

#[test]
fn what_it_shows_is_counted_and_not_what_it_was_told() {
    let mut fewer = Fewer::default();
    // It shows what it was told, or does not say.
    assert!((0..200).all(|_| fewer.came(2, 3) == 2) && (0..200).all(|_| fewer.came(2, 1) == 2) && fewer.came(2, 0) == 2);
    assert_eq!(fewer.holds(), None);
    // It is told 3x and shows 2x. (A hitch is not enough to say so.)
    assert!((1..Fewer::SURE).all(|_| fewer.came(2, 2) == 1) && fewer.holds().is_none());
    assert_eq!((fewer.came(2, 2), fewer.holds()), (1, Some(1)));
    assert_eq!((fewer.came(2, 3), fewer.holds()), (2, None));
    // Another number is another matter, and what it is told counts then too.
    assert!((0..Fewer::SURE).all(|_| fewer.came(3, 2) == 1));
    assert_eq!(fewer.holds(), Some(1));
    assert_eq!((fewer.came(1, 2), fewer.holds()), (1, None));
}

#[test]
fn it_is_asked_again_how_many_it_makes_once_another_number_is_picked() {
    let mut most = Most { number: 0, wanted: 0 };
    assert!(!most.is_open(0) && most.is_open(2), "the first time pictures are wanted");
    most.number = 1;
    assert!([2, 2, 0, 2].iter().all(|&count| !most.is_open(count)), "it did not go, and a pause changes nothing");
    assert!(most.is_open(3) && !most.is_open(3), "another number, once");
    // (Back to what it makes, and up again: the player tries it once more.)
    assert!(!most.is_open(1) && most.is_open(3));
    most.number = 5;
    assert!((0..=5).all(|count| !most.is_open(count)));
    // One it named itself and then refused.
    most = Most { number: 1, wanted: 2 };
    assert!(!most.is_open(2) && most.is_open(4));
}

#[test]
fn without_it_nothing_is_wanted_of_it_and_nothing_changes() {
    assert!(!live() && !has_reflex() && !needs_reflex() && !on() && !is_over());
    assert_eq!((wants(), after_present(), does(), line()), (0, 0, None, None));
    // It cannot be left alone before it is there.
    retire("a test");
    assert!(!is_over());
}

#[test]
fn half_a_second_of_waiting_is_told_however_much_it_complained_before() {
    let failed = "commonEntry.cpp:899[evaluateNGXFeature] [sl.dlss_g] NGX evaluate feature failed 0xbad00001";
    assert_eq!([0, 199, 200, 999, 1000].map(|n| is_told(n, failed)), [true, true, false, false, true]);
    assert!(is_told(5001, "d3d12.cpp:1427[waitCPUFence] Wait on gpu fence timed out after 500ms value 16825"));
}
