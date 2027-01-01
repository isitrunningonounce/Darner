//! The mod "DualSense PS5" (StuartVoid/dualsense-ps5-compatibility) beside ours: what it does on a DualSense is left to it.
//!
//! It plays the haptics, the phone and the lights by itself, through a handle of its own. Twice at once they disturb each other: motor bytes of ours stop
//! its haptics, and two hands on the light bar make it flicker. It says which parts it takes in the variables another port reads for that
//! (`LARP_DS_HAPTICS=0`, `LARP_DS_SPEAKER=0`), and the lights in its settings. The triggers it leaves alone, so they stay ours.
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed};

const NAME: &str = "dualsense-ps5.dll";
/// Its variables, which are not ours to name: in two pieces, for what gives this program's own their names before a release changed these too, and
/// the mod was never heard (v2026.12.30.01).
const ITS_HAPTICS: &str = concat!("LARP", "_DS_HAPTICS");
const ITS_SPEAKER: &str = concat!("LARP", "_DS_SPEAKER");
const HAPTICS: u8 = 1;
const SPEAKER: u8 = 2;
const LIGHTS: u8 = 4;

/// The parts that are the mod's.
static ITS: AtomicU8 = AtomicU8::new(0);

pub(crate) fn haptics() -> bool {
    ITS.load(Relaxed) & HAPTICS != 0
}

/// Whether the motors are to be still, and the bits that turn them on left out of our reports: the haptics are the mod's and it does not see those
/// reports. One that does ([`sees_ours`]) plays our motors in its haptics and takes the bits out itself.
pub(crate) fn needs_quiet() -> bool {
    haptics() && !sees_ours()
}

/// Whether the mod is in the way of our reports to the pad: 1.4.0 looks at those of the program only, and ours come from this library; a build of
/// 31 December finds the library's too. It puts a function of its own in place of `WriteFile` in our imports, at any time after it was loaded.
fn sees_ours() -> bool {
    static SLOTS: OnceLock<Vec<usize>> = OnceLock::new();
    static ITS_IMAGE: OnceLock<Option<(usize, usize)>> = OnceLock::new();
    let Some((from, to)) = *ITS_IMAGE.get_or_init(|| module().map(|base| (base, base + image_size(base)))) else { return false };
    // SAFETY: slots of our own import table; whoever changes one stores it whole.
    SLOTS.get_or_init(own_slots).iter().any(|&slot| (from..to).contains(&unsafe { &*(slot as *const AtomicUsize) }.load(Relaxed)))
}

/// Where this library's image begins that has this code in it.
fn own_image() -> usize {
    use windows_sys::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW};
    let mut module = std::ptr::null_mut();
    // SAFETY: an address of our own code; the count of its users stays.
    unsafe { GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, own_image as *const () as *const u16, &mut module) };
    module as usize
}

/// # Safety
/// `at` lies in a mapped image.
unsafe fn word(at: usize) -> usize {
    // SAFETY: the caller's promise.
    unsafe { (at as *const u32).read_unaligned() as usize }
}

fn image_size(base: usize) -> usize {
    // SAFETY: a loaded library: its headers are as Windows laid them out.
    unsafe { word(base + word(base + 0x3c) + 24 + 56) }
}

/// The places of `WriteFile` in our own import table.
fn own_slots() -> Vec<usize> {
    let base = own_image();
    let mut found = Vec::new();
    if base == 0 {
        return found;
    }
    // SAFETY: our own image: the headers and the import table are as Windows laid them out. (The second data directory of a 64-bit image.)
    unsafe {
        let imports = word(base + word(base + 0x3c) + 24 + 112 + 8);
        let mut at = base + imports;
        while imports != 0 && word(at + 16) != 0 {
            let (slots, names) = (base + word(at + 16), word(at));
            for i in 0.. {
                let name = if names == 0 { 0 } else { ((base + names + i * 8) as *const u64).read_unaligned() };
                if name == 0 {
                    break;
                }
                if name >> 63 == 0 && std::ffi::CStr::from_ptr((base + name as usize + 2) as *const _) == c"WriteFile" {
                    found.push(slots + i * 8);
                }
            }
            at += 20;
        }
    }
    found
}

pub(crate) fn speaker() -> bool {
    ITS.load(Relaxed) & SPEAKER != 0
}

pub(crate) fn lights() -> bool {
    ITS.load(Relaxed) & LIGHTS != 0
}

/// Looks whether the mod is loaded; once, when all mods are and nothing of ours is placed.
pub(crate) fn look() {
    let Some(dll) = loaded() else { return };
    let off = |variable| std::env::var(variable).is_ok_and(|v| v.trim() == "0");
    let its = parts(off(ITS_HAPTICS), off(ITS_SPEAKER), &std::fs::read_to_string(settings(&dll)).unwrap_or_default());
    ITS.store(its, Relaxed);
    let named: Vec<_> = [(HAPTICS, "haptics and vibration"), (SPEAKER, "controller speaker"), (LIGHTS, "light bar")]
        .into_iter()
        .filter_map(|(part, name)| (its & part != 0).then_some(name))
        .collect();
    tracing::info!("input: the mod {NAME} is there; its own from now on: {}; the triggers stay ours", if named.is_empty() { "nothing".into() } else { named.join(", ") });
}

fn settings(dll: &Path) -> std::path::PathBuf {
    std::env::var_os("DUALSENSE_PS5_INI").filter(|v| !v.is_empty()).map_or_else(|| dll.with_extension("ini"), Into::into)
}

fn parts(haptics: bool, speaker: bool, ini: &str) -> u8 {
    // (Without a word on it the mod has the first on and the second off.)
    let on = |key: &str, usual: bool| {
        let said = ini.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| k.trim().eq_ignore_ascii_case(key)).last();
        said.map_or(usual, |(_, v)| !matches!(v.trim(), "0" | "off" | "false" | "no"))
    };
    let lights = on("ps5_lightbar", true) || on("lightbar", false);
    // Its speaker and its haptics come from one tap of the mixer, and so do ours: with its haptics ours has none.
    u8::from(haptics) * (HAPTICS | SPEAKER) | u8::from(speaker) * SPEAKER | u8::from(lights) * LIGHTS
}

fn module() -> Option<usize> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    let name: Vec<u16> = NAME.encode_utf16().chain([0]).collect();
    // SAFETY: a terminated name; the module stays, for the mods are never unloaded.
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    (!module.is_null()).then_some(module as usize)
}

fn loaded() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
    let module = module()?;
    let mut at = [0u16; 1024];
    // SAFETY: a buffer of ours, its length in characters.
    let n = unsafe { GetModuleFileNameW(module as *mut _, at.as_mut_ptr(), at.len() as u32) } as usize;
    Some(std::ffi::OsString::from_wide(&at[..n]).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mod_has_what_it_asks_for_and_no_more() {
        assert_eq!(parts(true, true, ""), HAPTICS | SPEAKER | LIGHTS);
        assert_eq!(parts(false, true, "ps5_lightbar=0\n"), SPEAKER);
        assert_eq!(parts(false, false, "; lightbar=1\nps5_lightbar = 0\r\nlightbar=1\r\n"), LIGHTS);
        assert_eq!(parts(false, false, "[dualsense-ps5]\nps5_lightbar=0\nlightbar=0\n"), 0);
        // Its phone needs the same tap as its haptics.
        assert_eq!(parts(true, false, "ps5_lightbar=0"), HAPTICS | SPEAKER);
    }

    #[test]
    fn the_mods_variables_keep_their_names() {
        for (name, rest) in [(ITS_HAPTICS, "_DS_HAPTICS"), (ITS_SPEAKER, "_DS_SPEAKER")] {
            assert_eq!(name.strip_prefix("LARP"), Some(rest));
        }
    }

    #[test]
    fn our_own_way_to_a_file_is_found() {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::Storage::FileSystem::WriteFile;
        assert!(WriteFile as *const () as usize != 0);
        let slots = own_slots();
        assert!(!slots.is_empty());
        let within = |base: usize, at: usize| (base..base + image_size(base)).contains(&at);
        for slot in slots {
            assert!(within(own_image(), slot));
            // Nobody is in the way: it leads to one of Windows' libraries, not to ourselves.
            let to = unsafe { *(slot as *const usize) };
            let windows = ["kernel32.dll", "kernelbase.dll"].map(|name| {
                let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
                unsafe { GetModuleHandleW(name.as_ptr()) as usize }
            });
            assert!(windows.iter().any(|&base| within(base, to)) && !within(own_image(), to));
        }
        assert!(!sees_ours() && !needs_quiet());
    }

    #[test]
    fn without_the_mod_all_is_ours() {
        look();
        assert!(!haptics() && !speaker() && !lights());
    }
}
