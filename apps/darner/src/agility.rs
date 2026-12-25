//! Microsoft's Agility SDK runtime for the host device.
//!
//! The D3D12 loader reads two data exports of the program,
//! `D3D12SDKVersion` and `D3D12SDKPath`, and loads that version's
//! `D3D12Core.dll` (and `d3d12SDKLayers.dll`, the debug layer of the same
//! version) from the path, relative to the program, in place of the
//! system's. `build.rs` exports them. The layer needs it for buffer views
//! by byte offset (`darner_gpu` `byteviews`): the system's runtime of
//! Windows 11 24H2 has no `ID3D12Device15`.
//!
//! With the exports and no such folder the loader makes no device, so the
//! two files (the package `Microsoft.Direct3D.D3D12` on nuget.org, its
//! `build/native/bin/x64`; both redistributable) go into `D3D12\` beside
//! `darner.exe`. vkd3d-proton reads neither export.

use std::sync::atomic::{AtomicU32, Ordering};

/// The version of the runtime in `D3D12\` (`D3D12_SDK_VERSION` of package
/// 1.620.2), or what [`choose`] puts in its place before Direct3D 12 is
/// loaded. (An atomic: the same bytes as a `u32`, in memory that can be
/// written.)
#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKVersion: AtomicU32 = AtomicU32::new(620);

/// Windows reads [`D3D12SDKVersion`] when `d3d12.dll` is loaded; `build.rs`
/// has that load wait for its first use, so this, first thing in `main`,
/// sets the version Windows reads:
///
/// - `DARNER_AGILITY=0`: Windows' own runtime (System32's `D3D12Core.dll`,
///   by the version it exports), so a device removal that goes with the
///   Agility SDK's runtime can be told from one that does not. Buffer views
///   are then made by element (that runtime has no `ID3D12Device15`).
/// - no `D3D12\D3D12Core.dll` beside the program: Windows' own, in place
///   of a loader that makes no device.
/// - a `D3D12Core.dll` there of another version than 620: that version
///   (asking for 620 of a 1.618 or 1.614 file makes Windows refuse
///   Direct3D 12 altogether, 0x887E0003).
pub fn choose() {
    ensure();
    let off = std::env::var("DARNER_AGILITY").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "system"));
    let core = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("D3D12").join("D3D12Core.dll")));
    let bytes = core.as_ref().and_then(|c| std::fs::read(c).ok());
    let (version, why) = match (off, bytes.as_deref().map(agility_version)) {
        (true, _) => (os_runtime(), "DARNER_AGILITY=0"),
        (false, None) => (os_runtime(), "no D3D12\\D3D12Core.dll beside darner.exe"),
        (false, Some(None)) => (os_runtime(), "D3D12\\D3D12Core.dll is no Agility SDK runtime"),
        (false, Some(Some(620))) => return,
        (false, Some(Some(v))) => (v, "the version of D3D12\\D3D12Core.dll"),
    };
    D3D12SDKVersion.store(version, Ordering::Relaxed);
    eprintln!("D3D12 runtime: asking Windows for SDK version {version} ({why})");
}

/// Asks Direct3D 12 for GPU upload heaps where Windows does not offer them (before 11 24H2,
/// build 26100), right after [`choose`] and before any device. Agility SDK 1.615 and later
/// offer them there only after the experimental feature `D3D12GPUUploadHeapsOnUnsupportedOS`,
/// enabled before the first device; 1.614 did whenever developer mode was on, so the carried
/// 1.620 gave a Windows 10 PC with Resizable BAR and developer mode none, and `DARNER_HEAP_DIRECT`,
/// `DARNER_OBJECT_DIRECT` and `DARNER_REBAR_POOLS` took their fallbacks (#1169; Windows 10 22H2,
/// RTX 5080: `GPUUploadHeapSupported` 0 without it, 1 with it on 1.620.2). Without developer mode
/// the request is refused (`E_NOINTERFACE`) and nothing else changes. Not under Wine, whose
/// translation has no such feature. From SergeAx's PR #859 on the earlier base.
pub fn ask_for_upload_heaps() {
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    const ON_UNSUPPORTED_OS: Guid = Guid(0x45dc_51f3, 0x767f, 0x4588, [0xb2, 0x06, 0x0b, 0xaa, 0x2b, 0x16, 0xfb, 0xae]);
    #[repr(C)]
    struct OsVersion {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OsVersion) -> i32;
    }
    #[link(name = "d3d12")]
    unsafe extern "system" {
        fn D3D12EnableExperimentalFeatures(count: u32, ids: *const Guid, configs: *const std::ffi::c_void, sizes: *const u32) -> i32;
    }
    if std::env::var("DARNER_AGILITY").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "system")) {
        return;
    }
    // SAFETY: ntdll is loaded in every process; the export is only looked up, not called.
    let wine = unsafe {
        let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
        !ntdll.is_null() && GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
    };
    let mut version =
        OsVersion { size: size_of::<OsVersion>() as u32, major: 0, minor: 0, build: 0, platform: 0, service_pack: [0; 128] };
    // SAFETY: fills the structure, whose size it is told.
    let build = (unsafe { RtlGetVersion(&mut version) } >= 0).then_some(version.build);
    if wine || !build.is_some_and(|b| b < 26100) {
        return;
    }
    // SAFETY: one feature id and no configuration structs: this feature takes none.
    let hr = unsafe { D3D12EnableExperimentalFeatures(1, &ON_UNSUPPORTED_OS, std::ptr::null(), std::ptr::null()) };
    if hr >= 0 {
        eprintln!("D3D12 runtime: GPU upload heaps asked for (Windows build {})", build.unwrap_or(0));
    } else {
        eprintln!(
            "D3D12 runtime: this Windows has no GPU upload heaps ({hr:#010x}); an NVIDIA card with Resizable BAR on can use NVAPI CPU-Visible VRAM (CVV) in F1 for the same"
        );
    }
}

/// The Agility SDK version of a `D3D12Core.dll` (its file version is
/// `1.<sdk>.<patch>.0`, e.g. 1.620.2.0): from its `VS_FIXEDFILEINFO`.
pub(crate) fn agility_version(dll: &[u8]) -> Option<u32> {
    let signature = 0xFEEF_04BD_u32.to_le_bytes();
    let at = dll.windows(4).position(|w| w == signature)?;
    let most = u32::from_le_bytes(dll.get(at + 8..at + 12)?.try_into().ok()?);
    let (major, minor) = (most >> 16, most & 0xffff);
    (major == 1 && minor >= 600).then_some(minor)
}

/// The version Windows' own runtime exports (System32's `D3D12Core.dll`);
/// asking for it, or less, keeps that runtime. 4 (the first Agility SDK's)
/// where the file is missing or unreadable.
fn os_runtime() -> u32 {
    let system = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    std::fs::read(system.join("System32").join("D3D12Core.dll"))
        .ok()
        .and_then(|dll| exported_sdk_version(&dll))
        // Wine's own exports the name as code, not as the version.
        .filter(|v| (4..10_000).contains(v))
        .unwrap_or(4)
}

/// The `D3D12SDKVersion` a `D3D12Core.dll` exports (a PE32+ data export).
fn exported_sdk_version(dll: &[u8]) -> Option<u32> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(dll.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(dll.get(at..at + 4)?.try_into().ok()?));
    let pe = u32_at(0x3c)? as usize;
    (dll.get(pe..pe + 4)? == b"PE\0\0").then_some(())?;
    let sections = usize::from(u16_at(pe + 6)?);
    let optional = pe + 24;
    let table = optional + usize::from(u16_at(pe + 20)?);
    // PE32+ only: the export directory is the first data directory, at 112.
    (u16_at(optional)? == 0x20b).then_some(())?;
    let offset = |rva: u32| -> Option<usize> {
        (0..sections).find_map(|i| {
            let s = table + i * 40;
            let (size, va, raw_size, raw) = (u32_at(s + 8)?, u32_at(s + 12)?, u32_at(s + 16)?, u32_at(s + 20)?);
            // A corrupt or hostile header can hold an `va` near `u32::MAX`
            // whose end wraps; checked arithmetic treats that as no match.
            // The offset `rva - va + raw` can overflow the same way.
            let end = va.checked_add(size.max(raw_size))?;
            if va <= rva && rva < end {
                return (rva - va).checked_add(raw).map(|off| off as usize);
            }
            None
        })
    };
    let exports = offset(u32_at(optional + 112)?)?;
    // NumberOfNames, AddressOfFunctions, AddressOfNames, AddressOfNameOrdinals.
    let count = u32_at(exports + 24)? as usize;
    let functions_at = offset(u32_at(exports + 28)?)?;
    let names_at = offset(u32_at(exports + 32)?)?;
    let ordinals_at = offset(u32_at(exports + 36)?)?;
    (0..count).find_map(|i| {
        let name = offset(u32_at(names_at + 4 * i)?)?;
        if dll.get(name..name + 16)? != b"D3D12SDKVersion\0" {
            return None;
        }
        let ordinal = usize::from(u16_at(ordinals_at + 2 * i)?);
        u32_at(offset(u32_at(functions_at + 4 * ordinal)?)?)
    })
}

/// A pointer to a constant string, as the export is declared in C
/// (`const char*`).
#[repr(transparent)]
pub struct Path(*const u8);
// SAFETY: it points to a constant.
unsafe impl Sync for Path {}

#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKPath: Path = Path(c".\\D3D12\\".as_ptr().cast());

#[cfg(test)]
mod tests {
    use super::*;

    /// A file version `1.<sdk>.2.0` as `VS_FIXEDFILEINFO` holds it.
    pub(super) fn fixed(major: u32, minor: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; 32];
        bytes.extend_from_slice(&0xFEEF_04BD_u32.to_le_bytes());
        bytes.extend_from_slice(&0x0001_0000_u32.to_le_bytes());
        bytes.extend_from_slice(&((major << 16) | minor).to_le_bytes());
        bytes.extend_from_slice(&0x0002_0000_u32.to_le_bytes());
        bytes
    }

    #[test]
    fn agility_runtimes_are_read_by_their_file_version() {
        assert_eq!(agility_version(&fixed(1, 620)), Some(620));
        assert_eq!(agility_version(&fixed(1, 614)), Some(614));
    }

    #[test]
    fn a_system_file_version_is_no_agility_runtime() {
        assert_eq!(agility_version(&fixed(10, 0)), None);
        assert_eq!(agility_version(b"no version here"), None);
    }

    #[test]
    fn a_file_that_is_no_pe_exports_no_version() {
        assert_eq!(exported_sdk_version(&[0u8; 256]), None);
        assert_eq!(exported_sdk_version(b"MZ"), None);
    }

    /// A synthetic minimal PE32+ with one section mapping rva `va` (and the
    /// export directory built at it) to file offset 0x200, `size` bytes.
    fn synthetic_pe(va: u32, size: u32) -> Vec<u8> {
        let (pe, raw) = (0x80usize, 0x200usize);
        let optional = pe + 24;
        let table = optional + 120; // SizeOfOptionalHeader
        // The export directory is the first data directory, at rva `va`.
        let at = |rva: u32| raw + (rva.wrapping_sub(va)) as usize;
        let mut dll = vec![0u8; raw + size as usize];
        // The bytes to write, at rvas from `va`, as (rva, bytes) pairs.
        let mut writes: Vec<(u32, Vec<u8>)> = Vec::new();
        let mut put = |rva: u32, bytes: Vec<u8>| writes.push((rva, bytes));
        dll[0x3c..0x40].copy_from_slice(&(pe as u32).to_le_bytes());
        dll[pe..pe + 4].copy_from_slice(b"PE\0\0");
        dll[pe + 6..pe + 8].copy_from_slice(&1u16.to_le_bytes()); // NumberOfSections
        dll[pe + 20..pe + 22].copy_from_slice(&120u16.to_le_bytes()); // SizeOfOptionalHeader
        dll[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes()); // PE32+
        dll[optional + 112..optional + 116].copy_from_slice(&va.to_le_bytes());
        // One name, "D3D12SDKVersion", whose function points at the value.
        // (Wrapping: a section whose end wraps u32 holds no export data.)
        put(va.wrapping_add(24), (1u32).to_le_bytes().to_vec()); // NumberOfNames
        put(va.wrapping_add(28), va.wrapping_add(0x28).to_le_bytes().to_vec()); // AddressOfFunctions
        put(va.wrapping_add(32), va.wrapping_add(0x2c).to_le_bytes().to_vec()); // AddressOfNames
        put(va.wrapping_add(36), va.wrapping_add(0x30).to_le_bytes().to_vec()); // AddressOfNameOrdinals
        put(va.wrapping_add(0x28), va.wrapping_add(0x42).to_le_bytes().to_vec());
        put(va.wrapping_add(0x2c), va.wrapping_add(0x32).to_le_bytes().to_vec());
        put(va.wrapping_add(0x30), (0u16).to_le_bytes().to_vec()); // ordinal 0
        put(va.wrapping_add(0x32), b"D3D12SDKVersion\0".to_vec());
        put(va.wrapping_add(0x42), (620u32).to_le_bytes().to_vec());
        // Only write what fits inside the section: a section whose end
        // wraps u32 holds no export data, and the parser must reject it.
        for (rva, bytes) in writes {
            let start = at(rva);
            if start + bytes.len() <= dll.len() {
                dll[start..start + bytes.len()].copy_from_slice(&bytes);
            }
        }
        // The single section header: VirtualSize, VirtualAddress,
        // SizeOfRawData, PointerToRawData.
        dll[table + 8..table + 12].copy_from_slice(&size.to_le_bytes());
        dll[table + 12..table + 16].copy_from_slice(&va.to_le_bytes());
        dll[table + 16..table + 20].copy_from_slice(&size.to_le_bytes());
        dll[table + 20..table + 24].copy_from_slice(&(raw as u32).to_le_bytes());
        dll
    }

    #[test]
    fn a_well_formed_synthetic_pe32_exports_its_version() {
        assert_eq!(exported_sdk_version(&synthetic_pe(0x1000, 0x60)), Some(620));
    }

    #[test]
    fn a_section_whose_end_wraps_u32_exports_no_version() {
        // `va + size` overflows u32: checked arithmetic treats it as no
        // match rather than panicking (debug) or wrapping (release).
        assert_eq!(exported_sdk_version(&synthetic_pe(u32::MAX - 8, 16)), None);
    }
}

/// The Agility SDK runtime this program carries (release builds, `build.rs`
/// `bundle_d3d12`): `None` in a build without it.
mod bundled {
    include!(concat!(env!("OUT_DIR"), "/bundled_d3d12.rs"));
}

/// Writes the carried `D3D12Core.dll` (and its license) to `D3D12\` beside the
/// program, before `d3d12.dll` is loaded, where none is there or the one there is
/// older. Windows' own runtime on older Windows has no enhanced barriers, which the
/// host needs: a player with only `darner.exe` then had no device at all (2026-12-10,
/// Windows build 22000, runtime 5). An older one (1.614, copied from an earlier
/// Darner folder) made Windows refuse Direct3D 12 (0x887E0003) even asked for its own
/// version: it and its debug layer are renamed `*.<version>.old` and ours written. A
/// newer one is left as it is; a file that is no Agility SDK runtime is moved aside too.
fn ensure() {
    let Some(packed) = bundled::CORE else { return };
    let core = match crate::packed::inflate(packed) {
        Ok(core) => core,
        Err(e) => {
            eprintln!("D3D12 runtime: the carried runtime could not be unpacked ({e}); Windows' own is used");
            return;
        }
    };
    let core = core.as_slice();
    let license = bundled::LICENSE.and_then(|l| crate::packed::inflate(l).ok());
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("D3D12"))) else { return };
    let target = dir.join("D3D12Core.dll");
    match prepare(&dir, core) {
        Ok(Ready::Keep) => return,
        Ok(Ready::Missing) => {}
        Ok(Ready::MovedAside(old)) => eprintln!(
            "D3D12 runtime: {} was {}: moved aside (renamed .old), this build's 1.{} written in its place",
            target.display(),
            old.map_or("no Agility SDK runtime".to_owned(), |v| format!("an older version, 1.{v}")),
            agility_version(core).unwrap_or(620),
        ),
        Err(e) => {
            eprintln!("D3D12 runtime: could not move aside the older {}: {e}; it is used as it is", target.display());
            return;
        }
    }
    match write_runtime(&dir, core, license.as_deref()) {
        Ok(()) => eprintln!("D3D12 runtime: wrote {} (Microsoft's Agility SDK runtime this build carries)", target.display()),
        Err(e) => eprintln!("D3D12 runtime: could not write {}: {e}; Windows' own is used", target.display()),
    }
}

/// The runtime this program carries, with its license, for another program's `D3D12` folder (`native`).
#[cfg(windows)]
pub(crate) fn carried() -> std::io::Result<Option<(Vec<u8>, Option<Vec<u8>>)>> {
    let license = bundled::LICENSE.map(crate::packed::inflate).transpose()?;
    Ok(bundled::CORE.map(crate::packed::inflate).transpose()?.map(|core| (core, license)))
}

/// What [`prepare`] found in `D3D12\`.
#[derive(Debug, PartialEq)]
enum Ready {
    /// No runtime there: write ours.
    Missing,
    /// One as new as ours or newer: keep it.
    Keep,
    /// An older one (its version), or no Agility SDK runtime (`None`), renamed: write ours.
    MovedAside(Option<u32>),
}

/// Looks at the `D3D12Core.dll` in `dir` against `core` (ours) and renames an older one,
/// with the debug layer that goes with it, to `<name>.<version>.old`.
fn prepare(dir: &std::path::Path, core: &[u8]) -> std::io::Result<Ready> {
    let there = dir.join("D3D12Core.dll");
    let Ok(bytes) = std::fs::read(&there) else {
        return Ok(if there.exists() { Ready::Keep } else { Ready::Missing });
    };
    if bytes == core {
        return Ok(Ready::Keep);
    }
    let theirs = agility_version(&bytes);
    let ours = agility_version(core).unwrap_or(620);
    if theirs.is_some_and(|v| v >= ours) {
        return Ok(Ready::Keep);
    }
    let tag = theirs.map_or("unknown".to_owned(), |v| v.to_string());
    for name in ["D3D12Core.dll", "d3d12SDKLayers.dll", "D3D12SDKLayers.dll"] {
        let from = dir.join(name);
        if !from.exists() {
            continue;
        }
        let mut to = dir.join(format!("{name}.{tag}.old"));
        if to.exists() {
            to = dir.join(format!("{name}.{tag}.{}.old", std::process::id()));
        }
        match std::fs::rename(&from, &to) {
            Ok(()) => {}
            // The layer may be the same file under the other spelling (no case on Windows).
            Err(_) if name != "D3D12Core.dll" && !from.exists() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(Ready::MovedAside(theirs))
}

/// `core` and `license` into `dir`, each through a temporary name, the runtime last.
pub(crate) fn write_runtime(dir: &std::path::Path, core: &[u8], license: Option<&[u8]>) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let put = |name: &str, bytes: &[u8]| -> std::io::Result<()> {
        let temp = dir.join(format!("{name}.{}.tmp", std::process::id()));
        std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, dir.join(name))).inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })
    };
    if let Some(license) = license {
        put("microsoft-d3d12-license.txt", license)?;
    }
    put("D3D12Core.dll", core)
}

#[cfg(test)]
mod carried_tests {
    use super::{Ready, prepare};

    fn runtime(minor: u32) -> Vec<u8> {
        let mut v = b"padding ".to_vec();
        v.extend(super::tests::fixed(1, minor));
        v
    }

    #[test]
    fn an_older_runtime_is_moved_aside_and_a_newer_one_kept() {
        let dir = std::env::temp_dir().join(format!("darner-agility-prepare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ours = runtime(620);
        assert_eq!(prepare(&dir, &ours).unwrap(), Ready::Missing);
        std::fs::write(dir.join("D3D12Core.dll"), runtime(614)).unwrap();
        std::fs::write(dir.join("d3d12SDKLayers.dll"), b"layers").unwrap();
        assert_eq!(prepare(&dir, &ours).unwrap(), Ready::MovedAside(Some(614)));
        assert!(!dir.join("D3D12Core.dll").exists());
        assert!(dir.join("D3D12Core.dll.614.old").exists());
        assert!(dir.join("d3d12SDKLayers.dll.614.old").exists());
        std::fs::write(dir.join("D3D12Core.dll"), runtime(700)).unwrap();
        assert_eq!(prepare(&dir, &ours).unwrap(), Ready::Keep);
        std::fs::write(dir.join("D3D12Core.dll"), &ours).unwrap();
        assert_eq!(prepare(&dir, &ours).unwrap(), Ready::Keep);
        std::fs::write(dir.join("D3D12Core.dll"), b"not a runtime").unwrap();
        assert_eq!(prepare(&dir, &ours).unwrap(), Ready::MovedAside(None));
        assert!(dir.join("D3D12Core.dll.unknown.old").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_runtime_and_its_license_are_written_whole() {
        let dir = std::env::temp_dir().join(format!("darner-d3d12-write-{}", std::process::id())).join("D3D12");
        super::write_runtime(&dir, b"core", Some(b"terms")).unwrap();
        assert_eq!(std::fs::read(dir.join("D3D12Core.dll")).unwrap(), b"core");
        assert_eq!(std::fs::read(dir.join("microsoft-d3d12-license.txt")).unwrap(), b"terms");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
