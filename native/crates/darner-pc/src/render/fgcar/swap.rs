//! Swaps AMD's frame-interpolation passes for patched builds compiled from
//! FidelityFX SDK v2.4.0 (`disocclusion*.dxil`, `interpolation*.dxil`) while a
//! context is made ([`creating`]), by hooking the device's
//! `CreateComputePipelineState`. AMD's passes are found by their DXBC checksums
//! in `amd_fidelityfx_framegeneration_dx12.dll` 4.0.2.4555 (FidelityFX SDK
//! v2.4.0). Ours keep AMD's root signatures.
//!
//! Ported from Sauce's `crates/larp-gpu/src/fgcar/swap.rs`.

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::{Acquire, Release};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_CACHED_PIPELINE_STATE, D3D12_COMPUTE_PIPELINE_STATE_DESC, D3D12_SHADER_BYTECODE, ID3D12Device,
    ID3D12Device_Vtbl,
};
use windows::core::{GUID, HRESULT, Interface};
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};

/// The disocclusion pass's permutations; only the depth direction matters.
const DISOCCLUSION: [u128; 8] = [
    0x65ea28952e20124c42d0b201d611f697,
    0x69066bbea278225532180a1ba949bc87,
    0x5083f9e65fa2b31cbfd747e42eac194a,
    0x965cde2b6e2c1a2c8ed242273a8d0c3e,
    0x6c946cbe30564cf4b25f560b8d1b24ff,
    0xaacc252bfd9144d0c612990c36bc794b,
    0xb6f7960897972fe0b433c3bade10d412,
    0x40500befd1463504f09f589f7c3f93de,
];

/// The interpolation pass's permutations; none changes what it does.
const INTERPOLATION: [u128; 4] = [
    0x42087d2125b40d15faf70440a3b81524,
    0xb95690a05f2a575a6b8dc591b5f24ee4,
    0x857e089c7bff8ca919a3ef6d20f5458c,
    0x28d8b64d8cde6d69353fda45537b1c44,
];

static DISOCCLUSION_STANDARD: &[u8] = include_bytes!("../../../shaders/fgcar/disocclusion.dxil");
static DISOCCLUSION_INVERTED: &[u8] = include_bytes!("../../../shaders/fgcar/disocclusion-inverted.dxil");
static INTERPOLATION_EDGE: &[u8] = include_bytes!("../../../shaders/fgcar/interpolation.dxil");
static INTERPOLATION_PLAIN: &[u8] = include_bytes!("../../../shaders/fgcar/interpolation-no-edge.dxil");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub(crate) car: bool,
    pub(crate) edge: bool,
}

impl Wanted {
    pub(crate) fn any(self) -> bool {
        self.car || self.edge
    }
}

/// Which of AMD's passes were swapped for ours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Passes {
    pub(crate) disocclusion: bool,
    pub(crate) interpolation: bool,
}

impl Passes {
    /// Whether the car's mask may be handed to the generator. Given the mask,
    /// our disocclusion pass writes hold weights and the zoom into the
    /// disocclusion mask, which only our interpolation pass reads: AMD's reads
    /// them as disoccluded. Without it, ours writes AMD's 0 or 1.
    pub(crate) fn car(self) -> bool {
        self.disocclusion && self.interpolation
    }
}

/// One of AMD's passes the fixes swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
    Disocclusion,
    Interpolation,
}

impl Pass {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Pass::Disocclusion => "disocclusion",
            Pass::Interpolation => "interpolation",
        }
    }
}

/// What a context gets of the fixes in `wanted` (some) with `swapped`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Every wanted fix runs.
    Active,
    /// The car fix is off: `missing` of its two passes was not swapped. The
    /// edge fade runs if it was wanted and the interpolation pass was swapped.
    CarOff { missing: Pass },
    /// No pass a wanted fix needs was swapped.
    NotFound,
}

pub(crate) fn outcome(wanted: Wanted, swapped: Passes) -> Outcome {
    if wanted.car {
        match (swapped.disocclusion, swapped.interpolation) {
            (true, true) => Outcome::Active,
            (true, false) => Outcome::CarOff { missing: Pass::Interpolation },
            (false, true) => Outcome::CarOff { missing: Pass::Disocclusion },
            (false, false) => Outcome::NotFound,
        }
    } else if swapped.interpolation {
        Outcome::Active
    } else {
        Outcome::NotFound
    }
}

/// A leaked copy of the original method table, and the table's address.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static TABLE: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// While a context is made on this thread: depth inverted, wanted, swapped so far.
    static MAKING: Cell<Option<(bool, Wanted, Passes)>> = const { Cell::new(None) };
}

/// The checksum of a DXBC container: its bytes 4 to 20.
fn checksum(code: &[u8]) -> Option<u128> {
    let header = code.get(..20)?;
    (header[..4] == *b"DXBC").then(|| u128::from_be_bytes(header[4..20].try_into().unwrap()))
}

/// Hooks `CreateComputePipelineState` once; false if it could not be.
fn install(device: &ID3D12Device) -> bool {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: an interface pointer points at its method table's address.
    let table = unsafe { *(device.as_raw() as *const usize) };
    match TABLE.load(Acquire) {
        0 => {}
        usize::MAX => return false,
        installed => return installed == table,
    }
    let words = size_of::<ID3D12Device_Vtbl>() / size_of::<usize>();
    let copy: &'static mut [usize] = Box::leak(vec![0usize; words].into_boxed_slice());
    // SAFETY: the table holds ID3D12Device's methods at least; it is read,
    // made writable, and one entry is replaced by a function of its type.
    unsafe {
        std::ptr::copy_nonoverlapping(table as *const usize, copy.as_mut_ptr(), words);
        ORIGINAL.store(copy.as_ptr() as usize, Release);
        let mut old = 0;
        if VirtualProtect(table as *const c_void, size_of::<ID3D12Device_Vtbl>(), PAGE_READWRITE, &mut old) == 0 {
            tracing::warn!("FSR frame generation fixes: the device's method table cannot be written; off");
            TABLE.store(usize::MAX, Release);
            return false;
        }
        let vtbl = &mut *(table as *mut ID3D12Device_Vtbl);
        // One aligned pointer store: other threads see the old entry or the new.
        std::ptr::write_volatile(&mut vtbl.CreateComputePipelineState, create_compute);
        VirtualProtect(table as *const c_void, size_of::<ID3D12Device_Vtbl>(), old, &mut old);
    }
    TABLE.store(table, Release);
    tracing::debug!("FSR frame generation fixes: compute pipeline creation is watched (method table {table:#x})");
    true
}

fn original() -> &'static ID3D12Device_Vtbl {
    // SAFETY: set before the entry is replaced, never freed.
    unsafe { &*(ORIGINAL.load(Acquire) as *const ID3D12Device_Vtbl) }
}

/// Runs `f`, which makes a context on `device`, with the passes in `wanted`
/// swapped for ours; returns which were.
pub(crate) fn creating<T>(device: &ID3D12Device, inverted: bool, wanted: Wanted, f: impl FnOnce() -> T) -> (T, Passes) {
    if !wanted.any() || !install(device) {
        return (f(), Passes::default());
    }
    making((inverted, wanted, Passes::default()), f)
}

/// Runs `f` with `MAKING` set to `state`; returns what `f` made and the passes swapped by
/// then. `MAKING` gets its earlier value back however `f` ends, so a panic leaves nothing
/// set and a call inside another `creating` doesn't clear the outer one's.
fn making<T>(state: (bool, Wanted, Passes), f: impl FnOnce() -> T) -> (T, Passes) {
    struct Restore(Option<(bool, Wanted, Passes)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            _ = MAKING.try_with(|m| m.set(self.0));
        }
    }
    let _restore = Restore(MAKING.with(|m| m.replace(Some(state))));
    let made = f();
    let swapped = MAKING.with(Cell::get).map_or_else(Passes::default, |(_, _, swapped)| swapped);
    (made, swapped)
}

fn ours_for(hash: u128, inverted: bool, wanted: Wanted) -> Option<(&'static [u8], Passes)> {
    if wanted.car && DISOCCLUSION.contains(&hash) {
        let ours = if inverted { DISOCCLUSION_INVERTED } else { DISOCCLUSION_STANDARD };
        Some((ours, Passes { disocclusion: true, interpolation: false }))
    } else if wanted.any() && INTERPOLATION.contains(&hash) {
        let ours = if wanted.edge { INTERPOLATION_EDGE } else { INTERPOLATION_PLAIN };
        Some((ours, Passes { disocclusion: false, interpolation: true }))
    } else {
        None
    }
}

/// Ours for the pass `desc` makes, while a context is made on this thread: the
/// thread's `MAKING`, our bytecode and which pass it is.
///
/// # Safety
///
/// `desc` is null or points at a description whose bytecode pointer, when not
/// null, has `BytecodeLength` readable bytes.
unsafe fn ours_for_desc(desc: *const D3D12_COMPUTE_PIPELINE_STATE_DESC) -> Option<((bool, Wanted, Passes), &'static [u8], Passes)> {
    // A thread past its thread-locals' end makes no context.
    let making = MAKING.try_with(Cell::get).ok().flatten()?;
    let (inverted, wanted, _) = making;
    // SAFETY: by the caller.
    let code = unsafe { desc.as_ref() }?.CS;
    if code.pShaderBytecode.is_null() || code.BytecodeLength < 20 {
        return None;
    }
    // SAFETY: by the caller, at least 20 bytes.
    let bytes = unsafe { std::slice::from_raw_parts(code.pShaderBytecode.cast::<u8>(), 20) };
    let (ours, pass) = ours_for(checksum(bytes)?, inverted, wanted)?;
    Some((making, ours, pass))
}

/// Our hook of `CreateComputePipelineState`. Nothing in it unwinds into the
/// caller (the runtime's C++, which a panic would abort): a panic while
/// choosing makes AMD's pass, and one while saying that ours was refused is
/// dropped.
unsafe extern "system" fn create_compute(
    this: *mut c_void,
    desc: *const D3D12_COMPUTE_PIPELINE_STATE_DESC,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    let create = original().CreateComputePipelineState;
    // SAFETY: the caller's description, as the method takes it.
    let found = std::panic::catch_unwind(|| unsafe { ours_for_desc(desc) }).ok().flatten();
    // SAFETY: the call as it was made, to the method it was made for; the
    // caller owns the description and the other pointers.
    unsafe {
        let Some(((inverted, wanted, mut swapped), ours, pass)) = found else {
            return create(this, desc, iid, out);
        };
        // AMD's root signature, borrowed; only the bytecode changes. A cached
        // blob is of AMD's bytecode and would make the driver refuse ours.
        let mut patched = ManuallyDrop::new(desc.read());
        patched.CS = D3D12_SHADER_BYTECODE { pShaderBytecode: ours.as_ptr().cast(), BytecodeLength: ours.len() };
        patched.CachedPSO = D3D12_CACHED_PIPELINE_STATE { pCachedBlob: std::ptr::null(), CachedBlobSizeInBytes: 0 };
        let result = create(this, &*patched, iid, out);
        if result.is_ok() {
            swapped.disocclusion |= pass.disocclusion;
            swapped.interpolation |= pass.interpolation;
            _ = MAKING.try_with(|m| m.set(Some((inverted, wanted, swapped))));
            result
        } else {
            _ = std::panic::catch_unwind(|| {
                tracing::warn!(
                    hr = format_args!("{:#x}", result.0),
                    disocclusion = pass.disocclusion,
                    interpolation = pass.interpolation,
                    "FSR frame generation fixes: our pass was refused; AMD's is used"
                );
            });
            create(this, desc, iid, out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drivers refuse unsigned DXIL (a checksum of zeroes).
    #[test]
    fn ours_are_signed_dxbc_containers() {
        for ours in [DISOCCLUSION_STANDARD, DISOCCLUSION_INVERTED, INTERPOLATION_EDGE, INTERPOLATION_PLAIN] {
            let length = u32::from_le_bytes(ours[24..28].try_into().unwrap()) as usize;
            assert_eq!(length, ours.len());
            assert!(checksum(ours).is_some_and(|hash| hash != 0));
        }
    }

    #[test]
    fn each_pass_is_swapped_only_when_asked() {
        let car = Wanted { car: true, edge: false };
        let edge = Wanted { car: false, edge: true };
        let both = Wanted { car: true, edge: true };
        let (d, i) = (
            Passes { disocclusion: true, interpolation: false },
            Passes { disocclusion: false, interpolation: true },
        );
        let disocclusion = DISOCCLUSION[3];
        let interpolation = INTERPOLATION[2];
        let ours = |hash, inverted, wanted| ours_for(hash, inverted, wanted).map(|(o, p): (&[u8], _)| (o.as_ptr(), p));
        assert_eq!(ours(disocclusion, true, car), Some((DISOCCLUSION_INVERTED.as_ptr(), d)));
        assert_eq!(ours(disocclusion, false, both), Some((DISOCCLUSION_STANDARD.as_ptr(), d)));
        assert!(ours(disocclusion, false, edge).is_none());
        // The car fix takes the interpolation pass for its shadow, with the
        // edge fade only if that is asked for too.
        assert_eq!(ours(interpolation, false, car), Some((INTERPOLATION_PLAIN.as_ptr(), i)));
        assert_eq!(ours(interpolation, true, edge), Some((INTERPOLATION_EDGE.as_ptr(), i)));
        assert_eq!(ours(interpolation, true, both), Some((INTERPOLATION_EDGE.as_ptr(), i)));
        assert!(ours(0x1234, false, both).is_none());
    }

    /// The car's mask needs both passes: either alone would leave a pass of
    /// AMD's reading what ours wrote, or ours reading AMD's.
    #[test]
    fn the_car_mask_needs_both_passes() {
        let passes = |disocclusion, interpolation| Passes { disocclusion, interpolation };
        assert!(passes(true, true).car());
        assert!(!passes(true, false).car());
        assert!(!passes(false, true).car());
        assert!(!passes(false, false).car());
    }

    #[test]
    fn the_outcome_names_what_runs() {
        let passes = |disocclusion, interpolation| Passes { disocclusion, interpolation };
        let car = Wanted { car: true, edge: false };
        let edge = Wanted { car: false, edge: true };
        let both = Wanted { car: true, edge: true };
        for wanted in [car, both] {
            assert_eq!(outcome(wanted, passes(true, true)), Outcome::Active, "{wanted:?}");
            assert_eq!(
                outcome(wanted, passes(true, false)),
                Outcome::CarOff { missing: Pass::Interpolation },
                "{wanted:?}"
            );
            assert_eq!(
                outcome(wanted, passes(false, true)),
                Outcome::CarOff { missing: Pass::Disocclusion },
                "{wanted:?}"
            );
            assert_eq!(outcome(wanted, passes(false, false)), Outcome::NotFound, "{wanted:?}");
        }
        // The edge fade needs only the interpolation pass.
        assert_eq!(outcome(edge, passes(false, true)), Outcome::Active);
        assert_eq!(outcome(edge, passes(true, true)), Outcome::Active);
        assert_eq!(outcome(edge, passes(false, false)), Outcome::NotFound);
        assert_eq!(outcome(edge, passes(true, false)), Outcome::NotFound);
    }

    /// The hook takes AMD's pass only while a context is made on this thread,
    /// and never for a null description or too short bytecode.
    #[test]
    fn a_pass_is_chosen_only_while_making() {
        let mut code = [0u8; 20];
        code[..4].copy_from_slice(b"DXBC");
        code[4..].copy_from_slice(&DISOCCLUSION[0].to_be_bytes());
        let desc = |length| D3D12_COMPUTE_PIPELINE_STATE_DESC {
            CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: length },
            ..Default::default()
        };
        let (whole, short) = (desc(code.len()), desc(19));
        let car = Wanted { car: true, edge: false };
        // SAFETY: descriptions of live bytes, or null.
        let choose = |d: *const D3D12_COMPUTE_PIPELINE_STATE_DESC| unsafe { ours_for_desc(d) };
        assert!(choose(&whole).is_none(), "not while making");
        let ((), _) = making((false, car, Passes::default()), || {
            let (state, ours, pass) = choose(&whole).expect("AMD's disocclusion pass");
            assert_eq!(state, (false, car, Passes::default()));
            assert_eq!(ours.as_ptr(), DISOCCLUSION_STANDARD.as_ptr());
            assert_eq!(pass, Passes { disocclusion: true, interpolation: false });
            assert!(choose(&short).is_none());
            assert!(choose(std::ptr::null()).is_none());
        });
    }

    #[test]
    fn making_is_restored_after_nesting_and_panics() {
        let edge = Wanted { car: false, edge: true };
        let found = Passes { disocclusion: true, interpolation: true };
        let ((inner, outer_before), outer) = making((false, edge, Passes::default()), || {
            let inner = making((true, Wanted::default(), Passes::default()), || {
                MAKING.with(|m| m.set(Some((true, Wanted::default(), found))));
            });
            (inner, MAKING.with(Cell::get))
        });
        assert_eq!(inner, ((), found));
        assert_eq!(outer_before, Some((false, edge, Passes::default())));
        assert_eq!(outer, Passes::default());
        assert_eq!(MAKING.with(Cell::get), None);

        let panicked = std::panic::catch_unwind(|| making((false, edge, Passes::default()), || panic!("in f")));
        assert!(panicked.is_err());
        assert_eq!(MAKING.with(Cell::get), None);
    }
}
