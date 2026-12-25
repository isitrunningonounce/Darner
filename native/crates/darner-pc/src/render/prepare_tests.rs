use super::*;
use crate::render::compiled::Compiled;
use crate::render::compiled::tests::folder as test_folder;
use crate::render::bindings::tests::{COMPUTE, Data, PIXEL};
use crate::render::pack::{name, tests::{pack as pack_of, real}};
use crate::render::pipelines::tests::compiled as program;
use crate::render::testgpu::Gpu;

/// The other process of [`another_process_compiles_what_is_missing`]: its folder.
const OTHER: &str = "HUSTLER_TEST_COMPILES";

#[test]
fn nothing_is_missing_only_for_what_was_looked_at() {
    let folder = test_folder("ready");
    std::fs::create_dir_all(&folder).unwrap();
    let file = |name: &str, bytes: usize| {
        let path = folder.join(name);
        std::fs::write(&path, vec![1; bytes]).unwrap();
        path
    };
    let (pack, list, kept) = (file("render.pack", 100), file("render.pipelines", 50), file(compiled::LIST, 64 + 48));
    let from = |program: &str, head: &[u8]| Ready::new(&folder, Path::new(program), head, &[pack.clone(), list.clone(), folder.join("not there")]);
    let ready = |head: &[u8]| from(r"D:\Games\VI\larp.exe", head);
    assert!(!ready(b"a card").is(), "nobody looked yet");
    ready(b"a card").say(None).unwrap();
    assert!(ready(b"a card").is() && !ready(b"another driver").is());
    // Windows keeps its half for one path, however that is written.
    assert!(from(r"d:\games\vi\LARP.exe", b"a card").is() && !from(r"D:\Games\Other\larp.exe", b"a card").is());
    // More is kept than then: that is as good. Less: somebody deleted it.
    file(compiled::LIST, 64 + 2 * 48);
    assert!(ready(b"a card").is());
    file(compiled::LIST, 64);
    assert!(!ready(b"a card").is());
    std::fs::remove_file(&kept).unwrap();
    assert!(!ready(b"a card").is());
    file(compiled::LIST, 64 + 48);
    assert!(ready(b"a card").is());
    // Another list, or the same one as another file.
    file("render.pipelines", 51);
    assert!(!ready(b"a card").is());
    ready(b"a card").say(None).unwrap();
    let other = std::time::SystemTime::now() + Duration::from_secs(100);
    std::fs::File::options().write(true).open(&list).unwrap().set_modified(other).unwrap();
    assert!(!ready(b"a card").is());
    ready(b"a card").say(None).unwrap();
    assert!(ready(b"a card").is());
    ready(b"a card").no_longer();
    assert!(!ready(b"a card").is());
    // Where Windows keeps its half there is nothing any more.
    ready(b"a card").say(Some(&Place { name: "0".into(), made: 5, bytes: 7 })).unwrap();
    assert!(!ready(b"a card").is());
    // Cut short, or something else.
    let name = ready(b"a card").file.file_name().unwrap().to_string_lossy().into_owned();
    for bytes in [0, 8, 24, 47, 49] {
        file(&name, bytes);
        assert!(!ready(b"a card").is(), "{bytes} bytes");
    }
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn both_see_the_same_sheet() {
    let one = Shared::new().unwrap();
    // (The other process has a handle of its own for the same memory.)
    let mut same = HANDLE::default();
    // SAFETY: plain calls about this process.
    unsafe {
        use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
        use windows::Win32::System::Threading::GetCurrentProcess;
        let own = GetCurrentProcess();
        DuplicateHandle(own, one.memory.0, own, &mut same, 0, false, DUPLICATE_SAME_ACCESS).unwrap();
    }
    let other = Shared::of(Owned(same)).unwrap();
    assert_eq!((other.far(), other.names()), (Far::default(), Vec::new()));
    let far = Far { looked: 20, missing: 9, made: 3, work: 700, done: 500 };
    other.is(far);
    let names = [r"NVIDIA\DXCache\0002a91ab3aa6b95.nvph", r"D3DSCache\c20a976f3ebf293a\A.dxcache-shm"].map(str::to_owned);
    other.write(&names);
    assert_eq!((one.far(), one.names()), (far, names.to_vec()));
    // More than there is room for: whole names, as many as fit.
    let many: Vec<String> = (0..1000).map(|i| format!("a file with number {i:04}")).collect();
    other.write(&many);
    let read = one.names();
    assert_eq!(read, many[..read.len()]);
    assert_eq!(read.len(), (16 << 10) / (many[0].len() + 1));
}

#[test]
fn how_long_it_takes_follows_the_last_half_minute() {
    let (mut speed, began) = (Speed::default(), Instant::now());
    let far = |done, work| Far { looked: 7, missing: 5, made: 1, work, done };
    let mut at = |s: u64, done| speed.left(began + Duration::from_secs(s), far(done, 10_000)).map(|l| l.as_secs());
    assert_eq!((at(0, 0), at(3, 300)), (None, None), "too early to say");
    assert_eq!(at(10, 1000), Some(90));
    // From here on it is ten times slower; half a minute later nothing of the first is counted any more.
    for s in 11..=60 {
        at(s, 1000 + 10 * (s as u32 - 10));
    }
    assert_eq!(at(61, 1510), Some(849));
    assert_eq!(at(62, 10_000), Some(0));
    // Nothing done for long: nobody knows.
    let mut speed = Speed::default();
    assert_eq!((speed.left(began, far(5, 10)), speed.left(began + Duration::from_secs(9), far(5, 10))), (None, None));
}

#[test]
fn work_is_shared_and_can_be_broken_off() {
    let done = Mutex::new(Vec::new());
    let mut looked = 0;
    let whole = each(100, 4, &mut |n| {
        looked = n;
        true
    }, &|i| lock(&done).push(i));
    let mut all = lock(&done).clone();
    all.sort_unstable();
    assert_eq!((whole, all, looked), (true, (0..100).collect(), 100));
    // What is begun is brought to its end, and no more is begun.
    let count = AtomicUsize::new(0);
    let whole = each(1_000_000, 4, &mut |_| false, &|_| {
        std::thread::sleep(Duration::from_millis(1));
        count.fetch_add(1, Relaxed);
    });
    assert!(!whole && count.load(Relaxed) < 1000, "{}", count.load(Relaxed));
    assert!(each(0, 4, &mut |_| true, &|_| unreachable!()));
}

#[test]
fn what_is_wanted_most_goes_first_and_the_same_programs_not_at_once() {
    // A pipeline of a mesh and a pixel program, which cost as much as their sum.
    let of = |mesh: u64, pixel: u64| Pipeline { compute: None, mesh: Some(mesh), vertex: None, pixel: Some(pixel), graphics: None };
    let wanted = [
        (0, (of(1, 5), false)),
        (0, (of(1, 5), false)),
        (0, (of(90, 5), false)),
        // (Another form of the pixel program: the driver does not know that one.)
        (0, (of(1, 5), true)),
        (2, (of(1, 5), false)),
        (2, (of(1, 60), false)),
        (2, (of(300, 60), false)),
        (2, (of(1, 60), false)),
    ];
    let work = |p: &Pipeline| (p.mesh.unwrap() + p.pixel.unwrap()) as u32;
    let whole = |all: &[usize]| all.iter().map(|&i| (i, Missing::Whole)).collect::<Vec<_>>();
    let all = whole(&(0..wanted.len()).collect::<Vec<_>>());
    assert_eq!(in_turn(&wanted, &all, &work), [(2, 95), (0, 6), (3, 6), (1, AGAIN), (6, 360), (5, 61), (4, AGAIN), (7, AGAIN)]);
    // What was compiled in an earlier start is nothing the driver still knows.
    assert_eq!(in_turn(&wanted, &whole(&[1, 4, 7]), &work), [(1, 6), (7, 61), (4, AGAIN)]);
    assert!(in_turn(&wanted, &[], &work).is_empty());
    // Where the first half is kept, there is less to do.
    let some = [(5, Missing::Rest), (6, Missing::Rest), (7, Missing::Whole)];
    assert_eq!(in_turn(&wanted, &some, &work), [(6, 60), (5, 11), (7, AGAIN)]);
}

/// A first start: nobody has a list. What a program alone makes is compiled, under the name it has when the engine creates it, and nobody is told that
/// nothing is missing.
#[test]
fn without_a_list_the_compute_programs_are_compiled() {
    let Some(gpu) = Gpu::get() else { return };
    let source = |n: u32| format!("[numthreads({n}, 1, 1)] void main() {{}}");
    let (Some(one), Some(two)) = (program("cs_6_0", &source(1)), program("cs_6_0", &source(2))) else { return };
    let compute = || Data::of(COMPUTE).written();
    let pack = Arc::new(pack_of("alone", &[(7, 3, 0, compute(), one), (8, 3, 0, compute(), two), (7, 2, 0, Data::of(PIXEL).written(), b"draws".to_vec())]));
    let of: Vec<_> = alone(&pack).iter().map(|p| (p.compute, p.mesh, p.vertex, p.pixel, p.graphics.is_none())).collect();
    assert_eq!(of, [7, 8].map(|h| (Some(h), None, None, None, true)));
    let folder = test_folder("alone");
    let kept = Compiled::open(&folder, compiled::card(&gpu.device).unwrap()).unwrap();
    let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(kept)).unwrap();
    let run = |lists: &[PathBuf]| {
        let last = std::cell::Cell::new(Far::default());
        let (_, whole) = all(&pipelines, &pack, lists, Vec::new(), 2, None, &HashMap::new(), &|far| (last.set(far), true).1).unwrap();
        (last.get().missing, last.get().made, whole)
    };
    let no_list = [folder.join("not there")];
    assert_eq!(run(&no_list), (2, 2, false));
    assert_eq!(run(&no_list), (0, 0, false), "the next start has nothing left to do and still no list");
    // The engine's own words for one of them: that is the same pipeline, and with a list everything can be there.
    let mut words = vec![1, 5];
    words.extend(7u64.to_le_bytes());
    words.push(0);
    let list = folder.join("some.pipelines");
    std::fs::write(&list, [&created::TAG[..], &(words.len() as u32).to_le_bytes(), &words].concat()).unwrap();
    assert_eq!(run(&[list]), (0, 0, true));
    drop(pipelines);
    let _ = std::fs::remove_dir_all(&folder);
}

/// Some pipelines of the engine's own list, as a list of its own.
fn some_of(list: &Path, every: usize, most: usize, to: &Path) -> usize {
    let have = std::fs::read(list).unwrap();
    let mut rest = &have[8..];
    let (mut out, mut n, mut taken) = (have[..8].to_vec(), 0, 0);
    while let Some((len, _)) = rest.split_first_chunk::<4>() {
        let (record, more) = rest.split_at(4 + u32::from_le_bytes(*len) as usize);
        if n % every == 0 && taken < most {
            out.extend(record);
            taken += 1;
        }
        (rest, n) = (more, n + 1);
    }
    std::fs::write(to, out).unwrap();
    taken
}

/// Both sides, with the game's own programs and the card: the other process compiles what is missing, says how far it is, ends when nobody wants to wait
/// any more, and the next one goes on there. What Windows has of it is known for as long as it is there.
#[test]
fn another_process_compiles_what_is_missing() {
    let Some(gpu) = Gpu::get() else { return };
    let pack = real();
    let engine = pack.with_extension("pipelines");
    let work_in = |folder: &Path| (folder.join("kept"), folder.join("some.pipelines"));
    let open = |folder: &Path| Compiled::open(folder, compiled::card(&gpu.device).unwrap());
    if let Some(folder) = std::env::var_os(OTHER).map(PathBuf::from) {
        let (kept, list) = work_in(&folder);
        let pack = Arc::new(Pack::open(&pack).unwrap());
        let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(open(&kept).unwrap())).unwrap();
        let pipelines = pipelines.finishing(finished(&gpu.device, Some(&kept)));
        let ended = work(pipelines, &pack, &[list], Vec::new(), 4, ByGame::handed());
        gone(if ended.is_ok() { 0 } else { 5 });
    }
    if !pack.is_file() || !engine.is_file() {
        eprintln!("the game's programs are not here: {}", pack.display());
        return;
    }
    let folder = test_folder("another");
    let (kept, list) = work_in(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let half = some_of(&engine, 1500, 24, &list) as u32;
    let other = || {
        let mut other = Command::new(std::env::current_exe().unwrap());
        other.args(["--exact", "render::prepare::tests::another_process_compiles_what_is_missing", "--test-threads=1"]).env(OTHER, &folder);
        other.stdout(std::process::Stdio::null());
        other
    };
    // Nobody wants to wait at all.
    assert_eq!(by_another(other(), &mut |_| false).unwrap().0, false);
    let first = open(&kept).unwrap().len() as u32;
    assert!(first <= half);
    // The next one has the rest to do, one with a longer list what is new in it; and then there is nothing left.
    let mut last = Far::default();
    let mut whole = || {
        let look = &mut |far| {
            last = far;
            true
        };
        let (came, names) = by_another(other(), look).unwrap();
        assert!(came);
        assert_eq!(last.done, last.work);
        assert!(last.work >= last.missing * AGAIN.div_ceil(REST));
        (last, names)
    };
    let made = |far: Far| (far.made, far.missing);
    assert_eq!(made(whole().0), (half - first, half - first));
    assert_eq!(open(&kept).unwrap().len() as u32, half);
    let n = some_of(&engine, 1500, 48, &list) as u32;
    assert_eq!(made(whole().0), (n - half, n - half));
    assert_eq!(open(&kept).unwrap().len() as u32, n);
    let (far, names) = whole();
    // (Also then it says that it is at work.)
    assert_eq!((made(far), far.looked), ((0, 0), n));
    // Somebody emptied Windows' folder, as far as this knows: the other half is made of all of them, and no first one.
    if let Some(place) = Place::among(&names) {
        assert!(place.is_there() && place.bytes > 0);
        let list = || std::fs::read_dir(&kept).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|f| f.starts_with("finished-"));
        assert_eq!(list().collect::<Vec<_>>(), [format!("finished-{}.bin", place.name)]);
        std::fs::remove_file(kept.join(list().next().unwrap())).unwrap();
        assert_eq!(made(whole().0), (n, n));
        assert_eq!(open(&kept).unwrap().len() as u32, n);
        assert_eq!(made(whole().0), (0, 0));
    }
    // One that cannot do it says so: here somebody else writes the files.
    let held = open(&kept).unwrap();
    let why = by_another(other(), &mut |_| true).unwrap_err();
    assert!(why.contains("ended with"), "{why}");
    drop(held);
    // And one that is not there.
    assert!(by_another(Command::new(folder.join("nobody.exe")), &mut |_| true).is_err());
    let _ = std::fs::remove_dir_all(&folder);
}

/// A driver whose compiler crashes on one pipeline, takes memory without end over another, and crashes once on a third: all others are made, the two are
/// on the list, and the next start does not come near them. (Programs of our own: the game's are not needed.)
#[test]
fn a_pipeline_the_driver_crashes_on_does_not_stop_the_others() {
    use crate::render::broken::tests::{CRASHES, ONCE, TAKEN, crash_on_purpose};
    const OF: &str = "HUSTLER_TEST_CRASHING";
    const ALL: u64 = 12;
    let Some(gpu) = Gpu::get() else { return };
    let open = |folder: &Path| Compiled::open(folder, compiled::card(&gpu.device).unwrap()).unwrap();
    let files = |folder: &Path| (folder.join("kept"), folder.join("some.pack"), folder.join("some.pipelines"), folder.join("starts"));
    if let Some(folder) = std::env::var_os(OF).map(PathBuf::from) {
        let (kept, pack, list, starts) = files(&folder);
        let before = std::fs::read(&starts).unwrap_or_default();
        std::fs::write(&starts, [&before[..], b"x"].concat()).unwrap();
        darner_core::logging::init();
        crash_on_purpose(&"the start");
        let before = Memory::now().unwrap().own;
        filling::watch(move |now| now.own > before + 6 * TAKEN as u64);
        let pack = Arc::new(Pack::open(&pack).unwrap());
        let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(open(&kept))).unwrap();
        let pipelines = pipelines.finishing(finished(&gpu.device, Some(&kept))).without(known_broken(&gpu.device, Some(&kept)));
        let ended = work(pipelines, &pack, &[list], Vec::new(), 4, ByGame::handed());
        gone(if ended.is_ok() { 0 } else { 5 });
    }
    let folder = test_folder("crashing");
    std::fs::create_dir_all(folder.join("kept")).unwrap();
    let (kept, pack, list, starts) = files(&folder);
    let mut programs = Vec::new();
    for hash in 1..=ALL {
        let Some(code) = program("cs_6_0", &format!("[numthreads({hash}, 1, 1)] void main() {{}}")) else { return };
        programs.push((hash, 3, 0, Data::of(COMPUTE).written(), code));
    }
    std::fs::write(&pack, crate::render::pack::tests::written(&programs)).unwrap();
    let words = |hash: u64| [&[1, 5][..], &hash.to_le_bytes(), &[0]].concat();
    let records = (1..=ALL).flat_map(|hash| [&(words(hash).len() as u32).to_le_bytes()[..], &words(hash)].concat());
    std::fs::write(&list, created::TAG.iter().copied().chain(records).collect::<Vec<u8>>()).unwrap();
    // (From a place of its own, always the same: Windows' file of finished code belongs to the path, and the tests beside this one use it, too.)
    let program = folder.with_file_name("crashing.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let start = |crashes: &str| {
        let mut other = Command::new(&program);
        other.args(["--exact", "render::prepare::tests::a_pipeline_the_driver_crashes_on_does_not_stop_the_others", "--test-threads=1"]);
        other.env(OF, &folder).env(CRASHES, crashes).env(ONCE, folder.join("crashed")).stdout(std::process::Stdio::null());
        let _ = std::fs::remove_file(&starts);
        let mut all = Vec::new();
        let came = by_another(other, &mut |far| (all.push(far), true).1).map(|(whole, _)| whole);
        (came, *all.last().unwrap(), std::fs::read(&starts).unwrap().len(), all.is_sorted_by_key(|far| far.done))
    };
    let named = || {
        let text = std::fs::read_to_string(kept.join(broken::FILE)).unwrap_or_default();
        let mut all: Vec<String> = text.lines().skip(1).map(|line| line.split_once(' ').unwrap().1.to_owned()).collect();
        all.sort();
        all
    };
    const CRASHING: &str = "0000000000000003,0000000000000008!,0000000000000005?";
    let (came, far, count, forward) = start(CRASHING);
    println!("{came:?}, {far:?}, {count} starts");
    assert_eq!(came, Ok(true));
    assert!(forward && far.made == far.missing && far.done == far.work, "{far:?}");
    assert_eq!(named(), ["compute 0000000000000003", "compute 0000000000000008"]);
    assert_eq!(open(&kept).len() as u64, ALL - 2);
    // Each of the two crashed twice, among others or alone; the third once at the most by itself.
    assert!((4..=6).contains(&count), "{count} starts");
    // The next start leaves them alone and has nothing left to do.
    let (came, far, count, _) = start(CRASHING);
    assert_eq!((came, far.looked as u64, far.missing, count), (Ok(true), ALL, 0, 1));
    // In play their draws have nothing to wait for, and the reason has the name; the others come from disk.
    {
        let pack = Arc::new(Pack::open(&pack).unwrap());
        let pipelines = Pipelines::with(&gpu.device, pack, 2, Some(open(&kept))).unwrap().without(known_broken(&gpu.device, Some(&kept)));
        let of = |hash| Pipeline { compute: Some(hash), mesh: None, vertex: None, pixel: None, graphics: None };
        let made = [3, 4, 5].map(|hash| pipelines.get(&of(hash), false));
        let there = made.each_ref().map(|made| made.wait(Duration::from_secs(20)).is_some());
        assert_eq!((there, pipelines.stats().from_disk), ([false, true, true], 2));
        let why = made[0].failed().unwrap();
        println!("{why}");
        assert!(why.starts_with("compute 0000000000000003: this driver's compiler crashes on it"), "{why}");
        assert_eq!(pipelines.keep(&of(3), false), Ok(false));
    }
    // Where it crashes whatever it does, it ends after a few tries, and no pipeline is blamed.
    let (came, _, count, _) = start("the start");
    assert!(came.is_err_and(|why| why.contains("ended with")) && count == Runs::IDLE as usize, "{count} starts");
    assert_eq!(named().len(), 2);
    let _ = std::fs::remove_file(&program);
    let _ = std::fs::remove_dir_all(&folder);
}

/// What it costs to have the engine's pipelines compiled: one line for each of some of them, in the file `HUSTLER_TEST_COSTS`. For the order they are
/// compiled in, and for saying how long it takes. It tells nothing in a program the driver already keeps something for: start it under a new name.
/// `HUSTLER_TEST_HOW`: `random` (so many as `HUSTLER_TEST_COUNT`), or `same` (some of each pixel program's, one after another).
#[test]
#[ignore = "a measurement"]
fn what_a_pipeline_costs() {
    let Some(gpu) = Gpu::get() else { return };
    let variable = |name: &str| std::env::var(name).ok();
    let pack = Arc::new(Pack::open(&real()).unwrap());
    let all = created::pipelines(&real().with_extension("pipelines")).unwrap();
    let count = |of: &dyn Fn(&Pipeline) -> Option<(u64, u64)>| all.iter().filter_map(of).collect::<std::collections::HashSet<_>>().len();
    println!(
        "{} pipelines: {} of compute ({} programs), {} without a pixel program ({} programs before it), {} pixel programs, {} pairs with one",
        all.len(),
        all.iter().filter(|p| p.compute.is_some()).count(),
        count(&|p| p.compute.map(|c| (c, 0))),
        all.iter().filter(|p| p.compute.is_none() && p.pixel.is_none()).count(),
        count(&|p| if p.compute.is_none() && p.pixel.is_none() { p.mesh.or(p.vertex).map(|v| (v, 0)) } else { None }),
        count(&|p| p.pixel.map(|p| (p, 0))),
        count(&|p| p.pixel.map(|x| (x, p.mesh.or(p.vertex).unwrap_or(0)))),
    );
    // (A plain row of numbers that looks like chance, the same every time.)
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut chance = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let most: usize = variable("HUSTLER_TEST_COUNT").and_then(|n| n.parse().ok()).unwrap_or(1500);
    // Groups: the pipelines of one are compiled one after another.
    let groups: Vec<Vec<usize>> = if variable("HUSTLER_TEST_HOW").as_deref() == Some("same") {
        let mut of = std::collections::BTreeMap::<u64, Vec<usize>>::new();
        all.iter().enumerate().filter_map(|(i, p)| Some((p.pixel?, i))).for_each(|(p, i)| of.entry(p).or_default().push(i));
        let mut many: Vec<_> = of.into_values().filter(|g| g.len() >= 6).collect();
        (0..most.min(many.len())).map(|_| many.swap_remove(chance(many.len()))).map(|g| g.into_iter().take(6).collect()).collect()
    } else {
        (0..most).map(|_| vec![chance(all.len())]).collect()
    };
    let folder = test_folder("costs");
    let kept = Compiled::open(&folder, compiled::card(&gpu.device).unwrap()).unwrap();
    let pipelines = Pipelines::with(&gpu.device, pack.clone(), 0, Some(kept)).unwrap();
    let lines = Mutex::new(vec!["group,place,index,kind,first,pixel,first_bytes,pixel_bytes,ms".to_owned()]);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() - 2);
    let began = Instant::now();
    each(groups.len(), threads, &mut |_| true, &|g| {
        for (place, &i) in groups[g].iter().enumerate() {
            let p = &all[i];
            let (first, stage) = if let Some(c) = p.compute { (c, Stage::Compute) } else if let Some(m) = p.mesh { (m, Stage::Mesh) } else { (p.vertex.unwrap_or(0), Stage::Vertex) };
            let bytes = |hash: u64, stage| pack.find(hash, stage).map_or(0, |f| f.code.len());
            let pixel = p.pixel.map_or(0, |h| bytes(h, Stage::Pixel));
            let began = Instant::now();
            let made = pipelines.keep(p, false);
            let ms = began.elapsed().as_secs_f64() * 1000.0;
            if made == Ok(true) {
                let line = format!("{g},{place},{i},{},{first:x},{:x},{},{pixel},{ms:.2}", name(stage), p.pixel.unwrap_or(0), bytes(first, stage));
                lock(&lines).push(line);
            }
        }
    });
    let lines = lock(&lines).join("\n");
    println!("{} compiled in {:.1} s with {threads} threads", lines.lines().count() - 1, began.elapsed().as_secs_f64());
    if let Some(file) = variable("HUSTLER_TEST_COSTS") {
        std::fs::write(file, lines).unwrap();
    }
    println!("kept beside it: {:?}", driver::files());
    drop(pipelines);
    let _ = std::fs::remove_dir_all(&folder);
}

/// What is to be compiled anew goes, and what says what there is to compile stays.
#[test]
fn a_new_beginning_takes_away_only_what_can_be_compiled_again() {
    let at = std::env::temp_dir().join(format!("larp-again-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&at);
    std::fs::create_dir_all(&at).unwrap();
    let there = || {
        let mut all: Vec<_> = std::fs::read_dir(&at).unwrap().flatten().map(|f| f.file_name().into_string().unwrap()).collect();
        all.sort();
        all
    };
    for name in ["pipelines.bin", "pipelines.list", "broken.txt", "ready-1.bin", "finished-2.bin", "created.bin", "drawn.bin", "places.bin", "ready-notes.txt"] {
        std::fs::write(at.join(name), "x").unwrap();
    }
    assert_eq!(gone_from(&at, false).unwrap(), 1);
    assert_eq!(there().len(), 8);
    assert_eq!(gone_from(&at, true).unwrap(), 4);
    assert_eq!(there(), ["created.bin", "drawn.bin", "places.bin", "ready-notes.txt"]);
    std::fs::remove_dir_all(&at).unwrap();
}

/// A start the menu asks for to have pipelines made does so, though darner.exe wanted no look in the start before; any other start heeds that, and
/// what the player says themself always counts.
#[test]
fn a_new_beginning_is_not_kept_from_looking() {
    const AT: &str = "HUSTLER_TEST_AGAIN";
    let Some(at) = std::env::var_os(AT).map(PathBuf::from) else {
        for (anew, asked, stays) in [("clear", "later: no room", false), ("look", "later: ", false), ("", "later: no room", true), ("clear", "0", true)] {
            let at = std::env::temp_dir().join(format!("larp-look-{}", std::process::id()));
            std::fs::create_dir_all(at.join("pc")).unwrap();
            let mut other = Command::new(std::env::current_exe().unwrap());
            other.args(["--exact", "render::prepare::tests::a_new_beginning_is_not_kept_from_looking"]).env(AT, &at).env(LOOKS, asked).env("STAYS", if stays { asked } else { "" });
            if anew.is_empty() { other.env_remove(ANEW) } else { other.env(ANEW, anew) };
            let said = other.output().unwrap();
            assert!(said.status.success(), "{anew} {asked}: {}", String::from_utf8_lossy(&said.stdout));
            std::fs::remove_dir_all(&at).unwrap();
        }
        return;
    };
    begins_again(&Places { programs: at.join("render.pack"), pipelines: at });
    assert_eq!(std::env::var(LOOKS).unwrap_or_default(), std::env::var("STAYS").unwrap());
    assert!(std::env::var(ANEW).is_err());
    assert_eq!((not_now("later: 5 GB are free"), not_now("0"), not_now("")), (Some("5 GB are free"), None, None));
}
