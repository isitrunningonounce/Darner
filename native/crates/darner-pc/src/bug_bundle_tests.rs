use super::*;
use crate::render::bundle::{Facts, Picture};

fn noise(bytes: usize) -> Vec<u8> {
    let mut n = 0x2545_f491_u32;
    let mut next = || {
        n ^= n << 13;
        n ^= n >> 17;
        n ^= n << 5;
        n as u8
    };
    (0..bytes).map(|_| next()).collect()
}

fn stage(name: &'static str, bytes: Vec<u8>) -> Stage {
    Stage { name, size: [2, 1], format: 28, copied_as: 27, row: 8, bytes }
}

fn gathered(stages: Vec<Stage>) -> Gathered {
    let eye = Eye { at: [1.0, 2.0, 3.0], pitch: -5.0, heading: 90.0, fov: 50.0 };
    Gathered {
        picture: Some(Picture { size: [4, 2], format: 28, white: 0.0, interface: true, pixels: Pixels::Eight(vec![7; 24]) }),
        upscaler: Some(Facts { render: [2, 1], output: [4, 2], rays: true, camera: Some(eye) }),
        stages,
        notes: vec!["a note of the frame's".into()],
    }
}

fn names() -> Names {
    Names { profile: Some(r"C:\Users\Alice".into()), account: "Alice".into(), computer: "ALICE-PC".into() }
}

fn logs_that_name_them() -> Vec<zip::Entry> {
    vec![("logs/play.log".into(), br"alice on alice-pc at C:\Users\Alice\x, Alicent stays".to_vec())]
}

fn packed(gathered: &Gathered, upscaler: &Second, most: usize) -> (usize, Vec<zip::Entry>) {
    let machine = Machine { rays_wanted: true, settings: "hdr = on\nfolder = C:\\Users\\Alice\\games\n".into(), ..Machine::default() };
    let place = Place { at: Some([10.0, 20.0, 30.0]), clock: Some((9, 7)), weather: Some(0x614a_1f91) };
    let zip = pack(gathered, upscaler, Some(place), &machine, logs_that_name_them(), Vec::new(), &names(), (0, 0), most).unwrap();
    (zip.len(), zip::read(&zip).unwrap())
}

fn entry<'a>(entries: &'a [zip::Entry], name: &str) -> &'a [u8] {
    &entries.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("no {name}")).1
}

fn names_of(entries: &[zip::Entry]) -> Vec<&str> {
    entries.iter().map(|(name, _)| name.as_str()).collect()
}

#[test]
fn the_zip_has_the_frame_and_says_no_name_of_the_player_s_or_the_computer_s() {
    let (color, output) = (noise(16), noise(32));
    let gathered = gathered(vec![stage("color", color.clone()), stage("output", output.clone())]);
    let second = pack_upscaler(&gathered.stages, (0, 0), MOST_BYTES_OF_THE_UPSCALER).unwrap();
    let (_, entries) = packed(&gathered, &second, MOST_BYTES);
    assert_eq!(names_of(&entries), ["picture.png", "scene.txt", "logs/play.log", "summary.txt"]);
    assert!(entry(&entries, "picture.png").starts_with(b"\x89PNG"));
    let given = zip::read(second.zip.as_ref().unwrap()).unwrap();
    assert_eq!(names_of(&given), ["color.bin", "color.json", "output.bin", "output.json"]);
    assert_eq!((entry(&given, "color.bin"), entry(&given, "output.bin")), (&color[..], &output[..]));
    assert_eq!(entry(&given, "color.json"), b"{\"width\":2,\"height\":1,\"dxgi_format\":28,\"copied_as\":27,\"row_bytes\":8}\n");
    assert_eq!(entry(&entries, "logs/play.log"), br"<user> on <computer> at C:\Users\<user>\x, Alicent stays");
    let scene = String::from_utf8_lossy(entry(&entries, "scene.txt")).into_owned();
    let steps = format!("wait 20\ngo bundle 10.000 20.000 28.970 90.00\nclock 9:07\nweather {}\ncamera 1.000 2.000 3.000 -5.00 90.00 50.00\n", replay::weather_name(0x614a_1f91));
    assert!(scene.starts_with(&steps), "{scene}");
    let summary = String::from_utf8_lossy(entry(&entries, "summary.txt")).into_owned();
    for said in ["picture: 4x2, ordinary screen", "upscaler: renders 2x1 for 4x2", "Ray Reconstruction: on\n", "clock: 9:07", "a note of the frame's", "hdr = on", "second zip (-upscaler):\n  color.bin\n"] {
        assert!(summary.contains(said), "{said}: {summary}");
    }
    assert!(!summary.contains("Alice") && summary.contains(r"C:\Users\<user>\games"), "{summary}");
    assert!(!summary.contains("left out"), "{summary}");
}

#[test]
fn what_does_not_fit_is_left_out_and_the_summary_says_so() {
    let most = 4096;
    let stages = vec![stage("color", noise(64)), stage("output", noise(1 << 20))];
    let second = pack_upscaler(&stages, (0, 0), most).unwrap();
    let given = second.zip.as_ref().unwrap();
    assert!(given.len() <= most);
    assert_eq!(names_of(&zip::read(given).unwrap()), ["color.bin", "color.json"]);
    let most = ROOM_FOR_THE_SUMMARY + 4096;
    let mut gathered = gathered(stages);
    gathered.picture = Some(Picture { size: [1024, 512], format: 10, white: 0.0, interface: true, pixels: Pixels::Raw(noise(1 << 20)) });
    let (size, entries) = packed(&gathered, &second, most);
    assert!(size <= most, "{size} of {most}");
    assert_eq!(names_of(&entries), ["scene.txt", "logs/play.log", "summary.txt"]);
    let summary = String::from_utf8_lossy(entry(&entries, "summary.txt")).into_owned();
    assert!(summary.contains("0 MiB:\n  picture.bin\n") && summary.contains("second zip, it may have 160 MiB:\n  output.bin\n"), "{summary}");
}

#[test]
fn a_frame_nothing_came_of_still_makes_a_zip_that_says_why() {
    let gathered = Gathered { notes: vec!["no picture: no frame was shown in time".into()], ..Gathered::default() };
    let second = pack_upscaler(&gathered.stages, (0, 0), MOST_BYTES_OF_THE_UPSCALER).unwrap();
    assert!(second.zip.is_none(), "no upscaler, no second zip");
    let zip = pack(&gathered, &second, None, &Machine::default(), Vec::new(), Vec::new(), &names(), (0, 0), MOST_BYTES).unwrap();
    let entries = zip::read(&zip).unwrap();
    assert_eq!(names_of(&entries), ["scene.txt", "summary.txt"]);
    let summary = String::from_utf8_lossy(entry(&entries, "summary.txt")).into_owned();
    assert!(summary.contains("no frame was shown in time") && summary.contains("place: not known"), "{summary}");
}

#[test]
fn a_frame_that_was_written_down_lies_behind_the_logs() {
    let folder = std::env::temp_dir().join(format!("darner-frame-test-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // Two pixels: one red, one blue.
    let mut bitmap = vec![0u8; 54];
    bitmap[18..22].copy_from_slice(&2u32.to_le_bytes());
    bitmap[22..26].copy_from_slice(&1u32.wrapping_neg().to_le_bytes());
    bitmap.extend([0, 0, 255, 0, 255, 0, 0, 0]);
    assert_eq!(png_of_bitmap(&bitmap), Some(pictures::png([2, 1], &[255, 0, 0, 0, 0, 255])));
    assert_eq!(png_of_bitmap(&bitmap[..60]), None, "one that was cut off");
    for (name, bytes) in [("frame-targets.txt", &b"targets"[..]), ("frame-list.txt", b"draws"), ("frame-targets1.bmp", &bitmap), ("frame-targets3.bmp", &bitmap)] {
        std::fs::write(folder.join(name), bytes).unwrap();
    }
    let files = frame_files(&folder);
    assert_eq!(names_of(&files), ["frame/targets.txt", "frame/list.txt", "frame/targets1.png"]);
    std::fs::remove_dir_all(&folder).unwrap();

    let second = pack_upscaler(&[], (0, 0), MOST_BYTES_OF_THE_UPSCALER).unwrap();
    let zip = pack(&Gathered::default(), &second, None, &Machine::default(), logs_that_name_them(), files, &names(), (0, 0), MOST_BYTES).unwrap();
    let entries = zip::read(&zip).unwrap();
    assert_eq!(names_of(&entries), ["scene.txt", "logs/play.log", "frame/targets.txt", "frame/list.txt", "frame/targets1.png", "summary.txt"]);
    assert_eq!(entry(&entries, "frame/list.txt"), b"draws");
}
