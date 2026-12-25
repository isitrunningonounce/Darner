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
    read(&said).with_context(|| format!("the graphics card could not be asked ({ended})"))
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
    let amd = maker == 0x1002;
    darner_pack::Card { nvidia: maker == 0x10de, amd, rdna2: amd && darner_pack::is_rdna2(number), lanes: if known { waves.WaveLaneCountMax } else { 32 }, rays }
}

fn read(said: &str) -> Option<Result<String>> {
    said.lines().find_map(|line| {
        let can = line.strip_prefix(CAN).map(|card| Ok(card.trim().to_owned()));
        can.or_else(|| line.strip_prefix(CANNOT).map(|why| Err(Lacks(why.trim().to_owned()).into())))
    })
}

/// Takes Windows' own `winmm.dll` before anybody asks for one by its name. A driver does while it is asked here, and lets go of it again: another
/// program's beside `darner.exe` (an unlocker of frame generation) would be taken for it, and go while a thread of its own still runs in it. This
/// process has no use for that one; the game's gets it as before.
fn windows_own_winmm() {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    let name: Vec<u16> = "winmm.dll".encode_utf16().chain([0]).collect();
    // SAFETY: a name that ends in nought; one of Windows' own libraries, which stays until the process ends.
    unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// The answer, as the line [`ask`] reads.
pub(super) fn look() -> String {
    windows_own_winmm();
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
            let mut device: Option<ID3D12Device> = None;
            let made = D3D12CreateDevice(&card, D3D_FEATURE_LEVEL_12_0, &mut device);
            let Some(device) = made.ok().and(device) else {
                refused.push(format!("{name} makes no Direct3D 12 device"));
                continue;
            };
            let can = Can::of(&device);
            let lacks = can.lacks();
            if lacks.is_empty() {
                let driver = card.CheckInterfaceSupport(&IDXGIDevice::IID).unwrap_or(0) as u64;
                let version: Vec<_> = (0..4).rev().map(|i| (driver >> (16 * i) & 0xffff).to_string()).collect();
                let how = if can.in_place { "" } else { BY_COPIES };
                return Ok(format!("{name}, driver {}{how}{KIND}{}", version.join("."), kind_of(said.VendorId, said.DeviceId, &device, can.traces())));
            }
            refused.push(format!("{name} lacks {}", lacks.join(", ")));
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
    fn the_answer_comes_through_among_other_lines() {
        assert_eq!(read("D3D12 runtime: x\ncard: Card 1, driver 32.0\r\n").unwrap().unwrap(), "Card 1, driver 32.0");
        assert_eq!(read("no card: Card 1 lacks mesh shaders\n").unwrap().unwrap_err().to_string(), "Card 1 lacks mesh shaders");
        assert!(read("").is_none());
        assert_eq!((kind("Card 1, driver 32.0, programs for amd-64-rdna2"), kind("Card 1")), ("amd-64-rdna2", ""));
        // (Whatever this PC has: an answer, not a crash.)
        assert!(read(&look()).is_some());
    }
}
