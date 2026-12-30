//! Whether a card of this PC can draw what the native program asks of it, before anything is made for it: the same questions as the program's own
//! (`native/`'s `render/card.rs`), asked in a process of its own (`darner native-card`), so that a driver that fails here ends
//! nobody else.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::Interface;

const CAN: &str = "card: ";
const CANNOT: &str = "no card: ";
/// What it says on the way, for a crash before the answer: the card it asks now, a card that cannot do all of it, and where it crashed.
const ASKS: &str = "asks: ";
const REFUSED: &str = "refused: ";
const FAULT: &str = "fault: ";
/// In the answer, of a card without memory the processor writes in place: the native program copies what the processor writes to it, which is slower.
const BY_COPIES: &str = ", without Resizable BAR";
/// It takes a second at most, but on a busy PC, or while a virus scanner looks at a new `darner.exe`, it took more than 30.
const PATIENCE: Duration = Duration::from_secs(120);

/// The card the native program would take, with its driver's version. `Err`: there is none, and what each lacks. `cvv`:
/// the native program will ask NVIDIA's driver for the memory the processor writes, where Windows has none.
///
/// Once more where it could not be asked: the driver's first answer after an update or a new card has failed where the second one came.
pub(super) fn ask(cvv: bool) -> Result<String> {
    once(cvv).and_then(|said| said).or_else(|why| match why.is::<Lacks>() {
        true => Err(why),
        false => {
            println!("native         {why:#}; it is asked once more");
            once(cvv)?
        }
    })
}

/// What the program needs and no card of this PC has.
#[derive(Debug)]
struct Lacks(String);

impl std::fmt::Display for Lacks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Lacks {}

fn once(cvv: bool) -> Result<Result<String>> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut other = Command::new(std::env::current_exe()?);
    other.arg("native-card").env("DARNER_CVV", if cvv { "1" } else { "0" }).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    let mut other = other.spawn().context("asking the graphics card")?;
    let began = Instant::now();
    let ended = loop {
        if let Some(ended) = other.try_wait()? {
            break ended;
        }
        if began.elapsed() > PATIENCE {
            let _ = other.kill();
            let _ = other.wait();
            bail!("the graphics card did not say what it can do within {} s", PATIENCE.as_secs());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut said = String::new();
    other.stdout.take().context("what the card said")?.read_to_string(&mut said)?;
    read(&said).with_context(|| format!("the graphics card could not be asked ({ended}){}", until(&said)))
}

/// How far it came without an answer: the card that was being asked, the file it crashed in, and what the cards before that lack.
fn until(said: &str) -> String {
    let all = |what: &str| said.lines().filter_map(|line| line.strip_prefix(what)).map(str::trim).collect::<Vec<_>>();
    let (asked, refused, fault) = (all(ASKS), all(REFUSED), all(FAULT));
    let mut far = String::new();
    if asked.len() > refused.len() {
        far += &format!(": {}", asked[asked.len() - 1]);
    }
    if let Some(fault) = fault.first() {
        far += &format!(", in {fault}");
    }
    if !refused.is_empty() {
        far += &format!(" ({})", refused.join("; "));
    }
    far
}

/// Has the place of a crash in this process said ([`FAULT`]): most often it is the driver's, or another program's file beside `darner.exe`.
pub(super) fn say_where_it_crashes() {
    use windows_sys::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
    unsafe extern "system" fn crashed(all: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows' own description of the crash.
        let at = unsafe { (*(*all).ExceptionRecord).ExceptionAddress } as usize;
        println!("{FAULT}{}", darner_loader::locate(at));
        // (Windows writes it down as it does any other.)
        0
    }
    // SAFETY: a function that is always there.
    unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
}

/// What a player can do for a card that [`ask`] says has no Resizable BAR (`None`: it has). `asked`: NVIDIA's driver was asked for it already and has none,
/// which it also says with Resizable BAR on (on PCs with Windows 10).
pub(super) fn without_resizable_bar(card: &str, asked: bool) -> Option<&'static str> {
    card.contains(&format!("{BY_COPIES}{KIND}")).then(|| match (card.contains("NVIDIA"), asked) {
        (false, _) => "is it on in the BIOS?",
        (_, false) => "is it on in the BIOS? If it is, F1 > Memory > NVAPI CPU-Visible VRAM gets it from NVIDIA's driver",
        (_, true) => "is it on in the BIOS? NVIDIA's driver gives none of it here either: if it is on, only Windows 11 24H2 or later has it for this PC",
    })
}

/// What the answer ends with: the kind of card its programs are made for (`darner_pack::Card`).
const KIND: &str = ", programs for ";

/// The kind of card in what [`ask`] says.
pub(super) fn kind(card: &str) -> &str {
    card.rsplit_once(KIND).map_or("", |c| c.1)
}

/// The kind of a card, by its maker's number and its own and the most lanes of a wave it runs, as Darner tells its converter.
fn kind_of(maker: u32, number: u32, device: &ID3D12Device, rays: bool) -> darner_pack::Card {
    let mut waves = D3D12_FEATURE_DATA_D3D12_OPTIONS1::default();
    // SAFETY: a structure of the size the query writes. Where the device does not know it, it stays at nought.
    let known = unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS1, (&raw mut waves).cast(), size_of_val(&waves) as u32) }.is_ok();
    kind_by(maker, number, if known { waves.WaveLaneCountMax } else { 32 }, rays, |name| std::env::var(name).is_ok_and(|on| on.trim() == "1"))
}

/// `asked`: whether the player turned that variable on.
fn kind_by(maker: u32, number: u32, lanes: u32, rays: bool, asked: impl Fn(&str) -> bool) -> darner_pack::Card {
    let amd = maker == 0x1002;
    let rdna2 = amd && darner_pack::is_rdna2(number);
    let going_on = rdna2 && asked("DARNER_KILLS_GO_ON");
    let cleaned = amd && !rdna2 && asked("DARNER_AMD_CLEAN_UP");
    darner_pack::Card { nvidia: maker == 0x10de, amd, rdna2, going_on, cleaned, lanes, rays }
}

fn read(said: &str) -> Option<Result<String>> {
    said.lines().find_map(|line| {
        let can = line.strip_prefix(CAN).map(|card| Ok(card.trim().to_owned()));
        can.or_else(|| line.strip_prefix(CANNOT).map(|why| Err(Lacks(why.trim().to_owned()).into())))
    })
}

/// Libraries of Windows' that mods, unlockers of frame generation and upscalers bring under the same name, to be loaded in their place.
const OFTEN_REPLACED: [&str; 12] = [
    "winmm.dll", "version.dll", "dxgi.dll", "d3d12.dll", "d3d11.dll", "dbghelp.dll", "winhttp.dll", "wininet.dll", "dinput8.dll", "dsound.dll", "xinput1_4.dll",
    "nvapi64.dll",
];

/// Takes Windows' own of [`OFTEN_REPLACED`] before anybody asks for one by its name. A driver does while it is asked here, and may let go of it again:
/// another program's beside `darner.exe` would be taken for it, and go while a thread of its own still runs in it, or change what the card says. This
/// process has no use for those; the game's gets them as before. (Behind `agility::choose`: `d3d12.dll` reads the version it says when it is loaded.)
pub(super) fn windows_own_libraries() {
    take_windows_own(|_| true);
}

/// The same for the start itself, which asks for the card's name, plays the sounds of the choice of players and lets a driver load what it wants: one
/// with a mod's `winmm.dll` beside `darner.exe` ended without a word, where the question about the card, which has Windows' own, went well.
/// (`d3d12.dll` is left out: nothing here makes a device, and it must not be there before `agility::choose`.)
pub(super) fn windows_own_libraries_for_the_start() {
    take_windows_own(|name| name != "d3d12.dll");
}

/// What of [`OFTEN_REPLACED`] lies in `folder`, with its size: a mod's, or another program's. For the log, which said nothing of them where a start failed.
pub(super) fn of_others(folder: &std::path::Path) -> Option<String> {
    let there: Vec<String> = OFTEN_REPLACED.iter().filter_map(|name| Some(format!("{name} ({} bytes)", std::fs::metadata(folder.join(name)).ok().filter(|m| m.is_file())?.len()))).collect();
    (!there.is_empty()).then(|| there.join(", "))
}

fn take_windows_own(which: impl Fn(&str) -> bool) {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    for name in OFTEN_REPLACED.into_iter().filter(|name| which(name)) {
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: a name that ends in nought; Windows' own libraries, which stay until the process ends. (One that is not there: nothing happens.)
        unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    }
}

/// The answer, as the line [`ask`] reads.
pub(super) fn look() -> String {
    match find() {
        Ok(card) => format!("{CAN}{card}"),
        Err(why) => format!("{CANNOT}{why}"),
    }
}

#[derive(Clone, Copy, Default)]
struct Can {
    model: i32,
    binding: i32,
    tiles: i32,
    mesh: i32,
    rays: i32,
    barriers: bool,
    in_place: bool,
}

impl Can {
    fn of(device: &ID3D12Device) -> Can {
        /// Noughts where the device does not know the group.
        ///
        /// # Safety
        /// `T` is the structure for `group`.
        unsafe fn asked<T: Default>(device: &ID3D12Device, group: D3D12_FEATURE, mut said: T) -> T {
            // SAFETY: the caller's: a structure of the size the query writes.
            let known = unsafe { device.CheckFeatureSupport(group, (&raw mut said).cast(), size_of::<T>() as u32) }.is_ok();
            if known { said } else { T::default() }
        }
        // SAFETY: plain queries, each with the structure it is for.
        unsafe {
            let model = D3D12_FEATURE_DATA_SHADER_MODEL { HighestShaderModel: D3D_SHADER_MODEL_6_6 };
            let plain = asked(device, D3D12_FEATURE_D3D12_OPTIONS, D3D12_FEATURE_DATA_D3D12_OPTIONS::default());
            Can {
                model: asked(device, D3D12_FEATURE_SHADER_MODEL, model).HighestShaderModel.0,
                binding: plain.ResourceBindingTier.0,
                tiles: plain.TiledResourcesTier.0,
                mesh: asked(device, D3D12_FEATURE_D3D12_OPTIONS7, D3D12_FEATURE_DATA_D3D12_OPTIONS7::default()).MeshShaderTier.0,
                rays: asked(device, D3D12_FEATURE_D3D12_OPTIONS5, D3D12_FEATURE_DATA_D3D12_OPTIONS5::default()).RaytracingTier.0,
                barriers: asked(device, D3D12_FEATURE_D3D12_OPTIONS12, D3D12_FEATURE_DATA_D3D12_OPTIONS12::default()).EnhancedBarriersSupported.as_bool(),
                in_place: asked(device, D3D12_FEATURE_D3D12_OPTIONS16, D3D12_FEATURE_DATA_D3D12_OPTIONS16::default()).GPUUploadHeapSupported.as_bool()
                    || darner_gpu::nvapi::gives(device),
            }
        }
    }

    /// It traces rays out of ordinary programs. Else the native program runs with ray tracing off.
    fn traces(self) -> bool {
        self.rays >= D3D12_RAYTRACING_TIER_1_1.0
    }

    fn lacks(self) -> Vec<&'static str> {
        [
            (self.model >= D3D_SHADER_MODEL_6_6.0, "shader model 6.6"),
            (self.binding >= D3D12_RESOURCE_BINDING_TIER_3.0, "resource binding tier 3"),
            (self.tiles >= D3D12_TILED_RESOURCES_TIER_2.0, "tiled resources tier 2"),
            (self.mesh >= D3D12_MESH_SHADER_TIER_1.0, "mesh shaders"),
            (self.barriers, "enhanced barriers"),
        ]
        .into_iter()
        .filter_map(|(can, what)| (!can).then_some(what))
        .collect()
    }
}

/// Which Direct3D runtime this process has, once there is a device: the one Darner carries, or Windows' own.
fn runtime() -> String {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    const NAME: &[u16] = &[b'D' as u16, b'3' as u16, b'D' as u16, b'1' as u16, b'2' as u16, b'C' as u16, b'o' as u16, b'r' as u16, b'e' as u16, 0];
    let mut path = [0u16; 1024];
    // SAFETY: a name that ends in nought, and room of the size it is told.
    let long = unsafe {
        let core = GetModuleHandleW(NAME.as_ptr());
        if core.is_null() { 0 } else { GetModuleFileNameW(core, path.as_mut_ptr(), path.len() as u32) }
    };
    if long == 0 {
        return "Direct3D runtime not known".into();
    }
    let file = std::path::PathBuf::from(std::ffi::OsString::from_wide(&path[..long as usize]));
    match std::fs::read(file).ok().and_then(|core| crate::agility::agility_version(&core)) {
        Some(version) => format!("Direct3D runtime 1.{version}"),
        None => "Windows' own Direct3D runtime".into(),
    }
}

/// The first card that can do all of it, in the order the native program looks at them.
fn find() -> Result<String, String> {
    let mut refused = Vec::new();
    // SAFETY: plain creations and queries.
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(|e| format!("Windows lists no graphics cards: {e}"))?;
        let all = (0..).map_while(|i| factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok());
        for card in all {
            let Ok(said) = card.GetDesc1() else { continue };
            if said.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&said.Description).trim_end_matches('\0').trim().to_owned();
            println!("{ASKS}{name}");
            let mut device: Option<ID3D12Device> = None;
            let made = D3D12CreateDevice(&card, D3D_FEATURE_LEVEL_12_0, &mut device);
            let Some(device) = made.ok().and(device) else {
                refused.push(format!("{name} makes no Direct3D 12 device"));
                println!("{REFUSED}{name} makes no Direct3D 12 device");
                continue;
            };
            let can = Can::of(&device);
            let lacks = can.lacks();
            let driver = card.CheckInterfaceSupport(&IDXGIDevice::IID).unwrap_or(0) as u64;
            let version: Vec<_> = (0..4).rev().map(|i| (driver >> (16 * i) & 0xffff).to_string()).collect();
            if lacks.is_empty() {
                let how = if can.in_place { "" } else { BY_COPIES };
                return Ok(format!("{name}, driver {}{how}{KIND}{}", version.join("."), kind_of(said.VendorId, said.DeviceId, &device, can.traces())));
            }
            // (With the driver's version and Direct3D's: either may lack what the card can do.)
            let why = format!("{name}, driver {}, {}, lacks {}", version.join("."), runtime(), lacks.join(", "));
            println!("{REFUSED}{why}");
            refused.push(why);
        }
    }
    Err(if refused.is_empty() { "this PC has no graphics card".into() } else { refused.join("; ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_told_all_it_lacks() {
        assert_eq!(Can::default().lacks().len(), 5);
        let enough = Can { model: 0x66, binding: 3, tiles: 2, mesh: 10, rays: 11, barriers: true, in_place: true };
        assert!(enough.lacks().is_empty());
        assert_eq!(Can { mesh: 0, ..enough }.lacks(), ["mesh shaders"]);
        // (With ray tracing off.)
        let without = [Can { rays: 10, ..enough }, Can { rays: 0, ..enough }];
        assert!(enough.traces() && without.iter().all(|c| c.lacks().is_empty() && !c.traces()));
        assert_eq!(Can { model: 0x65, barriers: false, ..enough }.lacks().len(), 2);
        assert!(Can { in_place: false, ..enough }.lacks().is_empty(), "what the processor writes goes by copies there");
    }

    #[test]
    fn only_a_card_of_nvidias_is_told_of_its_driver() {
        let of = |name: &str, how: &str| format!("{name}, driver 32.0.16.2140{how}{KIND}other-32");
        let (nvidia, amd) = ("NVIDIA GeForce RTX 1", "AMD Radeon RX 1");
        assert!(without_resizable_bar(&of(nvidia, BY_COPIES), false).unwrap().contains("F1 > Memory"));
        assert!(without_resizable_bar(&of(nvidia, BY_COPIES), true).unwrap().contains("Windows 11 24H2"));
        for asked in [false, true] {
            assert_eq!(without_resizable_bar(&of(amd, BY_COPIES), asked), Some("is it on in the BIOS?"));
            assert_eq!([nvidia, amd].map(|name| without_resizable_bar(&of(name, ""), asked)), [None; 2]);
        }
        assert_eq!(kind(&of(amd, BY_COPIES)), "other-32");
    }

    #[test]
    fn a_kind_of_card_is_as_the_player_asked() {
        // RX 6600, RX 7900 XTX, RTX 4090, Arc A770.
        let words = |asked: &str| [(0x1002, 0x73ff, 64), (0x1002, 0x744c, 64), (0x10de, 0x2684, 32), (0x8086, 0x56a0, 32)].map(|(maker, number, lanes)| kind_by(maker, number, lanes, true, |name| name == asked).to_string());
        assert_eq!(words(""), ["amd-64-rdna2", "amd-64-later", "nvidia-32", "other-32"]);
        assert_eq!(words("DARNER_AMD_CLEAN_UP"), ["amd-64-rdna2", "amd-64-later-cleaned", "nvidia-32", "other-32"]);
        assert_eq!(words("DARNER_KILLS_GO_ON"), ["amd-64-rdna2-going-on", "amd-64-later", "nvidia-32", "other-32"]);
    }

    #[test]
    fn the_answer_comes_through_among_other_lines() {
        assert_eq!(read("D3D12 runtime: x\ncard: Card 1, driver 32.0\r\n").unwrap().unwrap(), "Card 1, driver 32.0");
        assert_eq!(read("no card: Card 1 lacks mesh shaders\n").unwrap().unwrap_err().to_string(), "Card 1 lacks mesh shaders");
        assert!(read("").is_none());
        assert_eq!((kind("Card 1, driver 32.0, programs for amd-64-rdna2"), kind("Card 1")), ("amd-64-rdna2", ""));
        // (Whatever this PC has: an answer, not a crash.)
        assert!(read(&look()).is_some());
    }

    #[test]
    fn a_library_asked_for_by_name_is_windows_own() {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
        windows_own_libraries();
        let there = OFTEN_REPLACED.iter().filter(|name| {
            let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
            let mut path = [0u16; 512];
            // SAFETY: a name that ends in nought; the library stays, and the buffer has as many units as is said.
            let len = unsafe {
                let module = GetModuleHandleW(wide.as_ptr());
                if module.is_null() { 0 } else { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) }
            };
            let path = String::from_utf16_lossy(&path[..len as usize]).to_ascii_lowercase();
            assert!(len == 0 || path.ends_with(&format!(r"\system32\{name}")), "{path}");
            len > 0
        });
        // (NVIDIA's is not on every PC.)
        assert!(there.count() + 1 >= OFTEN_REPLACED.len());
    }

    #[test]
    fn what_mods_put_beside_the_program_is_named() {
        let folder = std::env::temp_dir().join(format!("darner-others-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("msvcp140.dll"), b"the game's").unwrap();
        let none = of_others(&folder);
        std::fs::write(folder.join("WINMM.dll"), b"12345").unwrap();
        let one = of_others(&folder);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!((none, one.as_deref()), (None, Some("winmm.dll (5 bytes)")));
    }

    /// A process of its own in a folder with another's library under a name of Windows'.
    #[test]
    fn a_library_beside_the_program_does_not_get_into_the_start() {
        let folder = std::env::temp_dir().join(format!("darner-beside-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("start.exe");
        let own = std::env::current_exe().unwrap();
        std::fs::hard_link(&own, &program).or_else(|_| std::fs::copy(&own, &program).map(drop)).unwrap();
        // (Any library will do for a mod's. `dinput8.dll`, as this test program itself needs `winmm.dll` before it runs.)
        let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        std::fs::copy(system.join("version.dll"), folder.join("dinput8.dll")).unwrap();
        let from = |guarded: &str| {
            let said = Command::new(&program)
                .args(["--exact", "native::card::tests::stands_in_for_a_start_that_loads_by_name", "--nocapture"])
                .env("DARNER_TEST_LOADS", guarded)
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&said.stdout).to_ascii_lowercase();
            text.lines().find_map(|line| line.split_once("loaded: ")).unwrap_or_else(|| panic!("{text}")).1.trim().to_owned()
        };
        let (without, with) = (from("0"), from("1"));
        // (The other process has ended; Windows may hold its file a little longer.)
        let _ = std::fs::remove_dir_all(&folder);
        assert!(without.ends_with(r"\dinput8.dll") && !without.contains(r"\system32\"), "{without}");
        assert!(with.ends_with(r"\system32\dinput8.dll"), "{with}");
    }

    #[test]
    fn stands_in_for_a_start_that_loads_by_name() {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, LoadLibraryW};
        let Ok(guarded) = std::env::var("DARNER_TEST_LOADS") else { return };
        if guarded == "1" {
            windows_own_libraries_for_the_start();
        }
        let name: Vec<u16> = "dinput8.dll".encode_utf16().chain([0]).collect();
        let mut path = [0u16; 512];
        // SAFETY: a name that ends in nought; the library stays, and the buffer has as many units as is said.
        let len = unsafe { GetModuleFileNameW(LoadLibraryW(name.as_ptr()), path.as_mut_ptr(), path.len() as u32) };
        println!("loaded: {}", String::from_utf16_lossy(&path[..len as usize]));
    }

    #[test]
    fn a_crash_says_which_card_was_asked_and_in_which_file() {
        assert_eq!(until("asks: Card 1\r\nrefused: Card 1 lacks mesh shaders\r\nasks: Card 2\r\nfault: driver.dll+0x12\r\n"), ": Card 2, in driver.dll+0x12 (Card 1 lacks mesh shaders)");
        assert_eq!(until("asks: Card 1\nfault: driver.dll+0x12\n"), ": Card 1, in driver.dll+0x12");
        assert_eq!([until("fault: beside.dll+0x12\n"), until("")], [", in beside.dll+0x12", ""]);
        // The same in a process that does crash.
        let said = Command::new(std::env::current_exe().unwrap()).args(["--exact", "native::card::tests::stands_in_for_a_driver_that_crashes", "--nocapture"]).env("DARNER_TEST_CRASHES", "1").output().unwrap();
        let text = String::from_utf8_lossy(&said.stdout);
        let fault = text.lines().find_map(|line| line.split_once(FAULT)).unwrap_or_else(|| panic!("{text}")).1;
        assert!(!said.status.success() && fault.starts_with("darner") && fault.contains(".exe+0x"), "{fault}");
    }

    #[test]
    fn stands_in_for_a_driver_that_crashes() {
        if std::env::var_os("DARNER_TEST_CRASHES").is_none() {
            return;
        }
        say_where_it_crashes();
        // SAFETY: none, on purpose.
        unsafe { std::ptr::without_provenance::<u32>(16).read_volatile() };
    }
}
