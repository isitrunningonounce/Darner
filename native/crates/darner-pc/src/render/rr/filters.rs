//! The engine's own work on mirrored light, which would take from Ray Reconstruction what it is to see: off while that makes the pictures, and back
//! when it does not, for whatever reason. Only a start with it chosen prepares that.
//!
//! * Its two **filters** follow two values. The engine writes them when it reads its settings; those writes go to memory of ours instead
//!   ([`KeptValue`]), so that what it wants is known, and the value its frames read is ours to set.
//! * What it keeps of **earlier frames**, and rays of **screen space**: one instruction each, which lies in eight bytes that are written at once.
//! * **A ray for each pixel**: numbers of its presets, which it reads when it likes. They stay until the game ends.
//!
//! The change is made where the engine ended a frame ([`frame`]). (Classic never puts any of it back.)
use std::sync::OnceLock;

use darner_game::{CodePatch, KeptValue, KnownBuild};

use super::*;

/// How it stands: 0, nobody has touched them; or they are off, they could not be prepared, they are back.
static NOW: AtomicU8 = AtomicU8::new(0);
pub(super) const OFF: u8 = 1;
pub(super) const STAY: u8 = 2;
pub(super) const BACK: u8 = 3;
/// Frames since a picture was made with it, or since the player asked.
static UNUSED: AtomicU32 = AtomicU32::new(0);
/// After so many without one the engine has its filters back.
const PATIENCE: u32 = 300;

/// A value of the engine's, and where its own writes go.
struct Value {
    value: usize,
    ours: usize,
    bytes: usize,
    /// The instructions that were aimed anew: where, as they are now, as they were.
    aimed: Vec<(usize, Vec<u8>, &'static [u8])>,
}

struct Placed {
    values: Vec<Value>,
    /// Instructions as the engine has them and as they are for the raw rays: where, and both.
    swaps: Vec<(usize, &'static [u8], &'static [u8])>,
    /// Everything there is to it could be done.
    all: bool,
}

static PLACED: OnceLock<Placed> = OnceLock::new();

pub(super) fn now() -> u8 {
    NOW.load(Relaxed)
}

/// The engine's reflections are the raw ones of this frame, of a ray for each pixel.
pub(super) fn raw() -> bool {
    now() == OFF && PLACED.get().is_some_and(|p| p.all)
}

/// A picture was made with it, or the player asks for it now.
pub(super) fn used() {
    UNUSED.store(0, Relaxed);
}

/// Has the engine write a value into memory of ours.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
unsafe fn keep(base: usize, v: &KeptValue) -> Result<Value, String> {
    let at = base + v.rva;
    let ours = darner_loader::near_data(at, 8).map_err(|e| e.to_string())?;
    // SAFETY: the value lies in the program's own data, and there is room for it at `ours`.
    unsafe { std::ptr::copy_nonoverlapping(at as *const u8, ours as *mut u8, v.bytes) };
    let mut value = Value { value: at, ours, bytes: v.bytes, aimed: Vec::new() };
    for p in v.places {
        let at = base + p.rva;
        let placed = aimed(p.expect, p.address, at, ours).ok_or_else(|| "out of reach".to_owned()).and_then(|new| {
            // SAFETY: by contract; the bytes are compared.
            unsafe { darner_loader::patch(at, p.expect, &new) }.map_err(|e| e.to_string())?;
            value.aimed.push((at, new, p.expect));
            Ok(())
        });
        if let Err(e) = placed {
            // SAFETY: by contract.
            unsafe { value.as_it_was() };
            return Err(format!("+{:#x}: {e}", p.rva));
        }
    }
    Ok(value)
}

/// An instruction at `at` that names its memory by the way from its own end, four bytes from `address` on, for memory at `to`.
pub(super) fn aimed(instruction: &[u8], address: usize, at: usize, to: usize) -> Option<Vec<u8>> {
    let way = i32::try_from(to as i64 - (at + instruction.len()) as i64).ok()?;
    let mut new = instruction.to_vec();
    new.get_mut(address..address + 4)?.copy_from_slice(&way.to_le_bytes());
    Some(new)
}

impl Value {
    /// The engine writes it itself again.
    ///
    /// # Safety
    /// As [`keep`].
    unsafe fn as_it_was(self) {
        for (at, new, old) in self.aimed {
            // SAFETY: by contract; the bytes are compared.
            let _ = unsafe { darner_loader::patch(at, &new, old) };
        }
    }

    /// The engine's frames find nothing there, or what the engine wrote last.
    fn set(&self, off: bool) {
        // SAFETY: both stay for as long as the program does. The engine's threads read the value while it is written: it is one number, on its own size.
        unsafe {
            match self.bytes {
                1 => (*(self.value as *const AtomicU8)).store(if off { 0 } else { (*(self.ours as *const AtomicU8)).load(Relaxed) }, Relaxed),
                _ => (*(self.value as *const AtomicU32)).store(if off { 0 } else { (*(self.ours as *const AtomicU32)).load(Relaxed) }, Relaxed),
            }
        }
    }
}

/// Gets it all ready and off, before the engine runs.
///
/// # Safety
/// The program of this build is mapped at `base` and nothing of it runs yet.
pub(in crate::render) unsafe fn off(base: usize) {
    NOW.store(STAY, Relaxed);
    let Some(build) = darner_game::identify(crate::title::BUILD) else { return };
    // SAFETY: by contract.
    if let Some(placed) = unsafe { place(base, build) } {
        placed.values.iter().for_each(|v| v.set(true));
        NOW.store(OFF, Relaxed);
        if placed.all {
            tracing::info!("Ray Reconstruction: the engine's reflections: no filters, a ray for each pixel as far as its budget goes, none of screen space, nothing of earlier frames");
        }
        _ = PLACED.set(placed);
    }
}

unsafe fn place(base: usize, build: &KnownBuild) -> Option<Placed> {
    let mut placed = Placed { values: Vec::new(), swaps: Vec::new(), all: true };
    for v in build.denoiser_filters {
        // SAFETY: the caller's.
        match unsafe { keep(base, v) } {
            Ok(value) => placed.values.push(value),
            Err(e) => {
                tracing::warn!("Ray Reconstruction: the engine's filters stay ({}): {e}", v.name);
                // SAFETY: the caller's.
                placed.values.into_iter().for_each(|v| unsafe { v.as_it_was() });
                return None;
            }
        }
    }
    let mut one = |p: &'static CodePatch| {
        // SAFETY: the caller's; the bytes are compared.
        let done = unsafe { darner_loader::patch(base + p.rva, p.expect, p.write) };
        if let Err(e) = &done {
            placed.all = false;
            tracing::warn!("Ray Reconstruction: the engine's stays ({} at +{:#x}): {e}", p.name, p.rva);
        }
        done.is_ok()
    };
    let swaps: Vec<_> = build.raw_reflections.iter().filter(|p| one(p)).map(|p| (base + p.rva, p.expect, p.write)).collect();
    build.full_reflections.iter().for_each(|p| _ = one(p));
    placed.swaps = swaps;
    Some(placed)
}

/// The engine ended a frame: they go off or come back, if that is due.
pub(in crate::render) fn frame() {
    let Some(placed) = PLACED.get() else { return };
    let was = now();
    let off = on() && super::super::upscaler::is_dlss() && UNUSED.fetch_add(1, Relaxed) < PATIENCE;
    placed.values.iter().for_each(|v| v.set(off));
    if off == (was == OFF) {
        return;
    }
    for (at, engine, raw) in &placed.swaps {
        let (old, new) = if off { (engine, raw) } else { (raw, engine) };
        // SAFETY: an instruction of the engine's in eight bytes that are written at once; both of it are whole and as long.
        if let Err(e) = unsafe { darner_loader::swap(*at, old, new) } {
            tracing::warn!("Ray Reconstruction: a switch of the engine's at {at:#x} stays: {e}");
        }
    }
    NOW.store(if off { OFF } else { BACK }, Relaxed);
    static SAID: AtomicU32 = AtomicU32::new(0);
    if SAID.fetch_add(1, Relaxed) < 20 {
        tracing::info!("Ray Reconstruction: the engine's own filters of reflections are {}", if off { "off again" } else { "back, as it makes no pictures" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_the_engines_again() {
        let (value, ours) = (AtomicU32::new(4), AtomicU32::new(4));
        let v = Value { value: &raw const value as usize, ours: &raw const ours as usize, bytes: 4, aimed: Vec::new() };
        v.set(true);
        assert_eq!(value.load(Relaxed), 0);
        // (The engine reads its settings meanwhile.)
        ours.store(7, Relaxed);
        v.set(true);
        assert_eq!(value.load(Relaxed), 0);
        v.set(false);
        assert_eq!(value.load(Relaxed), 7);
        // One of a byte leaves its neighbours alone.
        let (value, ours) = (AtomicU32::new(0x0505_0501), AtomicU32::new(1));
        let v = Value { value: &raw const value as usize, ours: &raw const ours as usize, bytes: 1, aimed: Vec::new() };
        v.set(true);
        assert_eq!(value.load(Relaxed), 0x0505_0500);
        v.set(false);
        assert_eq!(value.load(Relaxed), 0x0505_0501);
    }

    /// The engine's writes go elsewhere, and the instruction is otherwise the same.
    #[test]
    fn the_engines_writes_are_aimed_anew() {
        let build = darner_game::identify(crate::title::BUILD).unwrap();
        let base = 0x1_4000_0000usize;
        for (v, p) in build.denoiser_filters.iter().flat_map(|v| v.places.iter().map(move |p| (v, p))) {
            let at = base + p.rva;
            assert_eq!(aimed(p.expect, p.address, at, base + v.rva).as_deref(), Some(p.expect), "{}", v.name);
            let to = base - 0x1_0000;
            let new = aimed(p.expect, p.address, at, to).unwrap();
            let way = i32::from_le_bytes(new[p.address..p.address + 4].try_into().unwrap());
            assert_eq!((at + new.len()).wrapping_add_signed(way as isize), to);
            assert_eq!((&new[..p.address], &new[p.address + 4..]), (&p.expect[..p.address], &p.expect[p.address + 4..]));
            assert_eq!(aimed(p.expect, p.address, at, at + (1 << 32)), None);
        }
    }

    /// In memory laid out as the program is: all of it gets ready, and what does not fit leaves the engine's as it was.
    #[test]
    fn it_gets_ready_whole_or_leaves_the_filters_alone() {
        use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_NOACCESS, VirtualAlloc};
        let build = darner_game::identify(crate::title::BUILD).unwrap();
        // SAFETY: a range of our own, which stays.
        let base = unsafe { VirtualAlloc(None, 0x700_0000, MEM_RESERVE, PAGE_NOACCESS) } as usize;
        assert_ne!(base, 0);
        let write = |rva: usize, bytes: &[u8]| {
            let at = (base + rva) as *mut u8;
            // SAFETY: within the range; committing it again keeps what is there.
            unsafe {
                assert!(!VirtualAlloc(Some(at as _), bytes.len(), MEM_COMMIT, PAGE_EXECUTE_READWRITE).is_null());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), at, bytes.len());
            }
        };
        // SAFETY: of what was written so.
        let read = |rva: usize, len: usize| unsafe { std::slice::from_raw_parts((base + rva) as *const u8, len) }.to_vec();
        let places = || build.denoiser_filters.iter().flat_map(|v| v.places);
        for v in build.denoiser_filters {
            write(v.rva, &[1, 0, 0, 0][..v.bytes]);
        }
        places().for_each(|p| write(p.rva, p.expect));
        build.raw_reflections.iter().chain(build.full_reflections).for_each(|p| write(p.rva, p.expect));

        // The last place is not as it should be: those before it are the engine's again.
        let last = places().last().unwrap();
        write(last.rva, &vec![0xCC; last.expect.len()]);
        // SAFETY: nothing of it runs.
        assert!(unsafe { place(base, build) }.is_none());
        write(last.rva, last.expect);
        assert!(places().all(|p| read(p.rva, p.expect.len()) == p.expect));
        assert!(build.raw_reflections.iter().all(|p| read(p.rva, p.expect.len()) == p.expect));

        // SAFETY: as above.
        let placed = unsafe { place(base, build) }.unwrap();
        assert!(placed.all && placed.values.len() == build.denoiser_filters.len() && placed.swaps.len() == build.raw_reflections.len());
        assert!(build.raw_reflections.iter().chain(build.full_reflections).all(|p| read(p.rva, p.write.len()) == p.write));
        for (v, at) in placed.values.iter().zip(build.denoiser_filters) {
            v.set(true);
            assert!(read(at.rva, at.bytes).iter().all(|b| *b == 0), "{}", at.name);
            v.set(false);
            assert_eq!(read(at.rva, 1), [1], "{}", at.name);
        }
        for (at, engine, raw) in &placed.swaps {
            // SAFETY: as above.
            unsafe { darner_loader::swap(*at, raw, engine) }.unwrap();
        }
        assert!(build.raw_reflections.iter().all(|p| read(p.rva, p.expect.len()) == p.expect));
    }

    #[test]
    fn the_menu_says_whose_filters_run() {
        assert_eq!(behind(&State::Makes, OFF), "");
        assert_eq!(behind(&State::Off, 0), "");
        assert!(behind(&State::Off, BACK).contains("restart with it off"));
        assert!(behind(&State::Not("ray tracing is off".into()), OFF).contains("come back"));
    }
}
