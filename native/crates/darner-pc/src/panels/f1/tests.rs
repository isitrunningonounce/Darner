use super::*;

/// One picture as a PNG file, over a grey that stands for the game.
pub(in crate::panels) fn png(path: &Path, output: [u32; 2], pane: &crate::panels::Pane) {
    let [w, h] = output;
    let mut rows = Vec::new();
    for y in 0..h {
        rows.push(0u8);
        for x in 0..w {
            let (px, py) = (x.wrapping_sub(pane.at[0]), y.wrapping_sub(pane.at[1]));
            let texel = if px < pane.size[0] && py < pane.size[1] { pane.texels[(py * pane.size[0] + px) as usize] } else { 0 };
            let under = 96 * (255 - (texel >> 24)) / 255;
            rows.extend([16, 8, 0].map(|at| ((texel >> at & 255) + under).min(255) as u8));
        }
    }
    let crc = |bytes: &[u8]| {
        !bytes.iter().fold(!0u32, |c, &b| (0..8).fold(c ^ u32::from(b), |c, _| if c & 1 != 0 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 }))
    };
    let (a, b) = rows.iter().fold((1u32, 0u32), |(a, b), &v| ((a + u32::from(v)) % 65521, (b + (a + u32::from(v)) % 65521) % 65521));
    let mut packed = vec![0x78, 1];
    let last = rows.chunks(65535).count() - 1;
    for (i, part) in rows.chunks(65535).enumerate() {
        packed.push(u8::from(i == last));
        packed.extend((part.len() as u16).to_le_bytes());
        packed.extend((!(part.len() as u16)).to_le_bytes());
        packed.extend(part);
    }
    packed.extend((b << 16 | a).to_be_bytes());
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    let head = [&w.to_be_bytes()[..], &h.to_be_bytes(), &[8, 2, 0, 0, 0]].concat();
    for (kind, data) in [(b"IHDR", head), (b"IDAT", packed), (b"IEND", Vec::new())] {
        let chunk = [&kind[..], &data].concat();
        file.extend((data.len() as u32).to_be_bytes());
        file.extend(&chunk);
        file.extend(crc(&chunk).to_be_bytes());
    }
    std::fs::write(path, file).unwrap();
}

#[test]
fn fast_simulation_respects_the_exact_startup_override() {
    let i = extra::start("fast_sim").expect("Fast Simulation in F1");
    let row = &extra::STARTS[i];
    assert!(base::ready::start(row.key) && !extra::live_row(row.key));
    assert_eq!(row.first, Some("DARNER_FAST_SIM"));
    assert_eq!(row.values, &[("0", "menu.choice.off"), ("1", "menu.choice.on")]);
    for kept in [0, 1] {
        assert_eq!(extra::shown_of(row, None, kept), kept);
        for value in ["1", "0", "true", " 1", "1 "] {
            assert_eq!(extra::shown_of(row, Some(value), kept), usize::from(value == "1"));
        }
    }
}

#[test]
fn fast_simulation_round_trip() {
    const VAR: &str = "DARNER_FAST_SIM";
    const CHILD: &str = "FAST_SIM_TEST_START";
    let i = extra::start("fast_sim").expect("Fast Simulation in F1");
    let state = |path| State { file: file::File::parse(""), path, opts: Vec::new(), menu: menu::Menu::default(), live: true };
    // Run the real startup reader in a fresh process, away from other tests' environment.
    if let Ok(expected) = std::env::var(CHILD) {
        let outside = std::env::var_os(VAR).is_some();
        base::begin::rows(Path::new("settings.ini"));
        assert_eq!(std::env::var(VAR).ok().as_deref().unwrap_or("0"), expected);
        assert_eq!(extra::fixed(i), outside);
        assert_eq!(set_by_rows().contains(&VAR), !outside && expected == "1");
        let mut s = state(PathBuf::from("settings.ini"));
        let started = usize::from(expected == "1");
        assert_eq!(extra::shown(&s, i), started);
        assert!(!extra::fast_sim_pending(&s, i));
        if !outside {
            extra::pick(&mut s, i, 1 - started);
            assert!(extra::fast_sim_pending(&s, i));
            assert_eq!(std::env::var(VAR).ok().as_deref().unwrap_or("0"), expected);
            extra::pick(&mut s, i, started);
            assert!(!extra::fast_sim_pending(&s, i));
        }
        return;
    }

    let dir = std::env::temp_dir().join(format!("darner-fast-sim-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut s = state(dir.join("settings.ini"));
    let launch = |outside: Option<&str>, expected: &str| {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.current_dir(&dir).args(["--exact", "panels::f1::tests::fast_simulation_round_trip"]);
        cmd.env_remove(VAR).env(CHILD, expected);
        if let Some(value) = outside {
            cmd.env(VAR, value);
        }
        let output = cmd.output().unwrap();
        let result = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && result.contains("1 passed"), "{result}");
    };
    // A file predating the option. Keep the controls choice local to the fixture.
    std::fs::write(menu_path(&s.path), "controls = mnk\n").unwrap();
    assert_eq!(extra::current(&s, i), 0);
    launch(None, "0");
    launch(Some("1"), "1");
    for to in [1, 0, 1, 0] {
        extra::pick(&mut s, i, to);
        assert_eq!(extra::current(&s, i), to);
        assert_eq!(menu_value(&s.path, "fast_sim").as_deref(), (to == 1).then_some("1"));
        assert_eq!(menu_value(&s.path, "controls").as_deref(), Some("mnk"));
        launch(None, if to == 1 { "1" } else { "0" });
        if to == 1 {
            launch(Some("0"), "0");
        }
    }
    std::fs::remove_file(menu_path(&s.path)).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

/// VIPT's key counts until the next start and leaves the file as it is: then what puts rows back has to go by the file too.
/// (In a program of its own: others count on it being off.)
#[test]
fn what_vipt_s_key_turned_off_is_still_kept() {
    const CHILD: &str = "VIPT_KEY_TEST_FOLDER";
    let Some(folder) = std::env::var_os(CHILD).map(PathBuf::from) else {
        let folder = std::env::temp_dir().join(format!("darner-vipt-key-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.current_dir(&folder).args(["--exact", "panels::f1::tests::what_vipt_s_key_turned_off_is_still_kept"]).env(CHILD, &folder);
        let output = cmd.output().unwrap();
        std::fs::remove_dir_all(folder).unwrap();
        let result = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success() && result.contains("1 passed"), "{result}");
        return;
    };
    let mut s = State { file: file::File::parse(""), path: folder.join("settings.ini"), opts: Vec::new(), menu: menu::Menu::default(), live: true };
    let vipt = extra::start("vipt").unwrap();
    let stands = |s: &State| (menu_value(&s.path, "vipt"), extra::current(s, vipt), extra::keeps_other(s, vipt, 0));
    // Ray Reconstruction is on with it, also while its key has it off to compare, and then as it was chosen.
    let reconstructs = || crate::render::rr::state() != crate::render::rr::State::Off;
    // At a start with it the engine's second queue and the split phases stay off, whatever is chosen for them.
    let held_at_start = |s: &State| {
        base::begin::rows(&s.path);
        (crate::render::vipt::holds(), crate::settings::no_async_compute())
    };
    assert!(!reconstructs() && held_at_start(&s) == (false, false));
    extra::set(&mut s, vipt, 1);
    assert_eq!(stands(&s), (Some("1".into()), 1, true));
    assert!(reconstructs() && held_at_start(&s) == (true, true));
    crate::rows::turn_vipt();
    assert_eq!(stands(&s), (Some("1".into()), 0, true));
    assert!(reconstructs());
    extra::set(&mut s, vipt, 0);
    assert_eq!(stands(&s), (None, 0, false));
    assert!(!reconstructs() && held_at_start(&s) == (false, false));
    crate::render::rr::ask(true);
    extra::set(&mut s, vipt, 1);
    extra::set(&mut s, vipt, 0);
    assert!(reconstructs(), "the player's own choice stays");
    let night = extra::start("vipt_night_only").unwrap();
    assert_eq!(extra::current(&s, night), 0);
    extra::set(&mut s, night, 1);
    assert_eq!(menu_value(&s.path, "vipt_night_only").as_deref(), Some("1"));
    assert_eq!(stands(&s), (None, 0, false));
    assert!(crate::render::vipt::night_only());
    extra::set(&mut s, vipt, 1);
    assert_eq!(crate::render::vipt::waiting(), Some("look.vipt.wait_clock"));
    crate::render::vipt::clock(17, 59);
    assert_eq!(crate::render::vipt::waiting(), Some("look.vipt.wait_evening"));
    crate::rows::turn_vipt();
    crate::render::vipt::clock(18, 0);
    assert_eq!(stands(&s), (Some("1".into()), 0, true));
    assert!(!crate::render::vipt::on());
    assert_eq!(extra::current(&s, night), 1);
    crate::rows::turn_vipt();
    assert!(crate::render::vipt::on() && crate::render::vipt::waiting().is_none());
    crate::render::vipt::clock_missing();
    assert_eq!(crate::render::vipt::waiting(), Some("look.vipt.wait_clock"));
    extra::set(&mut s, night, extra::default_of(&extra::STARTS[night]));
    assert_eq!(menu_value(&s.path, "vipt_night_only"), None);
    assert!(crate::render::vipt::on() && crate::render::vipt::waiting().is_none());
    extra::set(&mut s, vipt, 0);
    let shadows = extra::start("vipt_shadows").unwrap();
    assert_eq!(extra::current(&s, shadows), 0);
    extra::set(&mut s, shadows, 1);
    assert_eq!(menu_value(&s.path, "vipt_shadows"), Some("0".into()));
    assert_eq!(extra::current(&s, shadows), 1);
    assert_eq!(stands(&s), (None, 0, false));
    extra::set(&mut s, shadows, 0);
    assert_eq!(menu_value(&s.path, "vipt_shadows"), None);
    assert_eq!(extra::current(&s, shadows), 0);
}

#[test]
fn the_pacing_row_shows_what_the_variable_makes_the_program_do() {
    let row = &extra::STARTS[extra::start("fg_backend").unwrap()];
    let shows = |variable, kept| row.values[extra::shown_of(row, variable, kept)].0;
    assert_eq!(["ngx", "darner", "sl", "Streamline"].map(|v| shows(Some(v), 0)), ["darner", "darner", "streamline", "streamline"]);
    // Whatever else is said there leaves it to the program, also over what is kept.
    assert_eq!(["auto", "x"].map(|v| shows(Some(v), 2)), ["auto", "auto"]);
    assert_eq!([0, 1, 2].map(|kept| shows(None, kept)), ["auto", "darner", "streamline"]);
}

/// Nothing chosen is DLSS here, and nothing else.
#[test]
fn who_generates_frames_is_in_the_simple_view() {
    use super::look::simple;
    assert!(simple("frame_generator") && simple("frame_generation") && simple("frame_warp") && simple("sharper_textures") && !simple("fsr4_int8"));
}

#[test]
fn the_help_names_only_what_makes_pictures_here() {
    for key in ["upscaler", "frame_generation", "frame_generator"] {
        let def = SETTINGS.iter().find(|def| def.key == key).unwrap();
        for text in [menu::setting_about(def), def.about] {
            assert!(text.contains("DLSS") && !text.contains("MVFG") && !text.contains("DittoSR"), "{key}: {text}");
        }
    }
}

#[test]
fn the_frame_generator_by_itself_is_named() {
    i18n::initialize(Some("en"));
    let opt = |key| Opt { def: SETTINGS.iter().find(|def| def.key == key).unwrap(), wanted: None, running: None, title: None, env: None, ready: true };
    let text = opt("frame_generator").display_text(None).to_lowercase();
    assert!(text.contains("dlss") && !text.contains("fsr"), "{text}");
    assert!(opt("upscaler").display_text(None).to_lowercase().contains("fsr"));
    assert_eq!(opt("frame_generation").def.target.layer_default(), Some("off"));
}

/// (Part of the test below: the menu is open.)
fn words_of_an_input_method_reach_the_search(panels: &mut crate::panels::Panels) {
    use crate::panels::Event;
    let option = |key: &str| state().as_ref().unwrap().opts.iter().position(|o| o.def.key == key).unwrap();
    let language = option("language");
    let speak = |tag| {
        let choice = SETTINGS[language].choices.iter().position(|c| c.text == tag);
        menu::change(state().as_mut().unwrap(), language, choice);
        assert_eq!(i18n::language(), tag);
    };
    let mut hears = |event| panels.turn(Some(event), std::time::Instant::now());
    let words = |text: &str| Event::Text(text.into());
    let box_has = || look::searched(state().as_ref().unwrap());
    let found = || look::found(state().as_ref().unwrap());

    speak("zh-CN");
    let name = menu::setting_label(&SETTINGS[option("crowd_density")]).to_owned();
    assert!(!name.is_ascii(), "{name}");
    // Nobody asked for words: the window's input method stays away, and what comes all the same goes nowhere.
    hears(words(&name));
    assert_eq!((box_has(), takes_text()), (None, false));
    hears(Event::Key { vk: 0xBF, down: true });
    hears(Event::Key { vk: 0xBF, down: false });
    assert_eq!((box_has().as_deref(), takes_text()), (Some(""), true));
    // Word by word, as they are finished; a wide space is a space.
    let (first, rest) = name.split_at(name.chars().next().unwrap().len_utf8());
    hears(words(first));
    assert!(found().contains(&name), "{:?}", found());
    hears(words(rest));
    hears(words("\u{3000}"));
    assert_eq!(box_has(), Some(format!("{} ", name.to_lowercase())));
    assert!(found().contains(&name) && found().len() < 6, "{:?}", found());
    // What was typed before the method was done with it comes as plain letters, and finds the English names.
    for _ in 0..32 {
        hears(Event::Key { vk: 0x08, down: true });
        hears(Event::Key { vk: 0x08, down: false });
    }
    assert_eq!(box_has().as_deref(), Some(""));
    hears(words("Crowd"));
    assert!(box_has().as_deref() == Some("crowd") && found().contains(&name), "{:?}", found());
    // Backspace held takes one back, and after a moment one after the other; let go, no more.
    input_with_state(0, 0, &[0x08]);
    input_with_state(0, 0, &[0x08]);
    assert_eq!(box_has().as_deref(), Some("crow"));
    std::thread::sleep(menu::REPEAT_AFTER);
    input_with_state(0, 0, &[0x08]);
    assert_eq!(box_has().as_deref(), Some("cro"));
    std::thread::sleep(menu::REPEAT_AFTER);
    input_with_state(0, 0, &[]);
    input_with_state(0, 0, &[]);
    assert_eq!(box_has().as_deref(), Some("cro"));
    hears(Event::Key { vk: 0x1B, down: true });
    hears(Event::Key { vk: 0x1B, down: false });
    assert!(box_has().is_none() && !takes_text() && menu_open());
    // Whoever finds the language by its name in his own keeps the row as he goes through the others, whatever else the word finds.
    for (tag, word) in [("ru", "язык"), ("de", "sprache"), ("zh-CN", "语言"), ("en", "e"), ("de", "русский")] {
        speak(tag);
        hears(Event::Key { vk: 0xBF, down: true });
        hears(Event::Key { vk: 0xBF, down: false });
        hears(words(word));
        look::pick_found(state().as_mut().unwrap(), "language");
        for other in ["pt-BR", "it", "zh-TW", "en", "ru"] {
            speak(other);
            let now = look::picked_found(state().as_ref().unwrap());
            assert_eq!(now.as_deref(), Some(menu::setting_label(&SETTINGS[language])), "{word} in {other}: {:?}", found());
        }
        hears(Event::Key { vk: 0x1B, down: true });
        hears(Event::Key { vk: 0x1B, down: false });
    }
    speak("en");
}

/// (Part of the test below: the menu is open.)
fn the_search_leads_to_the_benchmark(panels: &mut crate::panels::Panels) {
    use crate::panels::Event;
    let mut press = |vk| {
        for down in [true, false] {
            panels.turn(Some(Event::Key { vk, down }), std::time::Instant::now());
        }
    };
    let advisor = || look::tools_open(state().as_ref().unwrap());
    press(0xBF);
    for letter in *b"BENCHMARK" {
        press(letter);
    }
    let found = look::found(state().as_ref().unwrap());
    assert_eq!(found, [i18n::text("look.benchmark.label").to_owned()]);
    assert!(!advisor());
    // Its page is there, and the search box has none of its keys.
    press(0x0D);
    assert!(advisor() && look::searched(state().as_ref().unwrap()).is_none() && !takes_text());
    press(0x1B);
    assert!(!advisor() && menu_open());
}

/// (Part of the test below: the menu is open.) In the middle and at a side.
fn the_logs_zip_is_in_the_simple_footer(output: [u32; 2], pictures: Option<&Path>) {
    use overlay::dmenu::{BarSpot, Hit, hit_at};
    for place in ["middle", "left"] {
        menu::set_value(state().as_mut().unwrap(), "menu_layout", Some(place));
        menu::show(state().as_ref().unwrap());
        let pane = overlay::painted((output[0], output[1])).unwrap();
        if let Some(to) = pictures {
            png(&to.join(format!("footer-{place}.png")), output, &pane);
        }
        let all: Vec<Hit> = (0..pane.size[1]).step_by(6).flat_map(|y| (0..pane.size[0]).step_by(12).map(move |x| (x, y))).filter_map(|(x, y)| hit_at((pane.at[0] + x, pane.at[1] + y))).collect();
        for button in [Hit::Bar(BarSpot::Zip), Hit::More, Hit::Bar(BarSpot::Close), Hit::Bar(BarSpot::Save), Hit::Bar(BarSpot::SaveMore)] {
            assert!(all.contains(&button), "{place}: {button:?}");
        }
    }
    menu::set_value(state().as_mut().unwrap(), "menu_layout", None);
    menu::show(state().as_ref().unwrap());
    overlay::painted((output[0], output[1])).unwrap();
}

/// (Part of the test below: the menu is open.)
fn the_tools_speak_the_players_language(output: [u32; 2], pictures: Option<&Path>) {
    use overlay::dmenu::Hit;
    // (The language is that of the tests beside this one too: others only for whoever looks at the pictures.)
    let shown: &[&str] = if pictures.is_some() { &["en", "ru", "de", "fr", "pt-BR", "zh-CN"] } else { &["en"] };
    for &language in shown {
        i18n::set_language(Some(language));
        look::click(state().as_mut().unwrap(), Hit::More);
        // (Not the advisor's page: it asks which card is there.)
        for page in [0, 2, 3, 4] {
            look::click(state().as_mut().unwrap(), Hit::Tab(page));
            menu::show(state().as_ref().unwrap());
            let pane = overlay::painted((output[0], output[1])).unwrap();
            if let Some(to) = pictures {
                png(&to.join(format!("tools-{language}-{page}.png")), output, &pane);
            }
        }
        look::click(state().as_mut().unwrap(), Hit::More);
    }
    i18n::set_language(Some("en"));
    menu::show(state().as_ref().unwrap());
    overlay::painted((output[0], output[1])).unwrap();
}

#[test]
fn every_text_of_the_tools_is_there() {
    let source = include_str!("studio.rs");
    let mut count = 0;
    for key in source.split('"').filter(|part| part.starts_with("studio.") && !part.contains(['/', ' ', '\n'])) {
        assert!(i18n::lookup(key).is_some(), "{key}");
        if key.starts_with("studio.goal.") {
            assert!(i18n::lookup(&format!("{key}.about")).is_some(), "{key}.about");
        }
        count += 1;
    }
    assert!(count > 60, "{count}");
}

/// (Part of the test below: the menu is open.)
fn the_mouse_reaches_the_lines_of_a_list(output: [u32; 2]) {
    use overlay::dmenu::{Hit, hit_at};
    let note = || state().as_ref().unwrap().menu.note.clone();
    let picked = || tools::list_view(state().as_ref().unwrap()).map(|list| list.picked);
    // Where line `n` is: found in the picture of the list, under a heading of its own.
    let line = |n: usize| {
        menu::show(state().as_ref().unwrap());
        let pane = overlay::painted((output[0], output[1])).unwrap();
        let points = (0..pane.size[1]).step_by(6).flat_map(|y| (0..pane.size[0]).step_by(40).map(move |x| (x, y)));
        points.map(|(x, y)| (pane.at[0] + x, pane.at[1] + y)).filter_map(hit_at).find(|hit| matches!(hit, Hit::Row { row, .. } if *row == n + 1)).unwrap_or_else(|| panic!("line {n} is nowhere"))
    };
    let click = |n| {
        let hit = line(n);
        look::click(state().as_mut().unwrap(), hit);
    };
    let again = i18n::text("look.import_save.again");
    tools::open_import_of(&["one.zip", "two.zip"], tools::For::Player);
    // The first click picks and asks; on another line it asks again.
    click(1);
    assert_eq!((picked(), note().as_deref()), (Some(1), Some(again)));
    click(0);
    assert_eq!((picked(), note().as_deref()), (Some(0), Some(again)));
    // Add-ons the game is not told of are said here, by the name of their row, until it is on.
    let row = extra::start("dlc_owned").unwrap();
    let says = || tools::list_view(state().as_ref().unwrap()).unwrap().about.contains(i18n::text("look.start.dlc_owned.label"));
    assert_eq!(extra::current(state().as_ref().unwrap(), row), 0);
    assert!(says());
    extra::set(state().as_mut().unwrap(), row, 1);
    assert!(!says());
    extra::set(state().as_mut().unwrap(), row, 0);
    // BACK, behind the saves.
    click(2);
    assert_eq!(picked(), None);
    // Without a save the line that says so does nothing.
    tools::open_import_of(&[], tools::For::Player);
    click(0);
    assert_eq!(picked(), Some(1));
    click(1);
    assert_eq!(picked(), None);
    // Another tab leaves the list.
    tools::open_import_of(&["one.zip"], tools::For::Player);
    look::click(state().as_mut().unwrap(), Hit::Tab(0));
    assert_eq!(picked(), None);
}

/// (Part of the test below: the menu is open.) No game has begun here, so there are no folders of saves, and nothing is imported.
fn a_shared_save_is_picked_for_a_profile_of_its_own(output: [u32; 2], pictures: Option<&Path>) {
    use overlay::dmenu::{Hit, hit_at};
    use tools::For;
    let act = |what| look::act_on(state().as_mut().unwrap(), what);
    let list = || tools::list_view(state().as_ref().unwrap());
    let note = || state().as_ref().unwrap().menu.note.clone();
    let says = |key: &str| note().as_deref() == Some(i18n::text(key));
    let paint = |name: &str| {
        menu::show(state().as_ref().unwrap());
        let pane = overlay::painted((output[0], output[1])).unwrap();
        if let Some(to) = pictures {
            png(&to.join(format!("community-{name}.png")), output, &pane);
        }
        pane
    };
    // On the bar it is the second entry of Save data.
    look::click(state().as_mut().unwrap(), Hit::Bar(look::save_data_spot()));
    let pane = paint("bar");
    let points = (0..pane.size[1]).step_by(6).flat_map(|y| (0..pane.size[0]).step_by(12).map(move |x| (x, y)));
    let entry = points.map(|(x, y)| (pane.at[0] + x, pane.at[1] + y)).filter_map(hit_at).find(|hit| *hit == Hit::Entry(1)).expect("the entry is in the picture");
    look::click(state().as_mut().unwrap(), entry);
    assert!(says("look.save_folders_unknown"), "{:?}", note());

    // Its list has texts of its own. (A text there is none of comes out as its key.)
    let names = ["one.zip", "two.zip"];
    tools::open_import_of(&names, For::Player);
    let own = list().unwrap();
    act(CONFIRM);
    assert!(says("look.import_save.again"));
    tools::open_import_of(&names, For::Community);
    let shared = list().unwrap();
    assert!(own.title != shared.title && own.about != shared.about && own.rows == shared.rows);
    assert!([&shared.title, &shared.about].iter().all(|text| !text.contains("look.")));
    // The bar it was opened from has the focus again when the list goes, but until then the list is what is explained.
    assert_eq!(look::said_beside(state().as_ref().unwrap()), shared.about);
    // What was confirmed in the other list counts for nothing in this one, nor does another save.
    act(CONFIRM);
    assert!(says("look.community.again"));
    paint("list");
    act(DOWN);
    state().as_mut().unwrap().menu.note = None;
    act(CONFIRM);
    assert!(says("look.community.again"));
    // The second time it is taken, and not for the player's own profile: that import looks for the folders first and says so.
    act(CONFIRM);
    assert!(says("look.import_save.invalid"), "{:?}", note());
    tools::open_import_of(&names, For::Player);
    act(CONFIRM);
    act(CONFIRM);
    assert!(says("look.save_folders_unknown"), "{:?}", note());
    act(BACK);
    assert!(list().is_none());
}

/// (Part of the test below: the menu is open.) Nothing is written: no key gets another place here.
fn the_picture_of_the_keyboard_is_a_tab_and_hears_the_mouse(output: [u32; 2], pictures: Option<&Path>) {
    use overlay::dmenu::{Hit, hit_at};
    let page = || look::page_now(state().as_ref().unwrap());
    let before = page();
    let keys = look::tab_of(state().as_ref().unwrap(), "look.tab.keys").expect("the keyboard's tab");
    assert_eq!(look::tab_of(state().as_ref().unwrap(), "look.tab.controls"), Some(keys - 1), "it is the one after Controls");
    let waits = || look::key_map_waits(state().as_ref().unwrap());
    let press = |vk: u8, what: u32| {
        input_with_state(what, 0, &[vk]);
        input_with_state(0, 0, &[]);
    };
    let paint = |output: [u32; 2]| {
        menu::show(state().as_ref().unwrap());
        overlay::painted((output[0], output[1])).unwrap()
    };
    let click = |(x, y): (u32, u32)| {
        base::mouse::clicked(((x as i32, y as i32), (output[0] as i32, output[1] as i32)));
        input_with_state(0, 0, &[]);
        input_with_state(0, 0, &[]);
    };
    // (The language is that of the tests beside this one too: others only for whoever looks at the pictures.)
    let shown: &[_] = if pictures.is_some() { &[("middle", "en"), ("left", "ru"), ("middle", "zh-CN")] } else { &[("middle", "en"), ("left", "en")] };
    for &(place, language) in shown {
        i18n::set_language(Some(language));
        menu::set_value(state().as_mut().unwrap(), "menu_layout", Some(place));
        look::click(state().as_mut().unwrap(), Hit::Tab(keys));
        assert!(page() == keys && !waits(), "{place}");
        let hits = |name: &str, output: [u32; 2]| {
            let pane = paint(output);
            if let Some(to) = pictures {
                png(&to.join(format!("keymap-{place}-{language}-{name}.png")), output, &pane);
            }
            let points = (0..pane.size[1]).step_by(9).flat_map(|y| (0..pane.size[0]).step_by(9).map(move |x| (x, y)));
            points.filter_map(|(x, y)| Some(((pane.at[0] + x, pane.at[1] + y), hit_at((pane.at[0] + x, pane.at[1] + y))?))).collect::<Vec<_>>()
        };
        // Every key of the picture is somewhere in the menu, and with it the other tabs and the buttons at the foot, and no row.
        let caps = look::key_map_keys(state().as_ref().unwrap());
        let small = hits("small", [1280, 720]);
        let large = hits("large", output);
        for (size, all) in [([1280, 720], &small), (output, &large)] {
            for i in 0..caps.len() {
                assert!(all.iter().any(|(_, hit)| *hit == Hit::Cap(i)), "{place}, {size:?}: {} is nowhere", caps[i]);
            }
            let there = |is: fn(&Hit) -> bool| all.iter().any(|(_, hit)| is(hit));
            assert!(there(|hit| matches!(hit, Hit::Tab(_))) && there(|hit| matches!(hit, Hit::Bar(_))) && !there(|hit| matches!(hit, Hit::Row { .. })));
        }
        let find = |is: &dyn Fn(&Hit) -> bool| large.iter().find(|(_, hit)| is(hit)).expect("it is in the picture").0;
        let f = find(&|hit| matches!(hit, Hit::Cap(i) if caps[*i] == "F"));
        let other = find(&|hit| matches!(hit, Hit::Tab(tab) if *tab == keys - 1));
        // A click on F waits for a key. Esc leaves that and not the menu, and the next click is heard at once.
        click(f);
        if base::mouse::live_enabled() {
            assert!(waits() && darner_input::mnk::capturing_rebind());
            hits("waits", output);
            press(0x1B, BACK);
            assert!(!waits() && !darner_input::mnk::capturing_rebind() && menu_open() && page() == keys);
            paint(output);
            click(f);
            assert!(waits());
            // Neither does a click on another tab do more than that, and the one after it opens that tab.
            paint(output);
            click(other);
            assert!(!waits() && page() == keys);
            // The key it took does nothing more, however long it is down, and is the menu's own when it goes down anew. (Down in Down's place changes nothing.)
            paint(output);
            click(find(&|hit| matches!(hit, Hit::Cap(i) if caps[*i] == "Down")));
            assert!(waits());
            let at_the_foot = || look::is_at_the_foot(state().as_ref().unwrap());
            input_with_state(DOWN, 0, &[0x28]);
            assert!(!waits() && !at_the_foot());
            std::thread::sleep(menu::REPEAT_AFTER);
            input_with_state(DOWN, 0, &[0x28]);
            assert!(!at_the_foot(), "it is still the key that was given");
            input_with_state(0, 0, &[]);
            press(0x28, DOWN);
            assert!(at_the_foot());
            // Waiting or not, a pad's way to close the menu closes it, and nothing is waited for when it is there again.
            paint(output);
            click(f);
            assert!(waits());
            input_with_state(TOGGLE, 0, &[]);
            input_with_state(0, 0, &[]);
            assert!(!waits() && !darner_input::mnk::capturing_rebind() && !menu_open());
            input_with_state(TOGGLE, 0, &[]);
            input_with_state(0, 0, &[]);
            assert!(menu_open() && page() == keys && !waits());
        }
        paint(output);
        click(other);
        assert_eq!(page(), keys - 1);
        look::act_on(state().as_mut().unwrap(), NEXT_PAGE);
        assert_eq!(page(), keys);
        // There is nothing in it to put back, so nobody is asked; and the arrows leave the keys for the buttons under them.
        look::act_on(state().as_mut().unwrap(), RESET_ALL);
        assert!(!hits("last", output).iter().any(|(_, hit)| matches!(hit, Hit::Answer(_))));
        assert!(!look::is_at_the_foot(state().as_ref().unwrap()));
        for _ in 0..16 {
            look::act_on(state().as_mut().unwrap(), DOWN);
            if look::is_at_the_foot(state().as_ref().unwrap()) {
                break;
            }
        }
        assert!(look::is_at_the_foot(state().as_ref().unwrap()) && page() == keys);
        paint(output);
        click(f);
        assert!(!look::is_at_the_foot(state().as_ref().unwrap()), "the key has it again");
        press(0x1B, if waits() { BACK } else { 0 });
        assert!(!waits() && menu_open());
    }
    i18n::set_language(Some("en"));
    menu::set_value(state().as_mut().unwrap(), "menu_layout", None);
    look::click(state().as_mut().unwrap(), Hit::Tab(before));
    paint(output);
}

/// (Part of the test below: the menu is open.)
fn the_search_leads_to_the_keyboard(panels: &mut crate::panels::Panels) {
    use crate::panels::Event;
    let mut press = |vk| {
        for down in [true, false] {
            panels.turn(Some(Event::Key { vk, down }), std::time::Instant::now());
        }
    };
    let page = || look::page_now(state().as_ref().unwrap());
    let before = page();
    press(0xBF);
    for letter in *b"PICTURE" {
        press(letter);
    }
    let row = look::found(state().as_ref().unwrap()).iter().position(|name| name == i18n::text("look.keymap.label")).expect("it is found");
    for _ in 0..row {
        press(0x28);
    }
    press(0x0D);
    assert!(look::searched(state().as_ref().unwrap()).is_none() && menu_open());
    assert_eq!(Some(page()), look::tab_of(state().as_ref().unwrap(), "look.tab.keys"));
    look::click(state().as_mut().unwrap(), overlay::dmenu::Hit::Tab(before));
}

/// A key is in one place: in the picture. Whoever looks for its row still finds it.
fn the_keys_are_not_in_controls_as_well() {
    assert!(darner_input::truekeys::on());
    assert!(look::keys_in_controls(state().as_ref().unwrap()).iter().all(|row| base::mouse::format_binding(row) == "(unbound)"));
    let hotkey = i18n::text("look.bind.screenshot").to_owned();
    assert!(look::found_for(state().as_mut().unwrap(), &hotkey).contains(&hotkey));
}

fn the_mouse_finds_the_way_back_from_a_trainer_page(output: [u32; 2]) {
    use overlay::dmenu::{Hit, hit_at};
    let rows = || look::page_rows(state().as_ref().unwrap());
    let click = |hit| look::click(state().as_mut().unwrap(), hit);
    let before = look::page_now(state().as_ref().unwrap());
    let tab = look::tab_of(state().as_ref().unwrap(), "look.tab.trainer").expect("the trainer's tab");
    click(Hit::Tab(tab));
    let cards = rows().0;
    let back = i18n::text("look.list.back");
    assert!(!cards.iter().any(|name| name == back), "the cards are the first page");
    // A section opens on its first option; the way back is over it.
    look::act_on(state().as_mut().unwrap(), CONFIRM);
    assert_eq!(trainer::page(), Some(0));
    let (names, picked) = rows();
    assert_eq!((names[0].as_str(), picked), (back, 1));
    // The row is in the picture, under the section's heading, and a click on it leaves the page.
    let pane = overlay::painted((output[0], output[1])).unwrap();
    let points = (0..pane.size[1]).step_by(6).flat_map(|y| (0..pane.size[0]).step_by(40).map(move |x| (x, y)));
    let mut hits = points.map(|(x, y)| (pane.at[0] + x, pane.at[1] + y)).filter_map(hit_at);
    click(hits.find(|hit| matches!(hit, Hit::Row { row: 1, .. })).expect("the way back is in the picture"));
    assert_eq!((trainer::page(), rows()), (None, (cards, 0)));
    click(Hit::Tab(before));
}

fn the_menu_is_as_large_as_picked(output: [u32; 2]) {
    let row = extra::start("menu_scale").expect("the menu's size in F1");
    let pick = |value: &str| {
        let to = extra::STARTS[row].values.iter().position(|(v, _)| *v == value).unwrap();
        extra::set(state().as_mut().unwrap(), row, to);
        menu::show(state().as_ref().unwrap());
        overlay::painted((output[0], output[1])).expect("the menu can be painted").size
    };
    let usual = pick("100");
    assert_eq!(menu::value(state().as_ref().unwrap(), "menu_scale"), None, "the usual size is not kept");
    let large = pick("130");
    assert!(large[0] * 100 / usual[0] >= 128 && large[1] > usual[1], "{usual:?} {large:?}");
    // As large as the screen takes, and no larger.
    let most = pick("160");
    assert!(most[0] > large[0] && most[0] <= output[0] && most[1] <= output[1], "{most:?}");
    assert_eq!(pick("100"), usual);
}

/// (The menu and its settings are there once in a program, so all of it is one test.)
#[test]
fn the_menu_opens_changes_what_it_shows_and_closes() {
    let folder = std::env::temp_dir().join(format!("hustler-menu-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("menu_style.ini"), "language = en\n").unwrap();
    let file = folder.join("settings.ini");
    crate::settings::load(file.clone());
    load(file.clone());
    let output = [2560, 1440];
    let press = |what| {
        input_with_state(what, 0, &[]);
        input_with_state(0, 0, &[])
    };
    assert!(!input_with_state(0, 0, &[]) && overlay::painted((output[0], output[1])).is_none());
    assert!(press(TOGGLE) && menu_open());

    tools::list_clicks();
    the_menu_is_as_large_as_picked(output);

    let pictures = std::env::var_os("DARNER_TEST_PICTURES").map(PathBuf::from);
    for page in 0..12 {
        let pane = overlay::painted((output[0], output[1])).expect("the menu can be painted");
        assert!(pane.texels.iter().any(|t| t >> 24 == 255) && pane.at[0] + pane.size[0] <= output[0] && pane.at[1] + pane.size[1] <= output[1]);
        if let Some(to) = &pictures {
            png(&to.join(format!("menu-{page:02}.png")), output, &pane);
        }
        press(NEXT_PAGE);
    }

    the_logs_zip_is_in_the_simple_footer(output, pictures.as_deref());
    the_tools_speak_the_players_language(output, pictures.as_deref());

    // A key that goes down and up at once counts once, however long nobody looks.
    let mut panels = crate::panels::Panels::default();
    words_of_an_input_method_reach_the_search(&mut panels);
    the_search_leads_to_the_benchmark(&mut panels);
    the_mouse_reaches_the_lines_of_a_list(output);
    a_shared_save_is_picked_for_a_profile_of_its_own(output, pictures.as_deref());
    the_mouse_finds_the_way_back_from_a_trainer_page(output);
    the_search_leads_to_the_keyboard(&mut panels);
    the_keys_are_not_in_controls_as_well();
    the_picture_of_the_keyboard_is_a_tab_and_hears_the_mouse(output, pictures.as_deref());
    let mut key = |vk, down| panels.turn(Some(crate::panels::Event::Key { vk, down }), std::time::Instant::now());
    let page = || look::page_now(state().as_ref().unwrap());
    let before = page();
    key(0x22, true);
    key(0x22, false);
    assert_eq!(page(), before + 1);
    key(0x21, true);
    key(0x21, false);
    assert_eq!(page(), before);

    // What is chosen in it is in the settings, and in their file.
    let option = |key: &str| state().as_ref().unwrap().opts.iter().position(|o| o.def.key == key).unwrap();
    let kept = || std::fs::read_to_string(&file).unwrap();
    let crowd = option("crowd_density");
    menu::change(state().as_mut().unwrap(), crowd, Some(0));
    let word = SETTINGS[crowd].choices[0].text;
    assert!(kept().contains(&format!("crowd_density = {word}")), "{}", kept());
    let row = extra::start("vignette").unwrap();
    let before = extra::current(state().as_ref().unwrap(), row);
    extra::set(state().as_mut().unwrap(), row, 1 - before);
    assert_eq!(extra::current(state().as_ref().unwrap(), row), 1 - before);
    // Alt+Enter is the window's row: the row says what is on the screen, and the file has it for the next start.
    let row = extra::start("display_mode").unwrap();
    for (whole, shown, line) in [(false, 0, "display_mode = windowed"), (true, 1, "display_mode = borderless")] {
        crate::settings::window_covers(whole);
        assert_eq!(extra::current(state().as_ref().unwrap(), row), shown);
        // (A thread of its own writes it.)
        let there = || std::fs::read_to_string(&file).unwrap_or_default().contains(line);
        let waited = |_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            there()
        };
        assert!(there() || (0..500).any(waited), "{}", kept());
    }
    // F7 and the game's own prompt switch the view: the row says so when the menu is opened after that.
    let view = option("first_person");
    for (shown, line) in [(Some(1), "first_person = on"), (Some(0), "first_person = off")] {
        menu::close(state().as_mut().unwrap());
        crate::settings::change_first_person();
        menu::open_now(state().as_mut().unwrap());
        assert_eq!(state().as_ref().unwrap().opts[view].wanted, shown);
        let waited = |_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            kept().contains(line)
        };
        assert!(kept().contains(line) || (0..500).any(waited), "{}", kept());
    }
    // Raw reflections do nothing without Ray Reconstruction, so they take it with them; off, they leave it.
    let [rr, raw] = ["ray_reconstruction", "rr_raw"].map(|key| extra::start(key).unwrap());
    let both = || [rr, raw].map(|row| extra::current(state().as_ref().unwrap(), row));
    assert_eq!(both(), [0, 0]);
    extra::pick(state().as_mut().unwrap(), raw, 1);
    assert_eq!(both(), [1, 1]);
    assert!(kept().contains("ray_reconstruction = on") && kept().contains("rr_raw = on"), "{}", kept());
    extra::pick(state().as_mut().unwrap(), raw, 0);
    assert_eq!(both(), [1, 0]);
    extra::pick(state().as_mut().unwrap(), rr, 0);
    assert_eq!(both(), [0, 0]);
    for (page, row, why) in look::dim_rows(state().as_ref().unwrap()) {
        println!("dim: {page} / {row}: {why}");
    }
    // The words for a changed view: there by themselves, gone at once and at the next start if the player wants none, and there again.
    let words = || [true, false].map(crate::settings::words_for_the_view);
    let notice = extra::start("view_notice").unwrap();
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(notice)).is_none());
    let menus = || std::fs::read_to_string(folder.join("menu_style.ini")).unwrap();
    for (key, picks) in [("ultrawide", ["enabled", "disabled"]), ("ultrawide_scale", ["80", "120"])] {
        let i = extra::start(key).unwrap();
        assert!(base::ready::start(key));
        for (j, value) in picks.into_iter().enumerate() {
            extra::set(state().as_mut().unwrap(), i, j + 1);
            assert_eq!(menu_value(&file, key).as_deref(), Some(value));
        }
        extra::set(state().as_mut().unwrap(), i, 0);
        assert_eq!(menu_value(&file, key), None);
        assert_eq!(menu_value(&file, "language").as_deref(), Some("en"));
    }
    base::begin::rows(&file);
    assert_eq!(words(), [Some("First person"), Some("Third person")]);
    extra::set(state().as_mut().unwrap(), notice, 1);
    assert!(words() == [None; 2] && menus().contains("view_notice = 0"), "{}", menus());
    crate::settings::say_the_view(true);
    base::begin::rows(&file);
    assert_eq!(words(), [None; 2]);
    extra::set(state().as_mut().unwrap(), notice, 0);
    assert!(words()[0].is_some());
    base::begin::rows(&file);
    assert!(words()[0].is_some());
    // The window that says the picture waits for shaders stays away if the player wants that, now and at the next start.
    let told = extra::start("building_notice").unwrap();
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(told)).is_none() && crate::panels::building::tells());
    extra::set(state().as_mut().unwrap(), told, 1);
    assert!(!crate::panels::building::tells() && menus().contains("building_notice = 0"), "{}", menus());
    crate::panels::building::tell(true);
    base::begin::rows(&file);
    assert!(!crate::panels::building::tells());
    extra::set(state().as_mut().unwrap(), told, 0);
    base::begin::rows(&file);
    assert!(crate::panels::building::tells());
    // F7 changes the view unless the player wants it left alone, now and at the next start.
    let switch = extra::start("view_key").unwrap();
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(switch)).is_none() && crate::settings::f7_counts());
    extra::set(state().as_mut().unwrap(), switch, 1);
    assert!(!crate::settings::f7_counts() && menus().contains("view_key = 0"), "{}", menus());
    crate::settings::let_f7(true);
    base::begin::rows(&file);
    assert!(!crate::settings::f7_counts());
    extra::set(state().as_mut().unwrap(), switch, 0);
    base::begin::rows(&file);
    assert!(crate::settings::f7_counts());
    // F1 to F4 are left to mods if the player wants that, now and at the next start.
    let switch = extra::start("mod_keys").unwrap();
    let ours = || crate::panels::PANEL_KEYS.load(std::sync::atomic::Ordering::Relaxed);
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(switch)).is_none() && ours());
    extra::set(state().as_mut().unwrap(), switch, 1);
    assert!(!ours() && menus().contains("mod_keys = 0"), "{}", menus());
    crate::panels::let_panel_keys(true);
    base::begin::rows(&file);
    assert!(!ours());
    extra::set(state().as_mut().unwrap(), switch, 0);
    base::begin::rows(&file);
    assert!(ours());
    // The sound of a game that is not in front.
    let quiet = extra::start("quiet_behind").unwrap();
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(quiet)).is_none());
    extra::set(state().as_mut().unwrap(), quiet, 1);
    assert!(menus().contains("quiet_behind = 1"), "{}", menus());
    extra::set(state().as_mut().unwrap(), quiet, 0);
    // And how many frames it makes there.
    let few = extra::start("fps_behind").unwrap();
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(few)).is_none());
    extra::set(state().as_mut().unwrap(), few, 2);
    assert!(menus().contains("fps_behind = 30"), "{}", menus());
    extra::set(state().as_mut().unwrap(), few, 0);
    // A preset that is only shown is meant too when the settings are saved. ("Custom" here, which sets no other row.)
    let presets = extra::start("picture_preset").unwrap();
    let max = extra::STARTS[presets].values.iter().position(|(v, _)| *v == "max").unwrap();
    extra::set(state().as_mut().unwrap(), presets, max);
    assert!(menus().contains("picture_preset = max"), "{}", menus());
    picture::set_pending(Some(0));
    assert!(menus().contains("picture_preset = max"), "shown only");
    tools::save_now(state().as_mut().unwrap());
    assert!(!menus().contains("picture_preset") && picture::pending().is_none(), "{}", menus());
    // A file that takes nothing: the menu says so, for the choice is gone at the next start.
    let own = folder.join("menu_style.ini");
    let lock = |on: bool| {
        let mut to = std::fs::metadata(&own).unwrap().permissions();
        to.set_readonly(on);
        std::fs::set_permissions(&own, to).unwrap();
    };
    lock(true);
    extra::set(state().as_mut().unwrap(), few, 2);
    let said = state().as_mut().unwrap().menu.unsaved.take();
    picture::set_pending(Some(0));
    assert!(!picture::apply_pending(state().as_mut().unwrap()), "a preset that is not kept says so");
    lock(false);
    assert!(said.as_ref().is_some_and(|why| why.contains("menu_style.ini")) && state().as_ref().unwrap().menu.note == said, "{said:?}");
    assert!(!menus().contains("fps_behind"), "{}", menus());
    extra::set(state().as_mut().unwrap(), few, 0);
    assert_eq!(state().as_ref().unwrap().menu.unsaved, None);
    // The camera's flight after loading stays as long as the file says nothing of it; the row leaves it out, now and at the next start.
    let flight = extra::start("skip_flight").unwrap();
    assert!(!menus().contains("skip_flight"), "{}", menus());
    crate::engine::arrival::leave_out(true);
    base::begin::rows(&file);
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(flight)).is_none() && !crate::engine::arrival::left_out());
    extra::set(state().as_mut().unwrap(), flight, 1);
    assert!(crate::engine::arrival::left_out() && menus().contains("skip_flight = 1"), "{}", menus());
    crate::engine::arrival::leave_out(false);
    base::begin::rows(&file);
    assert!(crate::engine::arrival::left_out());
    extra::set(state().as_mut().unwrap(), flight, 0);
    base::begin::rows(&file);
    assert!(!crate::engine::arrival::left_out());
    // The other game on the televisions, now and at the next start.
    let tv = extra::start("steam_game_tv").unwrap();
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(tv)).is_none() && !crate::television::wanted());
    extra::set(state().as_mut().unwrap(), tv, 1);
    assert!(crate::television::wanted() && menus().contains("steam_game_tv = 1"), "{}", menus());
    crate::television::switch(false);
    base::begin::rows(&file);
    assert!(crate::television::wanted());
    extra::set(state().as_mut().unwrap(), tv, 0);
    assert!(!crate::television::wanted());
    // Which game that is: a file of one turns it on, and is known at the next start; a file of none changes nothing, nor does no file.
    let library = file.with_file_name("steamapps");
    let exe = library.join("common/A Game/bin/game.exe");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(library.join("appmanifest_7.acf"), "\"AppState\"\n{\n\t\"appid\"\t\t\"7\"\n\t\"name\"\t\t\"A Game\"\n\t\"installdir\"\t\t\"A Game\"\n}\n").unwrap();
    let name = || crate::television::copy::chosen().map(|game| game.name);
    let picks = |path: Option<PathBuf>| {
        let mut held = state();
        let s = held.as_mut().unwrap();
        share::start_tv_game_for_test();
        share::finish_pick(s, Ok(path))
    };
    assert!(picks(Some(exe.clone())).contains("A Game"));
    assert!(crate::television::wanted() && name().as_deref() == Some("A Game") && menus().contains("game.exe"), "{}", menus());
    picks(None);
    picks(Some(file.clone()));
    assert!(crate::television::wanted() && name().as_deref() == Some("A Game"));
    crate::television::copy::choose(None);
    base::begin::rows(&file);
    assert_eq!(name().as_deref(), Some("A Game"), "at the next start");
    share::tv_game(state().as_mut().unwrap(), None);
    assert!(!crate::television::wanted() && name().is_none() && !menus().contains("tv_game"), "{}", menus());
    // And F10 alone.
    let switch = extra::start("f10_key").unwrap();
    let opens = || crate::panels::F10_OPENS.load(std::sync::atomic::Ordering::Relaxed);
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(switch)).is_none() && opens());
    extra::set(state().as_mut().unwrap(), switch, 1);
    assert!(!opens() && menus().contains("f10_key = 0"), "{}", menus());
    crate::panels::let_f10(true);
    base::begin::rows(&file);
    assert!(!opens());
    extra::set(state().as_mut().unwrap(), switch, 0);
    base::begin::rows(&file);
    assert!(opens());
    // Fast Simulation: off, until the player wants it; what the engine's mends look at is there at the next start.
    let switch = extra::start("fast_sim").unwrap();
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Start(switch)).is_none());
    let given = || std::env::var("DARNER_FAST_SIM").unwrap_or_default();
    assert_ne!(given(), "1");
    extra::set(state().as_mut().unwrap(), switch, 1);
    assert!(menus().contains("fast_sim = 1"), "{}", menus());
    base::begin::rows(&file);
    assert_eq!(given(), "1");
    // (A start from the menu begins without what the rows have set, and reads the file again.)
    extra::set(state().as_mut().unwrap(), switch, 0);
    assert!(!menus().contains("fast_sim = 1") && crate::panels::set_by_rows().contains(&"DARNER_FAST_SIM"), "{}", menus());
    // The language of its texts is chosen in it, and kept.
    let language = option("language");
    let german = SETTINGS[language].choices.iter().position(|c| c.text == "de");
    menu::change(state().as_mut().unwrap(), language, german);
    assert_eq!(i18n::language(), "de");
    // (The pause menu's entries and what is said of achievements speak it too.)
    let entry = crate::achievements::text("achievements.pause_quit_entry");
    let label = crate::achievements::pause::quit_label();
    assert_eq!((entry.as_str(), label.as_str()), ("Spiel beenden", "Spiel beenden"));
    assert!(std::fs::read_to_string(folder.join("menu_style.ini")).unwrap().contains("language = de"));
    let english = SETTINGS[language].choices.iter().position(|c| c.text == "en");
    menu::change(state().as_mut().unwrap(), language, english);
    assert_ne!(crate::achievements::text("achievements.pause_quit_entry"), "Spiel beenden");
    assert_ne!(crate::achievements::pause::quit_label(), "Spiel beenden");
    // The trainer's rows are the trainer's.
    let trainer = crate::trainer::action_index("invincible_vehicle").unwrap();
    assert!(base::ready::not_ready(state().as_ref().unwrap(), look::Item::Trainer(trainer)).is_none());
    trainer::set(&file, trainer, true);
    assert!(crate::trainer::is_on(trainer));
    trainer::set(&file, trainer, false);

    assert!(!press(TOGGLE) && !menu_open() && overlay::painted((output[0], output[1])).is_none());
    // (That the menu is closed is known to the window too.)
    key(0x21, false);
    assert!(!crate::panels::open());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_small_card_starts_as_the_smaller_console_unless_the_player_chose() {
    let of = |kept: Option<&str>, mib: u64| console_of(kept.map(str::to_owned), mib << 20);
    // (8 GB as Windows says it, a little less, and 6.)
    for small in [8192, 7957, 6144] {
        assert_eq!(of(None, small).as_deref(), Some("series-s"));
        assert_eq!(of(Some("series-x"), small).as_deref(), Some("series-x"));
    }
    assert_eq!(of(None, 10240), None);
    assert_eq!(of(None, 0), None);
    assert_eq!(of(Some("series-s"), 24576).as_deref(), Some("series-s"));
}

#[test]
fn the_memory_limit_has_a_step_just_below_every_card() {
    let crate::rows::Does::Now(steps) = crate::rows::ROWS.iter().find(|r| r.key == "card_budget").unwrap().does else { panic!("no steps") };
    let shown = extra::STARTS.iter().find(|s| s.key == "card_budget").unwrap();
    assert_eq!(shown.values.iter().map(|v| v.0).collect::<Vec<_>>(), steps, "the menu shows others");
    let steps: Vec<u32> = steps[1..].iter().map(|s| s.parse().unwrap()).collect();
    assert!(steps.is_sorted());
    for (card, below) in [(6, 1), (8, 1), (10, 1), (12, 1), (16, 2), (20, 2), (24, 2)] {
        assert!(steps.contains(&((card - below) * 1024)), "{card} GB");
    }
}

/// "Draw distance" says which of its rows it does not reach, and only while both are picked.
#[test]
fn draw_distance_names_the_rows_set_by_hand() {
    let said = |picked: &[(&str, &str)], key: &str| {
        let opts = SETTINGS.iter().map(|def| {
            let text = picked.iter().find(|p| p.0 == def.key).map(|p| p.1);
            let wanted = text.map(|text| def.choices.iter().position(|c| c.text == text).expect("a value of the row"));
            Opt { def, wanted, running: wanted, title: None, env: None, ready: true }
        });
        let s = State { file: file::File::parse(""), path: PathBuf::new(), opts: opts.collect(), menu: menu::Menu::default(), live: true };
        look::kept_from_draw_distance(&s, key)
    };
    let near = ("object_detail_distance", "1");
    let label = |key: &str| menu::setting_label(SETTINGS.iter().find(|d| d.key == key).unwrap()).to_owned();
    assert_eq!(said(&[("draw_distance", "150%"), near], "draw_distance"), Some(label("object_detail_distance")));
    assert_eq!(said(&[("draw_distance", "150%")], "draw_distance"), None);
    assert_eq!(said(&[near], "draw_distance"), None);
    assert_eq!(said(&[("draw_distance", "150%"), near], "object_detail_distance"), None);
}

/// The rows a mod with its own keyboard and mouse takes the sense from say so, and no others.
#[test]
fn the_rows_of_the_controls_say_when_a_mod_has_them() {
    let held: Vec<&str> = extra::STARTS.iter().map(|o| o.key).filter(|key| look::held_by_a_mod(key, true)).collect();
    assert_eq!(held, ["controls", "prompts", "pc_controls"]);
    assert!(!extra::STARTS.iter().any(|o| look::held_by_a_mod(o.key, false)));
}

/// More than 2x picked while Streamline holds an RTX 40 at that: said beside the row where it is picked.
#[test]
fn a_pick_streamline_does_not_reach_is_told() {
    let def = |key: &str| crate::panels::f1::base::settings::SETTINGS.iter().find(|d| d.key == key).unwrap();
    let row = def("frame_generation");
    let told: Vec<&str> = row.choices.iter().enumerate().filter(|(i, _)| look::picked_beyond_two(row, Some(*i), true)).map(|(_, c)| c.text).collect();
    assert_eq!(told, ["3x", "4x", "5x", "6x"]);
    assert!(!look::picked_beyond_two(row, None, true) && !look::picked_beyond_two(row, Some(3), false));
    assert!(!look::picked_beyond_two(def("frame_generator"), Some(1), true));
}

/// Nothing here reads `DARNER_CONTROLS`: a launcher from before that still sets it must not lock the rows.
#[test]
fn a_launcher_from_before_leaves_the_input_mode_to_the_menu() {
    let i = extra::start("controls").unwrap();
    assert_eq!(extra::STARTS[i].first, None);
    assert!(!extra::fixed(i));
}

#[test]
fn the_shader_heaps_row_goes_through_its_sizes() {
    let through = |back: bool, from: Option<u32>| {
        let mut at = vec![extra::next_heap(from, back)];
        for _ in 0..4 {
            at.push(extra::next_heap(at.last().copied(), back));
        }
        at
    };
    assert_eq!(through(false, None), [768, 1024, 2048, 2048, 2048]);
    assert_eq!(through(true, Some(2048)), [1024, 768, 512, 512, 512]);
    // (A size of the player's own, from another program.)
    assert_eq!((extra::next_heap(Some(1536), false), extra::next_heap(Some(1536), true)), (2048, 1024));
    assert_eq!((extra::next_heap(Some(4096), false), extra::next_heap(Some(4096), true)), (2048, 2048));
}

#[test]
fn what_the_menu_says_is_in_the_catalog_with_its_values() {
    use crate::panels::f1::base::core::i18n;
    for (key, values) in menu::said::ALL {
        let text = i18n::lookup(key).unwrap_or_else(|| panic!("{key} is not in the catalog"));
        for at in 0..=values {
            assert_eq!(text.contains(&format!("{{{at}}}")), at < values, "{key}: {text}");
        }
    }
}

/// The message after a key is bound names the other rows in the player's language, so it is told which rows they are.
#[test]
fn rows_that_share_a_key_are_told_as_rows_not_as_english_labels() {
    use base::mouse::{CONTROLS, rows_sharing_key};
    let shared: Vec<&str> = CONTROLS.iter().flat_map(|m| (1..=255).flat_map(move |vk| rows_sharing_key(m.key, vk))).collect();
    assert!(!shared.is_empty());
    assert!(shared.iter().all(|row| CONTROLS.iter().any(|m| m.key == *row)), "{shared:?}");
}
