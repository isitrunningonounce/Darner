use super::*;

/// Figures as a game has them.
fn facts() -> Facts {
    let mut numbers = Figures::of_frames(&(0..3000).map(|i| if i % 97 == 0 { 31.0 } else { 16.4 + (i % 7) as f32 * 0.1 }).collect::<Vec<_>>());
    (numbers.card, numbers.processor, numbers.waiting) = (Some(97.0), Some([41.0, 55.0]), 12);
    let mut held = [0.0; KINDS];
    for (on, us) in [(On::Card, 5200.0), (On::Screen, 900.0), (On::Lists, 700.0), (On::Buffers, 610.0), (On::Pages, 90.0), (On::Heaps, 20.0)] {
        held[on as usize] = us;
    }
    let gb = |n: f64| (n * f64::from(1 << 30)) as u64;
    Facts {
        numbers,
        size: [2560, 1440],
        model: "Xbox Series X",
        build: "v2026.12.23.01",
        made: Made { output: [2560, 1440], upscaler: Some(("DLSS", [1704, 960])), neural: false, hdr: true, reflex: 1, rays: true, paths: None, reconstruction: State::Off, fsr_version: None, fg_version: None, antilag2: None },
        each: Some(Each { draws: 5312.0, late: 0.0, held }),
        reflex: Some(37.4),
        pipelines: 8421,
        card: Some([[gb(8.6), gb(11.0)], [gb(0.7), gb(15.6)]]),
        kept: Kept { files: gb(4.1), later: 0, free: gb(0.3), drawn: gb(1.7), buffers: gb(1.9) },
        memory: Some(Memory { game: gb(9.4), committed: gb(14.2), free: gb(12.6), all: gb(31.2), left: gb(30.1) }),
        warm: Some(("64 °C".into(), temps::Heat::Normal)),
        lanes: None,
        specs: ["CPU Ryzen 7 7800X3D 8-Core", "CPU 4.85 GHz  16 threads", "RAM 31 GB  6000 MT/s  2 sticks", "GPU GeForce RTX 5070  12 GB"].map(str::to_owned).to_vec(),
        graphs: std::array::from_fn(|g| (0..HISTORY).map(|i| 0.55 + 0.2 * ((i + g * 30) as f32 / 17.0).sin()).collect()),
        cost: 12.0,
    }
}

fn values(rows: &[Row]) -> Vec<(&str, &str)> {
    rows.iter().filter_map(|r| if let Row::Metric { label, value, .. } = r { Some((*label, value.as_str())) } else { None }).collect()
}

#[test]
fn fsr_says_its_versions_and_the_others_none() {
    let mut facts = facts();
    assert_eq!((facts.upscaler(), facts.generation().is_none()), ("DLSS".to_owned(), true));
    facts.made.fsr_version = Some("4.1.2".to_owned());
    assert_eq!(facts.upscaler(), "DLSS", "FSR was there before it");
    facts.made.upscaler = Some(("FSR", [1704, 960]));
    facts.made.fg_version = Some("3.1.6".to_owned());
    assert_eq!((facts.upscaler(), facts.generation().is_some()), ("FSR 4.1.2".to_owned(), true));
}

#[test]
fn dlss_5_is_named_while_it_works() {
    let mut facts = facts();
    facts.made.neural = true;
    assert_eq!(facts.upscaler(), "DLSS 5");
    facts.made.reconstruction = State::Makes;
    let look = Look::default();
    for rows in [facts.stats(&look).rows, facts.glance(&look).rows] {
        assert!(values(&rows).contains(&("Upscaler", "DLSS 5 + RR")));
    }
    // Beside another upscaler, or none, both are named.
    facts.made.upscaler = Some(("XeSS", [1704, 960]));
    assert_eq!(facts.upscaler(), "XeSS + DLSS 5");
    facts.made.upscaler = None;
    assert_eq!(facts.upscaler(), "Title's own + DLSS 5");
}

#[test]
fn f3_shows_all_or_nothing() {
    assert_eq!([NOTHING, SMALL, MEDIUM, ALL].map(shown_or_not), [ALL, NOTHING, NOTHING, NOTHING]);
}

#[test]
fn f9_goes_through_every_size() {
    assert_eq!([NOTHING, SMALL, MEDIUM, ALL].map(next_size), [SMALL, MEDIUM, ALL, NOTHING]);
    // The menu's values, by their places in its row, and what a player may write.
    assert_eq!(["0", "mini", "1", "large"].map(size_named), [NOTHING, SMALL, MEDIUM, ALL]);
    assert_eq!(["", " Off ", "simple", "medium", "FULL"].map(size_named), [NOTHING, NOTHING, SMALL, MEDIUM, ALL]);
}

/// The medium panel is read while playing: how fast it runs, what is full, what makes the picture.
#[test]
fn the_medium_one_has_what_one_looks_at_most() {
    let mut facts = facts();
    let look = Look::default();
    let of = facts.glance(&look);
    let meters = |of: &Stats| -> Vec<_> {
        of.rows.iter().filter_map(|r| if let Row::Meter { label, value, part, warn } = r { Some((*label, value.clone(), (part * 100.0).round() as u32, *warn)) } else { None }).collect()
    };
    let said = |label, value: &str, part, warn| (label, value.to_owned(), part, warn);
    assert_eq!(meters(&of), [said("GPU", "97%", 97, false), said("VRAM", "8.6 / 11.0 GB", 78, false), said("CPU", "55%", 55, false), said("RAM", "18.6 / 31 GB", 60, false)]);
    assert_eq!(values(&of.rows), [("1% low", "32 FPS"), ("Longest", "31 ms"), ("Upscaler", "DLSS"), ("Output", "2560 \u{d7} 1440"), ("Shaders", "12 queued")]);
    assert!(of.graphs.is_none() && of.below.is_empty());
    let gb = |n: f64| (n * f64::from(1 << 30)) as u64;
    facts.card = Some([[gb(10.8), gb(11.0)], [0, gb(8.0)]]);
    assert!(meters(&facts.glance(&look))[1].3, "a full card");
    // Nothing known: no meters, no two lines after another.
    let none = Facts::default().glance(&look);
    assert!(meters(&none).is_empty() && none.rows.windows(2).all(|two| two != [Row::Divider, Row::Divider]));
}

#[test]
fn the_upscaler_s_line_says_what_ray_reconstruction_does() {
    let mut facts = facts();
    let mut line = |state, upscaler| {
        (facts.made.reconstruction, facts.made.upscaler) = (state, upscaler);
        let rows = facts.stats(&Look::default()).rows;
        rows.iter().find_map(|r| if let Row::Metric { label: "Upscaler", value, colour, .. } = r { Some((value.clone(), *colour == theme::AMBER)) } else { None }).unwrap()
    };
    let dlss = Some(("DLSS", [1704, 960]));
    for (state, want) in [
        (State::Off, ("DLSS", false)),
        (State::Waits, ("DLSS + RR waits", false)),
        (State::Makes, ("DLSS + RR", false)),
        (State::Filtered { next: true }, ("DLSS + RR (restart)", true)),
        (State::Filtered { next: false }, ("DLSS + RR (filtered)", true)),
        (State::Not("ray tracing is off".into()), ("DLSS, no RR", true)),
    ] {
        assert_eq!(line(state, dlss), (want.0.to_owned(), want.1));
    }
    assert_eq!(line(State::Not("DLSS is not the upscaler".into()), None), ("Title's own, no RR".to_owned(), true));
}

#[test]
fn the_rays_line_says_what_path_tracing_does() {
    let mut facts = facts();
    let mut lines = |rays, paths| {
        (facts.made.rays, facts.made.paths) = (rays, paths);
        let look = Look::default();
        [facts.stats(&look).rows, facts.glance(&look).rows].map(|rows| {
            rows.iter().find_map(|r| if let Row::Metric { label: "Ray tracing", value, colour, .. } = r { Some((value.clone(), *colour == theme::AMBER)) } else { None })
        })
    };
    let said = |value: &str, waits| Some((value.to_owned(), waits));
    // (The medium panel has the line with path tracing alone.)
    assert_eq!(lines(true, None), [said("Hardware (DXR)", false), None]);
    assert_eq!(lines(false, None), [said("Off", false), None]);
    for (rays, paths, want) in [(true, true, ("Hardware (DXR) + PT", false)), (true, false, ("Hardware (DXR) + PT waits", true)), (false, false, ("Off + PT waits", true))] {
        let want = said(want.0, want.1);
        assert_eq!(lines(rays, Some(paths)), [want.clone(), want]);
    }
}

#[test]
fn a_picture_larger_than_the_window_has_both_sizes() {
    let mut facts = facts();
    let line = |facts: &Facts, of: &str| values(&facts.stats(&Look::default()).rows).iter().find(|(label, _)| *label == of).map(|(_, v)| (*v).to_owned());
    assert_eq!(line(&facts, "Window"), None);
    facts.size = [1920, 1080];
    assert_eq!([line(&facts, "Output"), line(&facts, "Window")], [Some("2560 × 1440  HDR".into()), Some("1920 × 1080".into())]);
}

#[test]
fn generated_pictures_are_said_while_there_are_any() {
    let mut facts = facts();
    let beside = |facts: &Facts| facts.head().into_iter().find_map(|r| if let Row::Head { beside, .. } = r { Some(beside.into_iter().map(|b| b.0).collect::<Vec<_>>()) } else { None });
    assert_eq!(beside(&facts), Some(vec!["16.7 ms".into()]));
    facts.numbers.shown = Some(118);
    assert_eq!(beside(&facts), Some(vec!["16.7 ms".into(), "118 with frame gen".into()]));
}

#[test]
fn fewer_generated_pictures_than_asked_for_have_a_line() {
    let mut facts = facts();
    let line = |facts: &Facts| values(&facts.stats(&Look::default()).rows).iter().find(|(label, _)| *label == "Frame gen").map(|(_, v)| (*v).to_owned());
    assert_eq!(line(&facts), None);
    facts.numbers.less = Some([3, 2]);
    assert_eq!(line(&facts), Some("2x of 3x".into()));
}

#[test]
fn a_card_with_too_few_lanes_has_a_line() {
    let mut facts = facts();
    let line = |facts: &Facts| values(&facts.stats(&Look::default()).rows).iter().find(|(label, _)| *label == "PCIe lanes").map(|(_, v)| (*v).to_owned());
    assert_eq!(line(&facts), None);
    facts.lanes = Some(2);
    assert_eq!(line(&facts), Some("only 2".into()));
}

#[test]
fn only_what_is_known_has_a_line() {
    let look = Look::default();
    let all = facts().stats(&look);
    let said = values(&all.rows);
    for want in [
        ("Scene", "1704 × 960"),
        ("Output", "2560 × 1440  HDR"),
        ("Upscaler", "DLSS"),
        ("Reflex", "On"),
        ("Console", "Series X"),
        ("Draws", "5312"),
        ("Waits for GPU", "5.2 ms"),
        ("Reflex waits", "37.4 ms"),
        ("VRAM", "8.6/11.0 GB"),
        ("Shaders", "12 queued"),
    ] {
        assert!(said.contains(&want), "{want:?}: {said:?}");
    }
    assert!(!said.iter().any(|(name, _)| ["Frame gen", "This panel"].contains(name)), "{said:?}");
    let below = values(&all.below);
    assert_eq!(below[..2], [("Held up, all threads", "7.5 ms"), ("Waits for GPU", "5.2 ms")]);
    assert!(below.contains(&("Files' textures", "4.10 GB")) && below.contains(&("Named by no pool", "0.60 GB")), "{below:?}");
    // Before there is a frame or a card there is little to say, and nothing is divided by nought.
    let none = Facts::default().stats(&look);
    assert_eq!((&none.rows[0], values(&none.rows)[0]), (&Row::Head { rate: "-".into(), beside: Vec::new() }, ("Longest", "-")));
    assert!(none.below.is_empty() && !values(&none.rows).iter().any(|v| ["VRAM", "Draws", "CPU, whole PC"].contains(&v.0)));
    assert!(none.rows.windows(2).all(|two| two != [Row::Divider, Row::Divider]));
}

#[test]
fn reflex_that_rests_for_xess_is_not_called_off() {
    let mut facts = facts();
    facts.made.reflex = crate::render::reflex::RESTING;
    assert!(values(&facts.stats(&Look::default()).rows).contains(&("Reflex", "Rests (XeSS)")));
}

/// Textures that only stay while there is room fill a large card. That is no lack of memory, and the panel says what it is.
#[test]
fn a_card_filled_with_what_stays_for_later_is_not_called_full() {
    let gb = |n: f64| (n * f64::from(1 << 30)) as u64;
    let row = |later: f64| {
        let mut f = facts();
        f.card = Some([[gb(10.4), gb(11.0)], [0, gb(8.0)]]);
        f.kept.later = gb(later);
        let said = f.stats(&Look::default());
        let colour = said.rows.iter().find_map(|r| match r {
            Row::Metric { label: "VRAM", colour, .. } => Some(*colour),
            _ => None,
        });
        (colour.unwrap(), values(&said.below).iter().any(|v| *v == ("Kept for later", "2.00 GB")))
    };
    assert_eq!(row(2.0), (theme::TEXT, true));
    assert_eq!(row(0.0), (theme::CORAL, false));
}

#[test]
fn what_is_counted_is_said_for_each_frame() {
    let before = Counted { frames: 100, draws: 1000, ..Default::default() };
    let mut now = Counted { frames: 110, draws: 51_000, late: 20, ..Default::default() };
    now.held[On::Mapping as usize] = 30_000_000;
    now.held[On::Heaps as usize] = 10_000_000;
    let each = Each::between(&before, &now).unwrap();
    assert_eq!((each.draws, each.late), (5000.0, 2.0));
    assert_eq!((each.held[On::Mapping as usize], each.held[On::Heaps as usize]), (2000.0, 1000.0), "microseconds, and none of them twice");
    assert_eq!(Each::between(&now, &now), None);
}

#[test]
fn what_says_the_same_is_not_painted_again() {
    let mut overlay = Overlay::default();
    let mut paint = |says: &Says, picture, scale, right| overlay.painted(says.clone(), Look::default(), picture, scale, right).unwrap();
    let all = Says::All(facts().stats(&Look::default()));
    let first = paint(&all, [2560, 1440], 1.0, false);
    assert!(Arc::ptr_eq(&first, &paint(&all, [2560, 1440], 1.0, false)));
    assert_eq!(first.at, [22, 22]);
    let right = paint(&all, [2560, 1440], 1.0, true);
    assert_eq!(right.at, [2560 - 22 - right.size[0], 22]);
    // However small the picture and however large the player wants it, it lies in it.
    for picture in [[1280, 720], [3840, 2160], [640, 360]] {
        let pane = paint(&all, picture, 2.5, true);
        assert!((0..2).all(|i| pane.at[i] + pane.size[i] <= picture[i]), "{picture:?}: {:?} at {:?}", pane.size, pane.at);
    }
    let little = Says::Little(Said::of(Some(16.7), None, None, true));
    let small = paint(&little, [2560, 1440], 1.0, false);
    assert!(small.size[1] < 60);
    // Every size begins at the same place.
    let medium = paint(&Says::Medium(facts().glance(&Look::default())), [2560, 1440], 1.0, false);
    assert_eq!([small.at, medium.at], [first.at; 2]);
    assert_eq!(medium.size[0], first.size[0]);
    assert!(medium.size[1] * 2 < first.size[1]);
}

/// This PC and nothing drawn: every question has an answer or none, and the panel is there.
#[test]
fn it_is_there_before_the_first_frame() {
    let (mut overlay, now) = (Overlay::default(), Instant::now());
    let numbers = Figures::of_frames(&[]);
    for (i, how) in [ALL, MEDIUM, SMALL].into_iter().enumerate() {
        assert!(overlay.pane(&numbers, how, [1920, 1080], now + EVERY * i as u32).is_some());
    }
    assert_eq!(overlay.graphs[0].len(), 2);
}

#[test]
fn the_middle_is_a_place_as_the_corners_are() {
    let mut overlay = Overlay::default();
    let says = Says::All(facts().stats(&Look::default()));
    let mut at = |place: &str| {
        let mut look = Look::default();
        assert!(look.set("panel_corner", place));
        let pane = overlay.painted(says.clone(), look, [1920, 1080], 1.0, false).unwrap();
        (pane.at, pane.size)
    };
    let (left, size) = at("top-left");
    let free = [1920 - size[0], 1080 - size[1]];
    assert_eq!(at("top-center").0, [free[0] / 2, left[1]]);
    assert_eq!(at("bottom-center").0, [free[0] / 2, free[1] - left[1]]);
    assert_eq!(at("top-right").0, [free[0] - left[0], left[1]]);
    // (Nothing free: it begins where the picture does.)
    assert_eq!([End::Near, End::Middle, End::Far].map(|e| e.begins(0, 16)), [0; 3]);
}

#[test]
fn a_place_of_its_own_goes_before_the_corner_each_way_for_itself() {
    let mut overlay = Overlay::default();
    let says = Says::All(facts().stats(&Look::default()));
    let mut at = |set: &[(&str, &str)]| {
        let mut look = Look::default();
        assert!(set.iter().all(|(key, value)| look.set(key, value)));
        let pane = overlay.painted(says.clone(), look, [1920, 1080], 1.0, false).unwrap();
        (pane.at, pane.size)
    };
    let (left, size) = at(&[("panel_corner", "top-left")]);
    let free = [1920 - size[0], 1080 - size[1]];
    // The ends are the corners', and what is between lies evenly.
    assert_eq!(at(&[("panel_across", "0%"), ("panel_down", "0")]).0, left);
    assert_eq!(at(&[("panel_across", "100"), ("panel_down", "100")]).0, [free[0] - left[0], free[1] - left[1]]);
    assert!(at(&[("panel_across", "50")]).0[0].abs_diff(free[0] / 2) <= 1);
    // One alone leaves the other to the corner.
    let (one, right) = (at(&[("panel_corner", "bottom-right"), ("panel_across", "25")]).0, at(&[("panel_corner", "bottom-right")]).0);
    assert!(one[0] > left[0] && one[0] < free[0] / 2 && one[1] == right[1]);
    // The word for the corner, and what is no number, take it back; too much is the other end.
    assert_eq!(at(&[("panel_across", "25"), ("panel_across", "corner")]).0, left);
    assert_eq!(at(&[("panel_across", "900")]).0[0], free[0] - left[0]);
    // Nothing free: where the picture begins.
    assert_eq!([0, 50, 100].map(|way| look::on_the_way(way, 0, 16)), [0; 3]);
}

/// Every size over a picture, as files to look at: in the folder `pictures` of the folder that was built in.
#[test]
fn pictures_of_every_size() {
    let folder = std::env::current_exe().unwrap().ancestors().nth(3).unwrap().join("pictures");
    std::fs::create_dir_all(&folder).unwrap();
    let mut overlay = Overlay::default();
    let mut facts = facts();
    facts.numbers.shown = Some(118);
    let n = facts.numbers.clone();
    let line = Says::Little(Said::of(n.frame, None, n.shown, false));
    let little = Says::Little(Said::of(n.frame, n.slow.map(|s| s[0]), n.shown, true));
    let medium = Says::Medium(facts.glance(&Look::default()));
    for (name, says) in [("line", line), ("small", little), ("medium", medium), ("full", Says::All(facts.stats(&Look::default())))] {
        // (Over an ordinary picture, and over one so bright that words are hard to read on it.)
        for (picture, bright) in [([1280, 720], 0), ([1920, 1080], 0), ([2560, 1440], 0), ([3840, 2160], 0), ([2560, 1440], 1)] {
            let pane = overlay.painted(says.clone(), Look::default(), picture, 1.0, false).unwrap();
            // (Of the picture only the corner.)
            let size = [0, 1].map(|i| (pane.at[i] * 2 + pane.size[i]).min(picture[i]));
            let mut texels: Vec<u8> = (0..size[0] * size[1]).flat_map(|i| if bright == 1 { [225, 235, 245] } else { [70 + (i % size[0] * 120 / size[0]) as u8, 110, 90 + (i / size[0] * 100 / size[1]) as u8] }).collect();
            for (i, &t) in pane.texels.iter().enumerate() {
                let at = (pane.at[1] + i as u32 / pane.size[0]) * size[0] + pane.at[0] + i as u32 % pane.size[0];
                let under = &mut texels[3 * at as usize..][..3];
                for (c, shift) in under.iter_mut().zip([16, 8, 0]) {
                    *c = (u32::from(*c) * (255 - (t >> 24)) / 255 + (t >> shift & 255)).min(255) as u8;
                }
            }
            std::fs::write(folder.join(format!("{name}-{}{}.png", picture[1], ["", "-bright"][bright])), render::pictures::png(size, &texels)).unwrap();
        }
    }
}

/// The names of what holds a frame up are catalog keys, not fixed English words.
#[test]
fn the_held_up_names_are_in_the_catalog() {
    for &(_, _, key, _) in HELD.iter() {
        assert!(darner_core::i18n::lookup(key).is_some(), "{key}");
    }
}
