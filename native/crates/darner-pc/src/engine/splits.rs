//! 4-way Lighting phase split (`A1`/`A2`/`B`/`C`), 2-way Phase 11 (`scene, water`)
//! split (`P11A`/`P11B`), and post-sentinel worker wake deferral (`DEFER_WAKE`) for
//! retail `1.0.2.1` (`b99f876b`).
//!
//! Adapted from Vodka 0.9.2 (`apps/larp/src/subrender.rs`, GPL-3.0-or-later,
//! incorporating LarpCeption v2 `35bfab6`, @uttogg #3051, @iPixzl #3186, #3666,
//! and @ZakME #245), integrated cleanly with Darner Native's [`super::order`]
//! and [`super::threads`].
//!
//! Every feature tier pre-verifies all expected byte signatures before writing
//! any hook and rolls back atomically on error (failing closed cleanly).
use std::cell::{Cell, UnsafeCell};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
};

/// Retail `1.0.2.1` executable BLAKE3 digest (`crate::title::BUILD`).
const RETAIL_1_0_2_1_BLAKE3: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const RETAIL_RUN_PHASES_RVA: usize = 0x43C_38A0;

/// Virtual kind slots inside [`super::order`]'s `KINDS = 256` table so each
/// split part gets its own EMA duration, readiness, and telemetry entry.
pub(super) const KIND_LIGHT_A1: usize = 250;
pub(super) const KIND_LIGHT_A2: usize = 251;
pub(super) const KIND_LIGHT_B: usize = 252;
pub(super) const KIND_LIGHT_C: usize = 253;
pub(super) const KIND_P11_A: usize = 254;
pub(super) const KIND_P11_B: usize = 255;

#[derive(Clone, Copy)]
struct ByteCheck {
    name: &'static str,
    rva: usize,
    expected: &'static [u8],
}

#[derive(Clone, Copy)]
struct CallSitePatch {
    name: &'static str,
    rva: usize,
    expected: [u8; 5],
}

#[derive(Clone, Copy)]
struct TlsLoadCheck {
    name: &'static str,
    rva: usize,
    prefix: &'static [u8],
}

#[derive(Clone, Copy, Debug)]
enum SiteHook {
    Call(usize),
    Jump(usize),
}

fn hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// # Safety
/// Every `[base + check.rva .. + check.expected.len()]` must be readable mapped memory.
unsafe fn verify_byte_checks(base: usize, checks: &[ByteCheck]) -> Result<(), String> {
    for check in checks {
        // SAFETY: caller guarantees readable mapped memory for this image.
        let actual = unsafe { std::slice::from_raw_parts((base + check.rva) as *const u8, check.expected.len()) };
        if actual != check.expected {
            return Err(format!(
                "{} at title+{:#x} byte mismatch (expected {}, got {})",
                check.name,
                check.rva,
                hex_bytes(check.expected),
                hex_bytes(actual),
            ));
        }
    }
    Ok(())
}

/// # Safety
/// Every `[base + site.rva .. + 5]` must be readable mapped memory.
unsafe fn verify_call_sites(base: usize, sites: &[CallSitePatch]) -> Result<(), String> {
    for site in sites {
        if site.expected[0] != 0xE8 {
            return Err(format!("{} at title+{:#x} is not a direct call (E8)", site.name, site.rva));
        }
        // SAFETY: caller guarantees readable mapped memory for this image.
        let actual = unsafe { std::slice::from_raw_parts((base + site.rva) as *const u8, 5) };
        if actual != site.expected {
            return Err(format!(
                "{} at title+{:#x} byte mismatch (expected {}, got {})",
                site.name,
                site.rva,
                hex_bytes(&site.expected),
                hex_bytes(actual),
            ));
        }
    }
    Ok(())
}

const TLS_LOAD_LEN: usize = 9;
const TLS_RCX_LOAD: [u8; TLS_LOAD_LEN] = [0x65, 0x48, 0x8B, 0x0C, 0x25, 0x58, 0x00, 0x00, 0x00];
const TLS_LOAD_RELOCATED_TAIL: [u8; 4] = [0x0F, 0x1F, 0x40, 0x00];
const TLS_RCX_THUNK_LEA: [u8; 3] = [0x48, 0x8D, 0x89];
const TLS_RCX_THUNK_LEN: usize = 17;

fn is_readable_range(addr: usize, len: usize) -> bool {
    const PAGE_READ_MASK: u32 = 0x02 | 0x04 | 0x08 | 0x20 | 0x40 | 0x80;
    let Some(end) = addr.checked_add(len) else {
        return false;
    };
    let mut mbi = core::mem::MaybeUninit::<MEMORY_BASIC_INFORMATION>::zeroed();
    // SAFETY: VirtualQuery probes address-space metadata without dereferencing `addr`.
    let got = unsafe { VirtualQuery(addr as *const core::ffi::c_void, mbi.as_mut_ptr(), core::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
    if got < core::mem::size_of::<MEMORY_BASIC_INFORMATION>() {
        return false;
    }
    // SAFETY: VirtualQuery initialized `mbi` when returning >= size_of.
    let mbi = unsafe { mbi.assume_init() };
    let base = mbi.BaseAddress as usize;
    let Some(region_end) = base.checked_add(mbi.RegionSize) else {
        return false;
    };
    mbi.State == MEM_COMMIT
        && (mbi.Protect & (PAGE_NOACCESS | PAGE_GUARD)) == 0
        && (mbi.Protect & PAGE_READ_MASK) != 0
        && addr >= base
        && end <= region_end
}

fn is_tls_rcx_thunk(bytes: &[u8]) -> bool {
    let Ok(bytes) = <&[u8; TLS_RCX_THUNK_LEN]>::try_from(bytes) else {
        return false;
    };
    let disp = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    bytes[..TLS_LOAD_LEN] == TLS_RCX_LOAD
        && bytes[TLS_LOAD_LEN..TLS_LOAD_LEN + 3] == TLS_RCX_THUNK_LEA
        && disp != 0
        && disp % 8 == 0
        && bytes[16] == 0xC3
}

fn is_tls_rcx_load_at(load_addr: usize, bytes: &[u8]) -> bool {
    let Ok(bytes) = <&[u8; TLS_LOAD_LEN]>::try_from(bytes) else {
        return false;
    };
    if *bytes == TLS_RCX_LOAD {
        return true;
    }
    if bytes[0] != 0xE8 || bytes[5..] != TLS_LOAD_RELOCATED_TAIL {
        return false;
    }
    let rel = i32::from_le_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    if rel == 0 {
        return false;
    }
    let Some(next_ip) = load_addr.checked_add(5) else {
        return false;
    };
    let target = next_ip.wrapping_add_signed(rel as isize);
    if !is_readable_range(target, TLS_RCX_THUNK_LEN) {
        return false;
    }
    // SAFETY: `is_readable_range` confirmed committed readable memory.
    let thunk = unsafe { std::slice::from_raw_parts(target as *const u8, TLS_RCX_THUNK_LEN) };
    is_tls_rcx_thunk(thunk)
}

/// # Safety
/// `[base + check.rva .. + prefix.len() + 9]` must be readable mapped memory.
unsafe fn verify_tls_load_check(base: usize, check: &TlsLoadCheck) -> Result<(), String> {
    let len = check.prefix.len() + TLS_LOAD_LEN;
    let site_addr = base + check.rva;
    // SAFETY: caller guarantees readable mapped memory for this image.
    let actual = unsafe { std::slice::from_raw_parts(site_addr as *const u8, len) };
    let (prefix, load) = actual.split_at(check.prefix.len());
    if prefix != check.prefix || !is_tls_rcx_load_at(site_addr + check.prefix.len(), load) {
        return Err(format!(
            "{} at title+{:#x} byte mismatch (expected {} + mov rcx, gs:[0x58] or validated TLS thunk, got {})",
            check.name,
            check.rva,
            hex_bytes(check.prefix),
            hex_bytes(actual),
        ));
    }
    Ok(())
}

/// # Safety
/// `base` is the mapped retail image before title threads run.
unsafe fn place_site(base: usize, site: &CallSitePatch, hook: SiteHook) -> Result<(), darner_loader::DetourError> {
    let at = base + site.rva;
    match hook {
        // SAFETY: by contract.
        SiteHook::Call(f) => unsafe { darner_loader::call_site(at, &site.expected, f) },
        // SAFETY: by contract; overwrites exact verified 5-byte call with `jmp` to shadow-stack-balanced stub.
        SiteHook::Jump(f) => unsafe { darner_loader::replace(at, &site.expected, f) },
    }
}

/// # Safety
/// `site` currently holds what `place_site` wrote.
unsafe fn restore_site(base: usize, site: &CallSitePatch) -> Result<(), darner_loader::DetourError> {
    let at = base + site.rva;
    // SAFETY: 5 bytes in mapped code.
    let now: [u8; 5] = unsafe { std::ptr::read_unaligned(at as *const [u8; 5]) };
    // SAFETY: by contract.
    unsafe { darner_loader::patch(at, &now, &site.expected) }
}

/// Places every hook of one feature tier, or rolls back completely.
///
/// # Safety
/// `base` is the mapped retail image before any title thread runs.
unsafe fn install_sites(base: usize, sites: &[(CallSitePatch, SiteHook)]) -> Result<(), String> {
    let checks: Vec<CallSitePatch> = sites.iter().map(|&(site, _)| site).collect();
    // SAFETY: by contract.
    unsafe { verify_call_sites(base, &checks)? };
    for (n, (site, hook)) in sites.iter().enumerate() {
        // SAFETY: verified above.
        if let Err(e) = unsafe { place_site(base, site, *hook) } {
            for (placed, _) in sites[..n].iter().rev() {
                // SAFETY: placed above.
                if let Err(undo) = unsafe { restore_site(base, placed) } {
                    tracing::error!(
                        "subrender splits: {} at title+{:#x} could not be restored ({undo}); leaving pass-through",
                        placed.name,
                        placed.rva,
                    );
                }
            }
            return Err(format!("{} at title+{:#x}: {e}", site.name, site.rva));
        }
    }
    Ok(())
}

// ============================================================================
// Retail 1.0.2.1 Verified Sites & Signatures
// ============================================================================

const SITE_LOCK: CallSitePatch = CallSitePatch { name: "defer_lock_and_wake", rva: 0x43C_3B41, expected: [0xE8, 0xFA, 0x7A, 0xAD, 0x00] };
const SITE_WAKE: CallSitePatch = CallSitePatch { name: "defer_wake", rva: 0x43C_407A, expected: [0xE8, 0xB1, 0x18, 0xC4, 0xFB] };
const SITE_WAVE_WAIT: CallSitePatch = CallSitePatch { name: "wave_wait", rva: 0x43C_3D58, expected: [0xE8, 0x73, 0x47, 0xDB, 0xFB] };
const SITE_EXEC: CallSitePatch = CallSitePatch { name: "split_exec_task", rva: 0x43C_430F, expected: [0xE8, 0x5C, 0x00, 0x00, 0x00] };

const WAVE_WAIT_RVA: usize = 0x0017_84D0;
const WAVE_WORKERS_RVA: usize = 0x09C3_D7DC;
const QUEUE_RING_LEN: usize = 128;

const DEFER_WAKE_CHECKS: [ByteCheck; 5] = [
    ByteCheck {
        name: "sentinel loop entry",
        rva: 0x043C_3B24,
        expected: &[
            0x83, 0x3D, 0xB1, 0x9C, 0x87, 0x05, 0x00, 0x48, 0xBF, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
            0x0F, 0x84, 0x00, 0x02, 0x00, 0x00, 0x45, 0x31, 0xF6, 0x48, 0x89, 0xD9,
        ],
    },
    ByteCheck {
        name: "sentinel push",
        rva: 0x043C_3B46,
        expected: &[
            0x8B, 0x05, 0x04, 0x83, 0x87, 0x05, 0x3D, 0x80, 0x00, 0x00, 0x00, 0x0F, 0x84, 0xAE, 0x00, 0x00, 0x00,
            0x8B, 0x05, 0xEB, 0x82, 0x87, 0x05, 0xFF, 0xC0, 0x89, 0x05, 0xE3, 0x82, 0x87, 0x05, 0x3D, 0x80, 0x00,
            0x00, 0x00, 0x0F, 0x84, 0x86, 0x00, 0x00, 0x00, 0x8B, 0x05, 0xD2, 0x82, 0x87, 0x05, 0x48, 0x8D, 0x0D,
            0xB3, 0x7E, 0x87, 0x05, 0x48, 0x98, 0x48, 0xC7, 0x04, 0xC1, 0x00, 0x00, 0x00, 0x00, 0x48, 0x89, 0xD9,
            0x8B, 0x05, 0xB8, 0x82, 0x87, 0x05, 0xFF, 0x05, 0xBA, 0x82, 0x87, 0x05, 0xE8, 0x95, 0x7A, 0xAD, 0x00,
        ],
    },
    ByteCheck {
        name: "sentinel loop end",
        rva: 0x043C_3BE1,
        expected: &[
            0x41, 0xFF, 0xC6, 0x44, 0x3B, 0x35, 0xF1, 0x9B, 0x87, 0x05, 0x0F, 0x82, 0x4D, 0xFF, 0xFF, 0xFF, 0xE9,
            0x45, 0x01, 0x00, 0x00,
        ],
    },
    ByteCheck {
        name: "wave completion wait",
        rva: 0x043C_3D3B,
        expected: &[
            0x48, 0x89, 0xEF, 0x45, 0x89, 0xE4, 0x4C, 0x8D, 0x35, 0x40, 0x81, 0x87, 0x05, 0x4C, 0x89, 0xF1, 0x49,
            0x8D, 0x6E, 0xD8, 0xE8, 0xBC, 0x91, 0x1E, 0x01, 0x49, 0x8B, 0x4E, 0xF0,
        ],
    },
    ByteCheck {
        name: "wait wrapper",
        rva: WAVE_WAIT_RVA,
        expected: &[0xBA, 0xFF, 0xFF, 0xFF, 0xFF, 0x48, 0xFF, 0x25, 0x44, 0xB6, 0x61, 0x06],
    },
];

const FREE_PHASE_RVA: usize = 0x04EA_5B20;
const FREE_PHASE_ENTRY: [u8; 7] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20];
const FREE_PHASE_CHECKS: [ByteCheck; 2] = [
    ByteCheck { name: "free_phase entry", rva: FREE_PHASE_RVA, expected: &FREE_PHASE_ENTRY },
    ByteCheck {
        name: "free_phase tls clear",
        rva: 0x04EA_5B43,
        expected: &[0x48, 0xC7, 0x80, 0xE8, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
    },
];

const SITE_LIGHT_VP: CallSitePatch = CallSitePatch { name: "light_vp", rva: 0x015B_4B3A, expected: [0xE8, 0xA1, 0xF3, 0xA4, 0x03] };
const SITE_LIGHT_3F: CallSitePatch = CallSitePatch { name: "light_at_3f", rva: 0x015B_4B71, expected: [0xE8, 0xDA, 0x4E, 0xDB, 0xFE] };
const SITE_LIGHT_5120: CallSitePatch = CallSitePatch { name: "light_at_5120", rva: 0x015B_5120, expected: [0xE8, 0x4B, 0x7A, 0xB1, 0x03] };
const SITE_MIRROR_WEIGHTS: CallSitePatch = CallSitePatch { name: "mirror_weights", rva: 0x025E_852E, expected: [0xE8, 0x2D, 0x4F, 0x85, 0x02] };
const SITE_LIGHT_47: CallSitePatch = CallSitePatch { name: "light_at_47", rva: 0x015B_58AE, expected: [0xE8, 0x9D, 0x41, 0xDB, 0xFE] };
const SITE_LIGHT_48: CallSitePatch = CallSitePatch { name: "light_at_48", rva: 0x015B_5C14, expected: [0xE8, 0x37, 0x3E, 0xDB, 0xFE] };
const SITE_LIGHT_49: CallSitePatch = CallSitePatch { name: "light_at_49", rva: 0x015B_5C66, expected: [0xE8, 0xE5, 0x3D, 0xDB, 0xFE] };
const SITE_LIGHT_49B: CallSitePatch = CallSitePatch { name: "light_at_49b", rva: 0x015B_6207, expected: [0xE8, 0x04, 0x23, 0xCE, 0x01] };
const SITE_LIGHT_62EB: CallSitePatch = CallSitePatch { name: "light_at_62eb", rva: 0x015B_62EB, expected: [0xE8, 0x30, 0x40, 0xFE, 0x01] };
const SITE_LIGHT_63B4: CallSitePatch = CallSitePatch { name: "light_at_63b4", rva: 0x015B_63B4, expected: [0xE8, 0x27, 0xBF, 0xD1, 0x03] };
const SITE_LIGHT_4E: CallSitePatch = CallSitePatch { name: "light_at_4e", rva: 0x015B_644A, expected: [0xE8, 0x01, 0x36, 0xDB, 0xFE] };

const MIRROR_UPLOAD: ByteCheck = ByteCheck {
    name: "mirror weights upload",
    rva: 0x04E3_D460,
    expected: &[0x48, 0x81, 0xC1, 0x80, 0x27, 0x01, 0x00, 0xE9, 0x54, 0xA4, 0x1F, 0xFB],
};
const MIRROR_NOTIFY: ByteCheck = ByteCheck {
    name: "mirror weights notify",
    rva: 0x04DA_8E20,
    expected: &[0x0F, 0xB7, 0xD2, 0x41, 0xB1, 0x01, 0xC1, 0xEA, 0x02, 0xE9, 0xE2, 0xDC, 0x25, 0xFB],
};

const LIGHT_2WAY_TARGET_CHECKS: [ByteCheck; 7] = [
    MIRROR_UPLOAD,
    MIRROR_NOTIFY,
    ByteCheck {
        name: "mirror weights upload arguments",
        rva: 0x025E_851B,
        expected: &[
            0x4C, 0x8D, 0x44, 0x24, 0x20, 0x41, 0xB9, 0x30, 0x00, 0x00, 0x00,
            0x89, 0xF2, 0xC1, 0xEB, 0x02, 0x48, 0x89, 0xF9,
        ],
    },
    ByteCheck {
        name: "mirror weights notify and clear",
        rva: 0x025E_8533,
        expected: &[
            0x48, 0x89, 0xF9, 0x89, 0xF2, 0x49, 0x89, 0xC0, 0xE8, 0xE0, 0x08, 0x7C, 0x02,
            0x66, 0xC7, 0x84, 0x5F, 0xC0, 0x70, 0x00, 0x00, 0x00, 0x00,
        ],
    },
    ByteCheck {
        name: "lighting viewport and saved slot",
        rva: 0x015B_4B2B,
        expected: &[0x48, 0x8D, 0x8B, 0x80, 0x07, 0x00, 0x00, 0x48, 0x89, 0x8C, 0x24, 0x98, 0x00, 0x00, 0x00],
    },
    ByteCheck { name: "lighting body", rva: 0x015B_4AB0, expected: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54] },
    ByteCheck { name: "lighting epilog", rva: 0x015B_6D84, expected: &[0xE8, 0xF7, 0x65, 0xA7, 0x00, 0xE8, 0xD2, 0xD3, 0xA4, 0x03] },
];

const LIGHT_49_TARGET_CHECK: TlsLoadCheck =
    TlsLoadCheck { name: "lighting 0x49 target", rva: 0x015B_5C3C, prefix: &[0x8B, 0x05, 0xEA, 0x2E, 0x85, 0x05] };

const LIGHT_3WAY_TARGET_CHECKS: [ByteCheck; 1] = [
    ByteCheck { name: "lighting 0x63ab target", rva: 0x015B_63AB, expected: &[0x49, 0x8B, 0x4D, 0x00, 0xBA, 0x01, 0x00, 0x00, 0x00] },
];

const LIGHT_4WAY_TARGET_CHECKS: [ByteCheck; 5] = [
    ByteCheck {
        name: "lighting dil load",
        rva: 0x015B_4DD8,
        expected: &[
            0x48, 0x8B, 0x05, 0x91, 0x77, 0xA2, 0x07,
            0x48, 0x83, 0xB8, 0x48, 0x02, 0x00, 0x00, 0x00,
            0x40, 0x0F, 0x95, 0xC7,
            0x83, 0x78, 0x08, 0x00,
            0x40, 0x0F, 0x95, 0xC6,
        ],
    },
    ByteCheck { name: "lighting and dil, sil", rva: 0x015B_4E09, expected: &[0x40, 0x20, 0xF7] },
    ByteCheck { name: "lighting test dil 1", rva: 0x015B_57E8, expected: &[0x40, 0x84, 0xFF] },
    ByteCheck { name: "lighting test dil 2", rva: 0x015B_5875, expected: &[0x40, 0x84, 0xFF] },
    ByteCheck { name: "lighting test dil 3", rva: 0x015B_59EA, expected: &[0x40, 0x84, 0xFF] },
];

const SITE_P11_58: CallSitePatch = CallSitePatch { name: "p11_at_58", rva: 0x0125_8B62, expected: [0xE8, 0xE9, 0x0E, 0x11, 0xFF] };
const SITE_P11_6D: CallSitePatch = CallSitePatch { name: "p11_at_6d", rva: 0x0125_90BA, expected: [0xE8, 0x91, 0x09, 0x11, 0xFF] };
const P11_CLEANUP: usize = 0x0125_9370;

const P11_TARGET_CHECKS: [ByteCheck; 7] = [
    ByteCheck { name: "p11 scene UAV getter", rva: 0x0542_5710, expected: &[0x48, 0x8B, 0x05, 0x41, 0x04, 0x24, 0x02, 0xC3] },
    ByteCheck { name: "p11 track request", rva: 0x04DB_CE00, expected: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53] },
    ByteCheck {
        name: "p11 scene UAV request",
        rva: 0x0125_9248,
        expected: &[
            0x49, 0x8B, 0x3F, 0xE8, 0xC0, 0xC4, 0x1C, 0x04, 0x48, 0x85, 0xC0, 0x74, 0x40, 0x4C, 0x8B, 0x40, 0x08, 0x41, 0x0F, 0xB7, 0x48, 0x12, 0xFF,
            0xC9, 0x66, 0x3B, 0x0D, 0x51, 0xA8, 0x6E, 0x09, 0x73, 0x2C, 0x0F, 0xB7, 0x48, 0x16, 0x4C, 0x8D, 0x4C, 0x24, 0x48, 0xB2, 0x01, 0x66, 0x41,
            0x89, 0x49, 0x04, 0x48, 0x89, 0xF9, 0x8B, 0x40, 0x12, 0x41, 0x89, 0x01, 0xC6, 0x87, 0xA4, 0x21, 0x01, 0x00, 0x01, 0x66, 0xC7, 0x44, 0x24,
            0x20, 0x05, 0x01, 0xE8, 0x6B, 0x3B, 0xB6, 0x03,
        ],
    },
    ByteCheck { name: "p11 body", rva: 0x0125_8AE0, expected: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57] },
    ByteCheck { name: "p11 0x6d target", rva: 0x0125_90B2, expected: &[0x49, 0x8B, 0x0F, 0xBA, 0x6D, 0x00, 0x00, 0x00] },
    ByteCheck {
        name: "p11 cleanup and epilog",
        rva: P11_CLEANUP,
        expected: &[0xE8, 0x9B, 0x62, 0xDB, 0x00, 0x48, 0x89, 0xF1, 0xBA, 0xCA, 0x33, 0x36, 0x2F],
    },
    ByteCheck {
        name: "p11 end_rt",
        rva: 0x004A_DDF0,
        expected: &[0x80, 0xB9, 0x7C, 0x23, 0x01, 0x00, 0x01, 0x75, 0x07, 0xC6, 0x81, 0x7C, 0x23, 0x01, 0x00, 0x00, 0xC3],
    },
];

// ============================================================================
// Deferred Worker Wakes (`DEFER_WAKE`)
// ============================================================================

static BASE: AtomicUsize = AtomicUsize::new(0);
static PENDING_LEN: AtomicUsize = AtomicUsize::new(0);
static PENDING_EVENTS: [AtomicUsize; 16] = [const { AtomicUsize::new(0) }; 16];
static DEFERRED_LEN: AtomicUsize = AtomicUsize::new(0);
static DEFER_WAKE_READY: AtomicBool = AtomicBool::new(false);
static DEFERRED_WAVES: AtomicU64 = AtomicU64::new(0);
static DEFER_WAKE_FALLBACKS: AtomicU64 = AtomicU64::new(0);

fn take_wakes(len: &AtomicUsize, events: &[AtomicUsize], mut wake: impl FnMut(usize)) -> usize {
    let n = len.swap(0, Ordering::AcqRel).min(events.len());
    for slot in &events[..n] {
        let ev = slot.load(Ordering::Relaxed);
        if ev != 0 {
            wake(ev);
        }
    }
    n
}

fn defer_wakes(pending: &AtomicUsize, deferred: &AtomicUsize) -> usize {
    let n = pending.swap(0, Ordering::AcqRel);
    deferred.store(n, Ordering::Release);
    n
}

fn may_defer_wake(pending: usize, workers: usize, count: usize, read_idx: usize, write_idx: usize) -> bool {
    pending != 0
        && pending <= PENDING_EVENTS.len()
        && pending == workers
        && read_idx < QUEUE_RING_LEN
        && write_idx < QUEUE_RING_LEN
        && count + workers <= QUEUE_RING_LEN
        && (read_idx + count) % QUEUE_RING_LEN == write_idx
}

fn flush_wakes(len: &AtomicUsize) -> usize {
    let base = BASE.load(Ordering::Acquire);
    take_wakes(len, &PENDING_EVENTS, |event| {
        if base != 0 {
            // SAFETY: `base + 0x5930` is the title's `SetEvent` wrapper; flushed on the Render thread.
            let set_event: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x5930) };
            set_event(event);
        }
    })
}

#[inline]
fn flush_pending_wakes() {
    flush_wakes(&PENDING_LEN);
}

#[inline]
fn flush_deferred_wakes() {
    if DEFERRED_LEN.load(Ordering::Relaxed) == 0 || flush_wakes(&DEFERRED_LEN) == 0 {
        return;
    }
    let n = DEFERRED_WAVES.fetch_add(1, Ordering::Relaxed) + 1;
    if n == 1 || (n >= 4096 && n.is_power_of_two()) {
        tracing::info!(
            "subrender wake: workers woken after wave sentinels (waves={n} fallbacks={})",
            DEFER_WAKE_FALLBACKS.load(Ordering::Relaxed),
        );
    }
}

fn wake_wave(base: usize, pending: usize) {
    if DEFER_WAKE_READY.load(Ordering::Relaxed) {
        // SAFETY: title queue words read under queue mutex on Render thread.
        let (workers, count, read_idx, write_idx) = unsafe {
            (
                ((base + WAVE_WORKERS_RVA) as *const u32).read_volatile() as usize,
                ((base + 0x9C3_BE50) as *const u32).read_volatile() as usize,
                ((base + 0x9C3_BE4C) as *const u32).read_volatile() as usize,
                ((base + 0x9C3_BE48) as *const u32).read_volatile() as usize,
            )
        };
        if may_defer_wake(pending, workers, count, read_idx, write_idx) {
            defer_wakes(&PENDING_LEN, &DEFERRED_LEN);
            return;
        }
        let n = DEFER_WAKE_FALLBACKS.fetch_add(1, Ordering::Relaxed) + 1;
        if n == 1 || (n >= 64 && n.is_power_of_two()) {
            tracing::warn!(
                "subrender wake: not deferred, woken under queue lock (pending={pending} workers={workers} count={count} read={read_idx} write={write_idx} fallbacks={n})"
            );
        }
    }
    flush_pending_wakes();
}

extern "system" fn wave_wait(event: usize) -> usize {
    flush_deferred_wakes();
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: `base + WAVE_WAIT_RVA` is the byte-verified wait wrapper.
    let wait: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + WAVE_WAIT_RVA) };
    wait(event)
}

extern "system" fn defer_wake(event: usize) -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return 0;
    }
    flush_deferred_wakes();
    let idx = PENDING_LEN.load(Ordering::Relaxed);
    if idx < PENDING_EVENTS.len() {
        PENDING_EVENTS[idx].store(event, Ordering::Relaxed);
        PENDING_LEN.store(idx + 1, Ordering::Release);
        1
    } else {
        // SAFETY: `base + 0x5930` is the title's `SetEvent` wrapper.
        let set_event: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x5930) };
        set_event(event)
    }
}

extern "system" fn defer_lock_and_wake(mutex: usize) -> usize {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: `base + 0x4E9_B640` is the queue mutex lock function.
    let lock_fn: extern "system" fn(usize) -> usize = unsafe { std::mem::transmute(base + 0x4E9_B640) };
    let res = lock_fn(mutex);
    let pending = PENDING_LEN.load(Ordering::Acquire);
    if pending != 0 && base != 0 {
        wake_wave(base, pending);
    }
    res
}

// ============================================================================
// Static Injected Phases & Drain Guards
// ============================================================================

#[repr(C, align(64))]
struct RagePhase {
    dep_sem: usize,  // +0x00
    fn_ptr: usize,   // +0x08
    this_ptr: usize, // +0x10
    arg_u32: u32,    // +0x18
    phase_id: u32,   // +0x1C
    _pad: [u64; 4],  // +0x20..+0x40
}

#[repr(transparent)]
struct StaticPhase(UnsafeCell<RagePhase>);

// SAFETY: written exclusively on the single Render thread inside `before_run_phases`
// after `claim_split_set` confirms no worker holds a previous split part; read-only
// by workers while in flight.
unsafe impl Sync for StaticPhase {}

impl StaticPhase {
    const fn new(phase_id: u32) -> Self {
        Self(UnsafeCell::new(RagePhase {
            dep_sem: 0,
            fn_ptr: 0,
            this_ptr: 0,
            arg_u32: 0,
            phase_id,
            _pad: [0; 4],
        }))
    }

    #[inline]
    fn addr(&self) -> usize {
        self.0.get() as usize
    }

    /// # Safety
    /// Exclusively called on the Render thread after `claim_split_set` succeeded.
    #[inline]
    unsafe fn write(&self, fn_ptr: usize, this_ptr: usize, arg_u32: u32, phase_id: u32) {
        // SAFETY: exclusive Render-thread access before wave dispatch.
        let p = unsafe { &mut *self.0.get() };
        p.dep_sem = 0;
        p.fn_ptr = fn_ptr;
        p.this_ptr = this_ptr;
        p.arg_u32 = arg_u32;
        p.phase_id = phase_id;
    }
}

static PART_A2_PHASE: StaticPhase = StaticPhase::new(1);
static PART_B_PHASE: StaticPhase = StaticPhase::new(1);
static PART_C_PHASE: StaticPhase = StaticPhase::new(1);
static P11_B_PHASE: StaticPhase = StaticPhase::new(0x0B);

static LIGHT_SRC_PHASE: AtomicUsize = AtomicUsize::new(0);
static P11_SRC_PHASE: AtomicUsize = AtomicUsize::new(0);
static LIGHT_TIER: AtomicU8 = AtomicU8::new(0);

static LIGHT_IN_FLIGHT: AtomicU32 = AtomicU32::new(0);
static P11_IN_FLIGHT: AtomicU32 = AtomicU32::new(0);
const LIGHT_PART_A: u32 = 1 << 0;
const LIGHT_PART_A2: u32 = 1 << 1;
const LIGHT_PART_B: u32 = 1 << 2;
const LIGHT_PART_C: u32 = 1 << 3;
const P11_PART_A: u32 = 1 << 0;
const P11_PART_B: u32 = 1 << 1;
static LIGHT_UNDRAINED_SKIPS: AtomicU64 = AtomicU64::new(0);
static P11_UNDRAINED_SKIPS: AtomicU64 = AtomicU64::new(0);

#[inline]
fn claim_split_set(in_flight: &AtomicU32, mask: u32) -> bool {
    in_flight.compare_exchange(0, mask, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

#[inline]
fn release_split_part(in_flight: &AtomicU32, part: u32) {
    in_flight.fetch_and(!part, Ordering::Release);
}

#[inline]
fn is_split_source(src: &AtomicUsize, phase: usize) -> bool {
    phase != 0 && src.load(Ordering::Acquire) == phase
}

#[inline]
fn take_split_source(src: &AtomicUsize, phase: usize) -> bool {
    is_split_source(src, phase) && src.compare_exchange(phase, 0, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

fn note_undrained(group: &str, skips: &AtomicU64, in_flight: &AtomicU32) {
    let n = skips.fetch_add(1, Ordering::Relaxed) + 1;
    if n == 1 || (n >= 64 && n.is_power_of_two()) {
        tracing::warn!(
            "{group} split: previous split set not drained (parts in flight {:#x}); frame left unsplit (skips={n})",
            in_flight.load(Ordering::Acquire),
        );
    }
}

static SPLIT_INSTALLED: AtomicBool = AtomicBool::new(false);
static SPLIT_3WAY_INSTALLED: AtomicBool = AtomicBool::new(false);
static SPLIT_4WAY_INSTALLED: AtomicBool = AtomicBool::new(false);
static P11_SPLIT_INSTALLED: AtomicBool = AtomicBool::new(false);

// ============================================================================
// Lighting & Phase 11 Synchronization State
// ============================================================================

static P11_EPOCH: AtomicU64 = AtomicU64::new(0);
static P11_READY_FAST: AtomicBool = AtomicBool::new(true);
static P11_SYNC: (Mutex<(u64, bool)>, Condvar) = (Mutex::new((0, true)), Condvar::new());

static SPLIT_EPOCH: AtomicU64 = AtomicU64::new(0);
static PAST_46_FAST: AtomicBool = AtomicBool::new(true);
static PAST_47_FAST: AtomicBool = AtomicBool::new(true);
static PART_A_DONE_FAST: AtomicBool = AtomicBool::new(true);
static PART_B_DONE_FAST: AtomicBool = AtomicBool::new(true);
static PART_A1_DONE_FAST: AtomicBool = AtomicBool::new(true);

#[derive(Clone, Copy)]
struct LightProgress {
    epoch: u64,
    past_46: bool,
    past_47: bool,
    a_done: bool,
    b_done: bool,
    a1_done: bool,
    a1_claimed: bool,
}

impl LightProgress {
    const fn new(epoch: u64, wait_for_a1: bool) -> Self {
        Self {
            epoch,
            past_46: false,
            past_47: false,
            a_done: false,
            b_done: false,
            a1_done: !wait_for_a1,
            a1_claimed: false,
        }
    }
}

static LIGHT_SYNC: Mutex<LightProgress> = Mutex::new(LightProgress::new(0, false));
static LIGHT_WAKE_B: Condvar = Condvar::new();
static LIGHT_WAKE_C: Condvar = Condvar::new();

const A1_WAIT_CAP: Duration = Duration::from_millis(100);
static A1_WAIT_TIMEOUTS: AtomicU64 = AtomicU64::new(0);

static ORIG_FREE_PHASE: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_LIGHT_MARKER_TARGET: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_LIGHT_SET_VP_TARGET: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_LIGHT_5120_TARGET: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_LIGHT_63B4_TARGET: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_LIGHT_3F_RESUME: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_LIGHT_5120_RESUME: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_LIGHT_49_RESUME: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_LIGHT_63B4_RESUME: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_P11_58_RESUME: AtomicUsize = AtomicUsize::new(0);
#[unsafe(no_mangle)]
static DARNER_P11_6D_RESUME: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// 0 = unsplit, 1 = Part A / A1, 2 = Part B, 3 = Part C, 4 = Part A2 (4-way)
    static TLS_LIGHT_ROLE: Cell<u8> = const { Cell::new(0) };
    static TLS_LIGHT_EPOCH: Cell<u64> = const { Cell::new(0) };
    static TLS_LIGHT_TIER: Cell<u8> = const { Cell::new(0) };
    /// 0 = unsplit, 1 = P11 Part A (0x58..0x6c), 2 = P11 Part B (0x6d..0x6f)
    static TLS_P11_ROLE: Cell<u8> = const { Cell::new(0) };
    /// Condvar wait time (us) accumulated by Part B / Part C during the active task,
    /// excluded from [`super::order`]'s work-duration average.
    static TLS_B_BLOCKED_US: Cell<u32> = const { Cell::new(0) };
    static TLS_C_BLOCKED_US: Cell<u32> = const { Cell::new(0) };
}

fn light_sync_reset(wait_for_a1: bool) -> u64 {
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    let epoch = g.epoch.wrapping_add(1);
    *g = LightProgress::new(epoch, wait_for_a1);
    SPLIT_EPOCH.store(epoch, Ordering::Release);
    PAST_46_FAST.store(false, Ordering::Release);
    PAST_47_FAST.store(false, Ordering::Release);
    PART_A_DONE_FAST.store(false, Ordering::Release);
    PART_B_DONE_FAST.store(false, Ordering::Release);
    PART_A1_DONE_FAST.store(!wait_for_a1, Ordering::Release);
    drop(g);
    LIGHT_WAKE_B.notify_all();
    LIGHT_WAKE_C.notify_all();
    epoch
}

fn light_signal_past_46() {
    if PAST_46_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    g.past_46 = true;
    drop(g);
    LIGHT_WAKE_B.notify_all();
    LIGHT_WAKE_C.notify_all();
}

fn light_signal_past_47() {
    PAST_46_FAST.store(true, Ordering::Release);
    if PAST_47_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    let missed_46 = !g.past_46;
    g.past_46 = true;
    g.past_47 = true;
    drop(g);
    if missed_46 {
        LIGHT_WAKE_B.notify_all();
        LIGHT_WAKE_C.notify_all();
    }
}

fn light_signal_part_a_done() {
    PAST_46_FAST.store(true, Ordering::Release);
    PAST_47_FAST.store(true, Ordering::Release);
    if PART_A_DONE_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    g.past_46 = true;
    g.past_47 = true;
    g.a_done = true;
    drop(g);
    LIGHT_WAKE_B.notify_all();
    LIGHT_WAKE_C.notify_all();
}

fn light_signal_part_b_done() {
    if PART_B_DONE_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    g.b_done = true;
}

fn light_claim_part_a1() {
    if PART_A1_DONE_FAST.load(Ordering::Acquire) {
        return;
    }
    LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner()).a1_claimed = true;
}

fn light_signal_part_a1_done() {
    if PART_A1_DONE_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    g.a1_done = true;
    drop(g);
    LIGHT_WAKE_C.notify_all();
}

fn light_wait_past_46() {
    if PAST_46_FAST.load(Ordering::Acquire) {
        return;
    }
    let my_epoch = TLS_LIGHT_EPOCH.with(Cell::get);
    let start = Instant::now();
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    while g.epoch == my_epoch && !g.past_46 {
        g = LIGHT_WAKE_B.wait(g).unwrap_or_else(|e| e.into_inner());
    }
    drop(g);
    let us = u32::try_from(start.elapsed().as_micros()).unwrap_or(u32::MAX);
    TLS_B_BLOCKED_US.with(|w| w.set(w.get().saturating_add(us)));
}

/// Holds Part C until Part A/A2 passes `PAST_46` and (in 4-way mode) Part A1 has
/// left the title after unlocking the render targets. If Part A1 was claimed by a
/// worker, waits without cap (A1 always signals on exit); if unclaimed, bounds
/// the wait by `a1_cap` so an unscheduled A1 never causes a hang.
fn light_wait_part_c_for(a1_cap: Duration) -> bool {
    if PAST_46_FAST.load(Ordering::Acquire) && PART_A1_DONE_FAST.load(Ordering::Acquire) {
        return true;
    }
    let start = Instant::now();
    let my_epoch = TLS_LIGHT_EPOCH.with(Cell::get);
    let mut a1_deadline = None;
    let mut timed_out = false;
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    while g.epoch == my_epoch {
        if !g.past_46 {
            g = LIGHT_WAKE_C.wait(g).unwrap_or_else(|e| e.into_inner());
        } else if g.a1_done {
            break;
        } else if g.a1_claimed {
            g = LIGHT_WAKE_C.wait(g).unwrap_or_else(|e| e.into_inner());
        } else {
            let now = Instant::now();
            let deadline = *a1_deadline.get_or_insert(now + a1_cap);
            if now >= deadline {
                timed_out = true;
                break;
            }
            g = LIGHT_WAKE_C.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
    drop(g);
    if timed_out {
        let n = A1_WAIT_TIMEOUTS.fetch_add(1, Ordering::Relaxed) + 1;
        if n == 1 || (n >= 64 && n.is_power_of_two()) {
            tracing::warn!(
                "lighting split: Part C continued after {} ms with Part A1 unclaimed (timeouts={n})",
                a1_cap.as_millis(),
            );
        }
    }
    let us = u32::try_from(start.elapsed().as_micros()).unwrap_or(u32::MAX);
    TLS_C_BLOCKED_US.with(|w| w.set(w.get().saturating_add(us)));
    !timed_out
}

fn light_wait_at_4e(role: u8) {
    if role != 2 || PART_A_DONE_FAST.load(Ordering::Acquire) {
        return;
    }
    let start = Instant::now();
    let my_epoch = TLS_LIGHT_EPOCH.with(Cell::get);
    let mut g = LIGHT_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    while g.epoch == my_epoch && !g.a_done {
        g = LIGHT_WAKE_B.wait(g).unwrap_or_else(|e| e.into_inner());
    }
    drop(g);
    let us = u32::try_from(start.elapsed().as_micros()).unwrap_or(u32::MAX);
    TLS_B_BLOCKED_US.with(|w| w.set(w.get().saturating_add(us)));
}

fn p11_sync_reset(already_ready: bool) {
    let mut g = P11_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.0 = g.0.wrapping_add(1);
    g.1 = already_ready;
    P11_EPOCH.store(g.0, Ordering::Release);
    P11_READY_FAST.store(already_ready, Ordering::Release);
    drop(g);
    P11_SYNC.1.notify_all();
}

fn p11_signal_ready() {
    if P11_READY_FAST.swap(true, Ordering::AcqRel) {
        return;
    }
    let mut g = P11_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    g.1 = true;
    drop(g);
    P11_SYNC.1.notify_all();
}

fn p11_wait_ready() {
    if P11_READY_FAST.load(Ordering::Acquire) {
        return;
    }
    let my_epoch = P11_EPOCH.load(Ordering::Acquire);
    let mut g = P11_SYNC.0.lock().unwrap_or_else(|e| e.into_inner());
    while g.0 == my_epoch && !g.1 {
        g = P11_SYNC.1.wait(g).unwrap_or_else(|e| e.into_inner());
    }
}

// ============================================================================
// Split Entry Points, Injection & Safe Free
// ============================================================================

static PART_A2_CALLS: AtomicU64 = AtomicU64::new(0);
static PART_B_CALLS: AtomicU64 = AtomicU64::new(0);
static PART_C_CALLS: AtomicU64 = AtomicU64::new(0);
static P11_B_CALLS: AtomicU64 = AtomicU64::new(0);

#[inline(never)]
extern "system" fn lighting_part_a2_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_A2_CALLS.fetch_add(1, Ordering::Relaxed);
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: byte-verified lighting body entry.
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(base + 0x015B_4AB0) };
    body(this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn lighting_part_b_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_B_CALLS.fetch_add(1, Ordering::Relaxed);
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: byte-verified lighting body entry.
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(base + 0x015B_4AB0) };
    body(this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn lighting_part_c_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    PART_C_CALLS.fetch_add(1, Ordering::Relaxed);
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: byte-verified lighting body entry.
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(base + 0x015B_4AB0) };
    body(this_ptr, arg_u32)
}

#[inline(never)]
extern "system" fn p11_part_b_entry(this_ptr: usize, arg_u32: u32) -> u64 {
    P11_B_CALLS.fetch_add(1, Ordering::Relaxed);
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: byte-verified P11 body entry.
    let body: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(base + 0x0125_8AE0) };
    body(this_ptr, arg_u32)
}

extern "system" fn safe_free_phase(mgr: usize, phase: usize) -> u64 {
    if phase == PART_A2_PHASE.addr()
        || phase == PART_B_PHASE.addr()
        || phase == PART_C_PHASE.addr()
        || phase == P11_B_PHASE.addr()
    {
        let tls = super::thread_block();
        if tls != 0 {
            // SAFETY: matches byte-verified `0x4ea5b43: mov qword ptr [rax + 0x10e8], 0`.
            unsafe { *((tls + 0x10E8) as *mut usize) = 0 };
        }
        return 0;
    }
    // SAFETY: original trampoline stored by `darner_loader::detour`.
    let orig: extern "system" fn(usize, usize) -> u64 = unsafe { std::mem::transmute(ORIG_FREE_PHASE.load(Ordering::Acquire)) };
    orig(mgr, phase)
}

fn inject_lighting_split(list: usize, base: usize) {
    if list == 0 {
        return;
    }
    let want_3way = SPLIT_3WAY_INSTALLED.load(Ordering::Acquire);
    let want_4way = want_3way && SPLIT_4WAY_INSTALLED.load(Ordering::Acquire);
    let add_n = if want_4way { 3usize } else if want_3way { 2usize } else { 1usize };
    // SAFETY: called on the single Render thread at entry of `run_phases(list)`.
    unsafe {
        let entries = (list + 0x50) as *mut usize;
        let write_ptr = (list + 0x450) as *mut u32;
        let read_idx = *((list + 0x454) as *const u32) as usize;
        let count_ptr = (list + 0x458) as *mut u32;
        let write_idx = write_ptr.read() as usize;
        let count = count_ptr.read() as usize;

        if count < 4 || count + add_n > 121 || (read_idx + count) % 128 != write_idx % 128 {
            return;
        }
        let flags = *((list + 0x530) as *const usize);
        if flags == 0 || *((flags + 4) as *const u32) == 0x8000_0000 {
            return;
        }

        let target_fn = base + 0x015B_4AA0;
        let part_a2_addr = PART_A2_PHASE.addr();
        let part_b_addr = PART_B_PHASE.addr();
        let part_c_addr = PART_C_PHASE.addr();
        let mut found_j = None;
        for j in 0..count {
            let slot = (read_idx + 1 + j) % 128;
            let phase = entries.add(slot).read();
            if phase == 0 || phase == part_a2_addr || phase == part_b_addr || phase == part_c_addr {
                continue;
            }
            let dep_sem = (phase as *const usize).read();
            let fn_ptr = ((phase + 0x08) as *const usize).read();
            let phase_id = ((phase + 0x1C) as *const u32).read();
            if dep_sem == 0 && fn_ptr == target_fn && phase_id == 1 {
                found_j = Some(j);
                break;
            }
        }
        let Some(lj) = found_j else { return };

        let mask = LIGHT_PART_A
            | LIGHT_PART_B
            | if want_3way { LIGHT_PART_C } else { 0 }
            | if want_4way { LIGHT_PART_A2 } else { 0 };
        if !claim_split_set(&LIGHT_IN_FLIGHT, mask) {
            note_undrained("lighting", &LIGHT_UNDRAINED_SKIPS, &LIGHT_IN_FLIGHT);
            return;
        }

        let src_phase = entries.add((read_idx + 1 + lj) % 128).read();
        let src_this = ((src_phase + 0x10) as *const usize).read();
        let src_arg = ((src_phase + 0x18) as *const u32).read();

        LIGHT_TIER.store(if want_4way { 4 } else if want_3way { 3 } else { 2 }, Ordering::Relaxed);
        light_sync_reset(want_4way);
        LIGHT_SRC_PHASE.store(src_phase, Ordering::Release);

        if want_4way {
            PART_A2_PHASE.write(lighting_part_a2_entry as *const () as usize, src_this, src_arg, 1);
        }
        PART_B_PHASE.write(lighting_part_b_entry as *const () as usize, src_this, src_arg, 1);
        if want_3way {
            PART_C_PHASE.write(lighting_part_c_entry as *const () as usize, src_this, src_arg, 1);
        }

        for j in (lj + 1..count).rev() {
            let from = (read_idx + 1 + j) % 128;
            let to = (read_idx + 1 + j + add_n) % 128;
            entries.add(to).write(entries.add(from).read());
        }
        if want_4way {
            entries.add((read_idx + 1 + lj + 1) % 128).write(part_a2_addr);
            entries.add((read_idx + 1 + lj + 2) % 128).write(part_b_addr);
            entries.add((read_idx + 1 + lj + 3) % 128).write(part_c_addr);
        } else {
            entries.add((read_idx + 1 + lj + 1) % 128).write(part_b_addr);
            if want_3way {
                entries.add((read_idx + 1 + lj + 2) % 128).write(part_c_addr);
            }
        }
        write_ptr.write(((write_idx + add_n) % 128) as u32);
        count_ptr.write((count + add_n) as u32);
    }
}

fn inject_p11_split(list: usize, base: usize) {
    if list == 0 {
        return;
    }
    // SAFETY: called on the single Render thread at entry of `run_phases(list)`.
    unsafe {
        let entries = (list + 0x50) as *mut usize;
        let write_ptr = (list + 0x450) as *mut u32;
        let read_idx = *((list + 0x454) as *const u32) as usize;
        let count_ptr = (list + 0x458) as *mut u32;
        let write_idx = write_ptr.read() as usize;
        let count = count_ptr.read() as usize;

        if count < 4 || count + 1 > 121 || (read_idx + count) % 128 != write_idx % 128 {
            return;
        }
        let flags = *((list + 0x530) as *const usize);
        if flags == 0 || *((flags + 0x0B * 4) as *const u32) == 0x8000_0000 {
            return;
        }

        let target_fn = base + 0x0125_8AD0;
        let p11_b_addr = P11_B_PHASE.addr();
        let mut found_j = None;
        for j in 0..count {
            let slot = (read_idx + 1 + j) % 128;
            let phase = entries.add(slot).read();
            if phase == 0 || phase == p11_b_addr {
                continue;
            }
            let fn_ptr = ((phase + 0x08) as *const usize).read();
            let phase_id = ((phase + 0x1C) as *const u32).read();
            if fn_ptr == target_fn && phase_id == 0x0B {
                found_j = Some(j);
                break;
            }
        }
        let Some(pj) = found_j else { return };

        if !claim_split_set(&P11_IN_FLIGHT, P11_PART_A | P11_PART_B) {
            note_undrained("phase=11", &P11_UNDRAINED_SKIPS, &P11_IN_FLIGHT);
            return;
        }

        let src_phase = entries.add((read_idx + 1 + pj) % 128).read();
        let src_dep_sem = (src_phase as *const usize).read();
        let src_this = ((src_phase + 0x10) as *const usize).read();
        let src_arg = ((src_phase + 0x18) as *const u32).read();
        let already_ready = if src_dep_sem == 0 {
            true
        } else {
            (*(src_dep_sem as *const AtomicI32)).load(Ordering::Acquire) < 0
        };

        p11_sync_reset(already_ready);
        P11_SRC_PHASE.store(src_phase, Ordering::Release);
        P11_B_PHASE.write(p11_part_b_entry as *const () as usize, src_this, src_arg, 0x0B);

        for j in (pj + 1..count).rev() {
            let from = (read_idx + 1 + j) % 128;
            let to = (read_idx + 1 + j + 1) % 128;
            entries.add(to).write(entries.add(from).read());
        }
        entries.add((read_idx + 1 + pj + 1) % 128).write(p11_b_addr);
        write_ptr.write(((write_idx + 1) % 128) as u32);
        count_ptr.write((count + 1) as u32);
    }
}

// ============================================================================
// Lighting & Phase 11 Inline Redirect Helpers
// ============================================================================

#[inline]
unsafe fn bind_static_cbv(base: usize, gctx: usize, id_rva: usize, cbv_rva: usize) {
    const MAX_GLOBAL_CBV_SLOTS: usize = (0x70C0 - 0x5540) / 8;
    // SAFETY: verified retail 1.0.2.1 gctx layout and global var table.
    unsafe {
        let id = *((base + id_rva) as *const u16) as u32;
        let slot = (id >> 2) as usize;
        if id == 0 || slot >= MAX_GLOBAL_CBV_SLOTS {
            return;
        }
        let cbv = (base + cbv_rva) as u64;
        let cell = (gctx + 0x5540 + slot * 8) as *mut u64;
        if cell.read() != cbv {
            cell.write(cbv);
            let dirty = (gctx + 0x20) as *mut u64;
            dirty.write(dirty.read() | (0x1000u64 << (id & 3)));
            let notify: extern "system" fn(usize, u32, u32) = std::mem::transmute(base + 0x04DA_8E20);
            notify(gctx, id, 0);
            *((gctx + 0x70C0 + slot * 2) as *mut u16) = 0;
        }
    }
}

const LIGHT_VIEWPORT_SIZE: usize = 0x730;
#[repr(align(64))]
struct LightViewport(UnsafeCell<[u8; LIGHT_VIEWPORT_SIZE]>);
// SAFETY: one worker per role; `LIGHT_IN_FLIGHT` guarantees exclusive lifetime.
unsafe impl Sync for LightViewport {}
static LIGHT_VIEWPORTS: [LightViewport; 4] = [const { LightViewport(UnsafeCell::new([0; LIGHT_VIEWPORT_SIZE])) }; 4];

extern "C" fn on_light_vp(original: usize) -> usize {
    let role = TLS_LIGHT_ROLE.with(Cell::get);
    if original == 0 || !(1..=4).contains(&role) {
        return 0;
    }
    let dst = LIGHT_VIEWPORTS[usize::from(role - 1)].0.get().cast::<u8>();
    // SAFETY: read-only source viewport copied to role-owned aligned slot.
    unsafe { std::ptr::copy_nonoverlapping(original as *const u8, dst, LIGHT_VIEWPORT_SIZE) };
    dst as usize
}

#[inline]
unsafe fn read_light_a2_dil(ptr_slot: *const usize) -> usize {
    // SAFETY: caller passes verified `0x08fd_c570` pointer cell (or test fixture).
    unsafe {
        let p = ptr_slot.read();
        if p == 0 {
            return 0;
        }
        let has_248 = *((p + 0x248) as *const u64) != 0;
        let has_8 = *((p + 0x008) as *const u32) != 0;
        usize::from(has_248 && has_8)
    }
}

#[inline]
unsafe fn clear_p11_rt_active_flag(gctx: usize) {
    if gctx == 0 {
        return;
    }
    // SAFETY: caller passes live worker `gctx` (or test fixture >= 0x1237d).
    unsafe {
        let flag = (gctx + 0x1237C) as *mut u8;
        if flag.read() == 1 {
            flag.write(0);
        }
    }
}

extern "C" fn on_light_at_3f(this_ptr: usize, out_rdi: *mut usize) -> usize {
    let role = TLS_LIGHT_ROLE.with(Cell::get);
    if role != 2 && role != 3 && role != 4 {
        return 0;
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: called on Part A2/B/C worker after Prolog initialized TLS and `gctx`.
    unsafe {
        let tls = super::thread_block();
        let gctx = *((tls + 0x12A8) as *const usize);
        *((tls + 0x973) as *mut u8) = 1;
        *((tls + 0x974) as *mut u32) = 0;
        if role != 4 {
            *((tls + 0x9A0) as *mut u32) = 0;
            *((tls + 0x9A4) as *mut u8) = 1;
            *((tls + 0x9A5) as *mut u8) = 0;
        }
        let bind_gbuffers: extern "system" fn(usize) = std::mem::transmute(base + 0x050D_0D10);
        if gctx != 0 {
            bind_gbuffers(gctx);
            bind_static_cbv(base, gctx, 0x0876_A790, 0x0876_A750);
            bind_static_cbv(base, gctx, 0x0876_F2E0, 0x0876_F2A0);
        }
        if role != 4 {
            let bind_depth_srv: extern "system" fn() = std::mem::transmute(base + 0x050C_CB70);
            let bind_cbv_1: extern "system" fn() = std::mem::transmute(base + 0x001D_9C50);
            let bind_cbv_2: extern "system" fn() = std::mem::transmute(base + 0x001D_9CF0);
            let bind_gi_cbv: extern "system" fn() = std::mem::transmute(base + 0x0357_4440);
            bind_depth_srv();
            bind_cbv_1();
            bind_cbv_2();
            bind_gi_cbv();
        }
        let target_rdi = if role == 4 { read_light_a2_dil((base + 0x08FD_C570) as *const usize) } else { this_ptr };
        out_rdi.write(target_rdi);
    }
    match role {
        4 => base + 0x015B_5120,
        3 => base + 0x015B_63AB,
        _ => base + 0x015B_5C3C,
    }
}

extern "C" fn on_light_at_5120() -> usize {
    if TLS_LIGHT_TIER.with(Cell::get) != 4 {
        return 0;
    }
    if TLS_LIGHT_ROLE.with(Cell::get) == 1 {
        return BASE.load(Ordering::Relaxed) + 0x015B_6D84;
    }
    0
}

extern "C" fn on_light_at_49() -> usize {
    let role = TLS_LIGHT_ROLE.with(Cell::get);
    if role != 1 && role != 4 {
        return 0;
    }
    light_signal_part_a_done();
    BASE.load(Ordering::Relaxed) + 0x015B_6D84
}

type TrackScene = extern "system" fn(usize, u8, usize, *const u8, u16);

unsafe fn p11_track_scene_uav(gctx: usize, view: usize, limit: u16, track: TrackScene) {
    if view == 0 {
        return;
    }
    // SAFETY: view, texture, and context layouts verified by `P11_TARGET_CHECKS`.
    unsafe {
        let tex = *((view + 8) as *const usize);
        if tex == 0 || (*((tex + 0x12) as *const u16)).wrapping_sub(1) >= limit {
            return;
        }
        let mut range = 0u64;
        let bytes = (&raw mut range).cast::<u8>();
        std::ptr::copy_nonoverlapping((view + 0x12) as *const u8, bytes, 6);
        *((gctx + 0x121A4) as *mut u8) = 1;
        track(gctx, 1, tex, bytes, 0x105);
    }
}

extern "C" fn on_p11_at_58(this_ptr: usize) -> usize {
    if TLS_P11_ROLE.with(Cell::get) != 2 {
        return 0;
    }
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: called on P11 Part B worker after Prolog initialized TLS and `gctx`.
    unsafe {
        let tls = super::thread_block();
        let gctx = *((tls + 0x12A8) as *const usize);
        let worker_idx = *((tls + 0x1294) as *const u8) as usize;
        let vp_ptr = this_ptr + 0x7C0 + worker_idx * 0x730;
        let set_vp: extern "system" fn(usize) = std::mem::transmute(base + 0x0500_3EE0);
        let bind_g0: extern "system" fn(u32) = std::mem::transmute(base + 0x050C_C3C0);
        let bind_gbuffers: extern "system" fn(usize) = std::mem::transmute(base + 0x050D_0D10);
        let bind_depth_srv: extern "system" fn() = std::mem::transmute(base + 0x050C_CB70);
        let bind_cbv_1: extern "system" fn() = std::mem::transmute(base + 0x001D_9C50);
        let bind_cbv_2: extern "system" fn() = std::mem::transmute(base + 0x001D_9CF0);
        let bind_gi_cbv: extern "system" fn() = std::mem::transmute(base + 0x0357_4440);
        if gctx != 0 {
            bind_gbuffers(gctx);
            bind_static_cbv(base, gctx, 0x0876_A790, 0x0876_A750);
            bind_static_cbv(base, gctx, 0x0876_F2E0, 0x0876_F2A0);
        }
        set_vp(vp_ptr);
        bind_g0(0);
        bind_depth_srv();
        bind_cbv_1();
        bind_cbv_2();
        bind_gi_cbv();
        if gctx != 0 {
            let scene_uav: extern "system" fn() -> usize = std::mem::transmute(base + 0x0542_5710);
            let track: TrackScene = std::mem::transmute(base + 0x04DB_CE00);
            let limit = *((base + 0x0A94_3AB8) as *const u16);
            p11_track_scene_uav(gctx, scene_uav(), limit, track);
        }
    }
    base + 0x0125_90B2
}

extern "C" fn on_p11_at_6d() -> usize {
    if TLS_P11_ROLE.with(Cell::get) == 1 {
        // SAFETY: P11 Part A runs on a subrender worker with live TLS and `gctx`.
        unsafe {
            let tls = super::thread_block();
            let gctx = *((tls + 0x12A8) as *const usize);
            clear_p11_rt_active_flag(gctx);
        }
        return BASE.load(Ordering::Relaxed) + P11_CLEANUP;
    }
    0
}

extern "C" fn on_light_at_63b4() -> usize {
    if TLS_LIGHT_TIER.with(Cell::get) < 3 {
        return 0;
    }
    let role = TLS_LIGHT_ROLE.with(Cell::get);
    if role == 2 {
        light_signal_part_b_done();
        return BASE.load(Ordering::Relaxed) + 0x015B_6D84;
    }
    if role == 3 {
        let _ = light_wait_part_c_for(A1_WAIT_CAP);
    }
    0
}

// Mirror temporal filter weights handoff (A/A2 -> B across PAST_46).
const MIRROR_BYTES: usize = 48;
type UploadConstants = extern "system" fn(usize, u32, *const u8, usize) -> usize;
type NotifyConstants = extern "system" fn(usize, u32, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MirrorWeights {
    epoch: u64,
    id: u32,
    bytes: [u8; MIRROR_BYTES],
}

static MIRROR_WEIGHTS: Mutex<Option<MirrorWeights>> = Mutex::new(None);

impl MirrorWeights {
    fn capture(role: u8, epoch: u64, id: u32, data: &[u8]) -> Option<Self> {
        if !matches!(role, 1 | 4) || id == 0 || (id >> 2) >= (0x70C0 - 0x5540) / 8 {
            return None;
        }
        Some(Self { epoch, id, bytes: data.try_into().ok()? })
    }

    fn take_for(pending: &mut Option<Self>, epoch: u64) -> Option<Self> {
        pending.take().filter(|w| w.epoch == epoch)
    }

    /// # Safety
    /// `gctx` is B's active context and `upload`/`notify` match retail ABI.
    unsafe fn bind(&self, gctx: usize, upload: UploadConstants, notify: NotifyConstants) {
        let slot = (self.id >> 2) as usize;
        let data = upload(gctx, self.id, self.bytes.as_ptr(), MIRROR_BYTES);
        notify(gctx, self.id, data);
        // SAFETY: verified context layout.
        unsafe { ((gctx + 0x70C0 + slot * 2) as *mut u16).write(0) };
    }
}

extern "system" fn light_mirror_weights(ctx: usize, id: u32, src: *const u8, len: usize) -> usize {
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: verified upload wrapper.
    let upload: UploadConstants = unsafe { std::mem::transmute(base + MIRROR_UPLOAD.rva) };
    let role = TLS_LIGHT_ROLE.with(Cell::get);
    if role != 0 && len == MIRROR_BYTES && !src.is_null() {
        // SAFETY: caller initializes 48-byte stack block.
        let data = unsafe { std::slice::from_raw_parts(src, len) };
        if let Some(weights) = MirrorWeights::capture(role, TLS_LIGHT_EPOCH.with(Cell::get), id, data) {
            *MIRROR_WEIGHTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(weights);
        }
    }
    upload(ctx, id, src, len)
}

extern "system" fn light_at_47(ctx: usize, marker_id: u32) -> u64 {
    let role = TLS_LIGHT_ROLE.with(Cell::get);
    if role == 1 || role == 4 {
        light_signal_past_46();
    }
    // SAFETY: verified marker target.
    let f: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(DARNER_LIGHT_MARKER_TARGET.load(Ordering::Relaxed)) };
    f(ctx, marker_id)
}

extern "system" fn light_at_48(ctx: usize, marker_id: u32) -> u64 {
    let role = TLS_LIGHT_ROLE.with(Cell::get);
    if role == 1 || role == 4 {
        light_signal_past_47();
    }
    // SAFETY: verified marker target.
    let f: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(DARNER_LIGHT_MARKER_TARGET.load(Ordering::Relaxed)) };
    f(ctx, marker_id)
}

extern "system" fn light_at_49b(a: usize, b: usize, c: usize, d: usize) -> u64 {
    if TLS_LIGHT_ROLE.with(Cell::get) == 2 {
        light_wait_past_46();
        let epoch = TLS_LIGHT_EPOCH.with(Cell::get);
        let weights = MirrorWeights::take_for(&mut MIRROR_WEIGHTS.lock().unwrap_or_else(|e| e.into_inner()), epoch);
        if let Some(weights) = weights {
            let base = BASE.load(Ordering::Relaxed);
            // SAFETY: live TLS on B's worker inside mirror block.
            unsafe {
                let gctx = *((super::thread_block() + 0x12A8) as *const usize);
                if gctx != 0 {
                    let upload: UploadConstants = std::mem::transmute(base + MIRROR_UPLOAD.rva);
                    let notify: NotifyConstants = std::mem::transmute(base + MIRROR_NOTIFY.rva);
                    weights.bind(gctx, upload, notify);
                }
            }
        }
    }
    // SAFETY: verified 49b target.
    let f: extern "system" fn(usize, usize, usize, usize) -> u64 = unsafe { std::mem::transmute(BASE.load(Ordering::Relaxed) + 0x0329_8510) };
    f(a, b, c, d)
}

extern "system" fn light_at_62eb() -> u64 {
    if TLS_LIGHT_ROLE.with(Cell::get) == 2 {
        light_wait_past_46();
    }
    // SAFETY: verified reflection lighting target.
    let f: extern "system" fn() -> u64 = unsafe { std::mem::transmute(BASE.load(Ordering::Relaxed) + 0x0359_A320) };
    f()
}

extern "system" fn light_at_4e(ctx: usize, marker_id: u32) -> u64 {
    let role = TLS_LIGHT_ROLE.with(Cell::get);
    if role == 2 || role == 3 {
        light_wait_at_4e(role);
    }
    // SAFETY: verified marker target.
    let f: extern "system" fn(usize, u32) -> u64 = unsafe { std::mem::transmute(DARNER_LIGHT_MARKER_TARGET.load(Ordering::Relaxed)) };
    f(ctx, marker_id)
}

unsafe extern "C" {
    fn darner_light_vp();
    fn darner_light_at_3f();
    fn darner_light_at_5120();
    fn darner_light_at_49();
    fn darner_light_at_63b4();
    fn darner_p11_at_58();
    fn darner_p11_at_6d();
}

std::arch::global_asm!(
    "
    .globl darner_light_vp
darner_light_vp:
    push rcx
    sub rsp, 0x20
    call {on_vp}
    add rsp, 0x20
    pop rcx
    test rax, rax
    jz 1f
    mov rcx, rax
    mov [rsp + 0xa0], rax
1:
    jmp qword ptr [rip + {set_vp_target}]

    .globl darner_light_at_3f
darner_light_at_3f:
    push rcx
    push rdx
    push r8
    push r9
    sub rsp, 0x70
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    mov rcx, rbx
    mov [rsp + 0x60], rdi
    lea rdx, [rsp + 0x60]
    call {on_3f}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    mov r10, [rsp + 0x60]
    add rsp, 0x70
    pop r9
    pop r8
    pop rdx
    pop rcx
    test rax, rax
    jnz 1f
    call qword ptr [rip + {marker_target}]
    jmp qword ptr [rip + {resume_3f}]
1:
    mov rdi, r10
    jmp rax

    .globl darner_light_at_5120
darner_light_at_5120:
    push rcx
    push rdx
    push r8
    push r9
    sub rsp, 0x60
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    call {on_5120}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    add rsp, 0x60
    pop r9
    pop r8
    pop rdx
    pop rcx
    test rax, rax
    jnz 1f
    call qword ptr [rip + {target_5120}]
    jmp qword ptr [rip + {resume_5120}]
1:
    jmp rax

    .globl darner_light_at_49
darner_light_at_49:
    push rcx
    push rdx
    push r8
    push r9
    sub rsp, 0x60
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    call {on_49}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    add rsp, 0x60
    pop r9
    pop r8
    pop rdx
    pop rcx
    test rax, rax
    jnz 1f
    call qword ptr [rip + {marker_target}]
    jmp qword ptr [rip + {resume_49}]
1:
    jmp rax

    .globl darner_light_at_63b4
darner_light_at_63b4:
    push rcx
    push rdx
    push r8
    push r9
    sub rsp, 0x60
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    call {on_63b4}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    add rsp, 0x60
    pop r9
    pop r8
    pop rdx
    pop rcx
    test rax, rax
    jnz 1f
    call qword ptr [rip + {target_63b4}]
    jmp qword ptr [rip + {resume_63b4}]
1:
    jmp rax

    .globl darner_p11_at_58
darner_p11_at_58:
    push rcx
    push rdx
    push r8
    push r9
    sub rsp, 0x60
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    mov rcx, rdi
    call {on_p11_58}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    add rsp, 0x60
    pop r9
    pop r8
    pop rdx
    pop rcx
    test rax, rax
    jnz 1f
    call qword ptr [rip + {marker_target}]
    jmp qword ptr [rip + {resume_p11_58}]
1:
    jmp rax

    .globl darner_p11_at_6d
darner_p11_at_6d:
    push rcx
    push rdx
    push r8
    push r9
    sub rsp, 0x60
    movups [rsp + 0x20], xmm0
    movups [rsp + 0x30], xmm1
    movups [rsp + 0x40], xmm2
    movups [rsp + 0x50], xmm3
    call {on_p11_6d}
    movups xmm0, [rsp + 0x20]
    movups xmm1, [rsp + 0x30]
    movups xmm2, [rsp + 0x40]
    movups xmm3, [rsp + 0x50]
    add rsp, 0x60
    pop r9
    pop r8
    pop rdx
    pop rcx
    test rax, rax
    jnz 1f
    call qword ptr [rip + {marker_target}]
    jmp qword ptr [rip + {resume_p11_6d}]
1:
    jmp rax
    ",
    on_vp = sym on_light_vp,
    set_vp_target = sym DARNER_LIGHT_SET_VP_TARGET,
    on_3f = sym on_light_at_3f,
    on_5120 = sym on_light_at_5120,
    on_49 = sym on_light_at_49,
    on_63b4 = sym on_light_at_63b4,
    on_p11_58 = sym on_p11_at_58,
    on_p11_6d = sym on_p11_at_6d,
    marker_target = sym DARNER_LIGHT_MARKER_TARGET,
    target_5120 = sym DARNER_LIGHT_5120_TARGET,
    target_63b4 = sym DARNER_LIGHT_63B4_TARGET,
    resume_3f = sym DARNER_LIGHT_3F_RESUME,
    resume_5120 = sym DARNER_LIGHT_5120_RESUME,
    resume_49 = sym DARNER_LIGHT_49_RESUME,
    resume_63b4 = sym DARNER_LIGHT_63B4_RESUME,
    resume_p11_58 = sym DARNER_P11_58_RESUME,
    resume_p11_6d = sym DARNER_P11_6D_RESUME,
);

// ============================================================================
// Worker Task Execution Wrapper (`SITE_EXEC`)
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ExecKind {
    /// 0 = other, 1 = Part A/A1, 2 = Part B, 3 = Part C, 5 = Part A2
    light: u8,
    /// 0 = other, 1 = P11 Part A, 2 = P11 Part B
    p11: u8,
}

fn classify_exec_phase(phase: usize) -> ExecKind {
    let mut kind = ExecKind::default();
    if phase == PART_A2_PHASE.addr() {
        kind.light = 5;
    } else if phase == PART_B_PHASE.addr() {
        kind.light = 2;
    } else if phase == PART_C_PHASE.addr() {
        kind.light = 3;
    } else if phase == P11_B_PHASE.addr() {
        kind.p11 = 2;
    } else if take_split_source(&LIGHT_SRC_PHASE, phase) {
        kind.light = 1;
    } else if take_split_source(&P11_SRC_PHASE, phase) {
        kind.p11 = 1;
    }
    kind
}

fn split_part_bits(kind: ExecKind) -> (u32, u32) {
    let light = match kind.light {
        1 => LIGHT_PART_A,
        2 => LIGHT_PART_B,
        3 => LIGHT_PART_C,
        5 => LIGHT_PART_A2,
        _ => 0,
    };
    let p11 = match kind.p11 {
        1 => P11_PART_A,
        2 => P11_PART_B,
        _ => 0,
    };
    (light, p11)
}

extern "system" fn split_exec_task(task: usize, gctx: usize, async_ctx: usize) -> u64 {
    let base = BASE.load(Ordering::Relaxed);
    let kind = if task != 0 && base != 0 {
        // SAFETY: `task` is a live worker ring task whose first word is `RagePhase*`.
        let phase = unsafe { (task as *const usize).read() };
        if phase != 0 { classify_exec_phase(phase) } else { ExecKind::default() }
    } else {
        ExecKind::default()
    };
    let (light_part, p11_part) = split_part_bits(kind);
    let tier = if light_part != 0 { LIGHT_TIER.load(Ordering::Acquire) } else { 0 };
    let is_4way = tier == 4;

    if kind.light != 0 {
        let tls_role = match kind.light {
            1 => 1,
            2 => 2,
            3 => 3,
            5 => 4,
            _ => 0,
        };
        TLS_LIGHT_ROLE.with(|c| c.set(tls_role));
        TLS_LIGHT_TIER.with(|c| c.set(tier));
        TLS_LIGHT_EPOCH.with(|c| c.set(SPLIT_EPOCH.load(Ordering::Acquire)));
        if kind.light == 1 && is_4way {
            light_claim_part_a1();
        } else if kind.light == 2 {
            TLS_B_BLOCKED_US.with(|w| w.set(0));
        } else if kind.light == 3 {
            TLS_C_BLOCKED_US.with(|w| w.set(0));
        }
    } else if kind.p11 != 0 {
        if kind.p11 == 1 {
            p11_signal_ready();
        } else if kind.p11 == 2 {
            p11_wait_ready();
        }
        TLS_P11_ROLE.with(|c| c.set(kind.p11));
    }

    // SAFETY: `base + 0x43C_4370` is verified `subrender_exec_task`.
    let exec: extern "system" fn(usize, usize, usize) -> u64 = unsafe { std::mem::transmute(base + 0x43C_4370) };
    let res = exec(task, gctx, async_ctx);

    if kind.light != 0 {
        if (kind.light == 1 && !is_4way) || kind.light == 5 {
            light_signal_part_a_done();
        } else if kind.light == 2 {
            light_signal_part_b_done();
        }
        if kind.light == 1 && is_4way {
            light_signal_part_a1_done();
        }
        TLS_LIGHT_ROLE.with(|c| c.set(0));
        TLS_LIGHT_TIER.with(|c| c.set(0));
        if light_part != 0 {
            release_split_part(&LIGHT_IN_FLIGHT, light_part);
        }
    } else if kind.p11 != 0 {
        if kind.p11 == 1 {
            p11_signal_ready();
        }
        TLS_P11_ROLE.with(|c| c.set(0));
        if p11_part != 0 {
            release_split_part(&P11_IN_FLIGHT, p11_part);
        }
    }
    res
}

// ============================================================================
// Public Integration API for `threads.rs` and `order.rs`
// ============================================================================

/// Maps a queued `RagePhase` pointer to its virtual split kind slot (if any).
#[inline]
pub(super) fn virtual_kind(phase: usize) -> Option<usize> {
    if phase == 0 {
        return None;
    }
    if phase == PART_A2_PHASE.addr() {
        Some(KIND_LIGHT_A2)
    } else if phase == PART_B_PHASE.addr() {
        Some(KIND_LIGHT_B)
    } else if phase == PART_C_PHASE.addr() {
        Some(KIND_LIGHT_C)
    } else if phase == P11_B_PHASE.addr() {
        Some(KIND_P11_B)
    } else if is_split_source(&LIGHT_SRC_PHASE, phase) {
        Some(KIND_LIGHT_A1)
    } else if is_split_source(&P11_SRC_PHASE, phase) {
        Some(KIND_P11_A)
    } else {
        None
    }
}

pub(super) fn virtual_name(kind: usize) -> Option<&'static str> {
    match kind {
        KIND_LIGHT_A1 => Some(if is_4way() { "lighting A1" } else { "lighting A" }),
        KIND_LIGHT_A2 => Some("lighting A2"),
        KIND_LIGHT_B => Some("lighting B"),
        KIND_LIGHT_C => Some("lighting C"),
        KIND_P11_A => Some("scene, water A"),
        KIND_P11_B => Some("scene, water B"),
        _ => None,
    }
}

/// Initial seed duration (us) before the first recorded frame populates the average.
pub(super) fn seed_takes_us(kind: usize) -> u32 {
    match kind {
        KIND_LIGHT_A1 => 4_500,
        KIND_LIGHT_A2 => 6_000,
        KIND_LIGHT_B => 7_500,
        KIND_LIGHT_C => 5_500,
        KIND_P11_A => 4_800,
        KIND_P11_B => 5_200,
        _ => 0,
    }
}

/// Condvar sync wait (us) spent by the calling worker inside `kind` so [`super::order`]
/// averages pure work time rather than producer wait time.
#[inline]
pub(super) fn blocked_us_for_kind(kind: usize) -> u32 {
    match kind {
        KIND_LIGHT_B => TLS_B_BLOCKED_US.with(Cell::get),
        KIND_LIGHT_C => TLS_C_BLOCKED_US.with(Cell::get),
        _ => 0,
    }
}

#[inline]
pub(super) fn is_4way() -> bool {
    LIGHT_TIER.load(Ordering::Acquire) == 4
}

#[inline]
pub(super) fn p11_ready() -> bool {
    P11_READY_FAST.load(Ordering::Acquire)
}

#[inline]
pub(super) fn past_46_ready() -> bool {
    PAST_46_FAST.load(Ordering::Acquire)
}

#[inline]
pub(super) fn a1_done() -> bool {
    PART_A1_DONE_FAST.load(Ordering::Acquire)
}

/// Called from `threads::run_phases` before invoking the title's `frame_run_render_phases`.
pub(super) fn before_run_phases(list: usize) {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    if SPLIT_INSTALLED.load(Ordering::Acquire) {
        inject_lighting_split(list, base);
    }
    if P11_SPLIT_INSTALLED.load(Ordering::Acquire) {
        inject_p11_split(list, base);
    }
}

/// Called from `threads::run_phases` immediately after `frame_run_render_phases` returns.
pub(super) fn after_run_phases() {
    flush_deferred_wakes();
    flush_pending_wakes();
}

/// Whether the player turned the split on (F1, above "Path tracing", or `DARNER_PC_JOB_SPLIT=1`). Off unless asked for, and nothing here is placed without it.
pub(super) fn wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| {
        let on = |name: &str| std::env::var(name).ok().map(|v| v.trim() == "1");
        // (Path tracing needs whole phases.)
        let wanted = on("DARNER_PC_JOB_SPLIT") == Some(true) && !crate::render::vipt::holds() && std::env::var("DARNER_PC_JOB_ORDER").map_or(true, |v| v.trim() != "0");
        tracing::info!("subrender splits: {}", if wanted { "asked for" } else { "off" });
        wanted
    })
}

/// Whether a phase is split in this run: then, and only then, the jobs' order and priorities follow the split's rules.
pub(crate) fn active() -> bool {
    SPLIT_INSTALLED.load(Ordering::Acquire) || P11_SPLIT_INSTALLED.load(Ordering::Acquire)
}

/// Installs `DEFER_WAKE`, 4-way Lighting split, and 2-way Phase 11 split on retail `1.0.2.1`.
///
/// # Safety
/// `base` is the mapped retail image, `threads::recording_threads` has finished moving static
/// tables, and no title thread has started yet.
pub(super) unsafe fn install(base: usize, run_phases_rva: usize, run_phases_hooked: bool) {
    if !crate::title::BUILD.eq_ignore_ascii_case(RETAIL_1_0_2_1_BLAKE3) || run_phases_rva != RETAIL_RUN_PHASES_RVA {
        tracing::info!("subrender splits: skipped (not retail 1.0.2.1)");
        return;
    }

    BASE.store(base, Ordering::Release);
    DARNER_LIGHT_MARKER_TARGET.store(base + 0x0036_9A50, Ordering::Release);
    DARNER_LIGHT_SET_VP_TARGET.store(base + 0x0500_3EE0, Ordering::Release);
    DARNER_LIGHT_5120_TARGET.store(base + 0x050C_CB70, Ordering::Release);
    DARNER_LIGHT_63B4_TARGET.store(base + 0x052D_22E0, Ordering::Release);
    DARNER_LIGHT_3F_RESUME.store(base + SITE_LIGHT_3F.rva + 5, Ordering::Release);
    DARNER_LIGHT_5120_RESUME.store(base + SITE_LIGHT_5120.rva + 5, Ordering::Release);
    DARNER_LIGHT_49_RESUME.store(base + SITE_LIGHT_49.rva + 5, Ordering::Release);
    DARNER_LIGHT_63B4_RESUME.store(base + SITE_LIGHT_63B4.rva + 5, Ordering::Release);
    DARNER_P11_58_RESUME.store(base + SITE_P11_58.rva + 5, Ordering::Release);
    DARNER_P11_6D_RESUME.store(base + SITE_P11_6D.rva + 5, Ordering::Release);

    let call = SiteHook::Call;
    let jump = SiteHook::Jump;

    // SAFETY: image is mapped at `base` before title threads start; every tier verifies all bytes first.
    unsafe {
        // 1. Deferred worker wake after sentinel loop (`DEFER_WAKE`).
        let defer_ok = verify_byte_checks(base, &DEFER_WAKE_CHECKS)
            .and_then(|()| {
                install_sites(
                    base,
                    &[
                        (SITE_LOCK, call(defer_lock_and_wake as *const () as usize)),
                        (SITE_WAKE, call(defer_wake as *const () as usize)),
                        (SITE_WAVE_WAIT, call(wave_wait as *const () as usize)),
                    ],
                )
            });
        match defer_ok {
            Ok(()) => {
                DEFER_WAKE_READY.store(true, Ordering::Release);
                tracing::info!("subrender wake: deferred until wave sentinels are queued");
            }
            Err(e) => tracing::warn!("subrender wake: not deferred ({e})"),
        }

        // 2. Worker task exec wrapper (`SITE_EXEC`).
        let exec_ok = match install_sites(base, &[(SITE_EXEC, call(split_exec_task as *const () as usize))]) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("subrender splits: exec hook not placed, splits disabled: {e}");
                false
            }
        };

        let tls_ok = darner_loader::title_tls_index().is_some();
        let free_ok = if exec_ok && tls_ok && run_phases_hooked {
            match verify_byte_checks(base, &FREE_PHASE_CHECKS).and_then(|()| {
                darner_loader::detour(
                    base + FREE_PHASE_RVA,
                    &FREE_PHASE_ENTRY,
                    &[],
                    safe_free_phase as *const () as usize,
                    &ORIG_FREE_PHASE,
                )
                .map_err(|e| format!("{e}"))
            }) {
                Ok(()) => true,
                Err(e) => {
                    tracing::warn!("subrender splits: safe_free_phase unavailable, splits disabled: {e}");
                    false
                }
            }
        } else {
            false
        };

        // 3. Lighting split (2-way -> 3-way -> 4-way).
        if free_ok {
            let two_way = verify_byte_checks(base, &LIGHT_2WAY_TARGET_CHECKS)
                .and_then(|()| verify_tls_load_check(base, &LIGHT_49_TARGET_CHECK))
                .and_then(|()| {
                    install_sites(
                        base,
                        &[
                            (SITE_LIGHT_VP, call(darner_light_vp as *const () as usize)),
                            (SITE_LIGHT_3F, jump(darner_light_at_3f as *const () as usize)),
                            (SITE_MIRROR_WEIGHTS, call(light_mirror_weights as *const () as usize)),
                            (SITE_LIGHT_47, call(light_at_47 as *const () as usize)),
                            (SITE_LIGHT_49, jump(darner_light_at_49 as *const () as usize)),
                            (SITE_LIGHT_49B, call(light_at_49b as *const () as usize)),
                            (SITE_LIGHT_62EB, call(light_at_62eb as *const () as usize)),
                            (SITE_LIGHT_4E, call(light_at_4e as *const () as usize)),
                        ],
                    )
                });
            match two_way {
                Ok(()) => {
                    SPLIT_INSTALLED.store(true, Ordering::Release);
                    let three_way_ok = match verify_byte_checks(base, &LIGHT_3WAY_TARGET_CHECKS).and_then(|()| {
                        install_sites(
                            base,
                            &[
                                (SITE_LIGHT_48, call(light_at_48 as *const () as usize)),
                                (SITE_LIGHT_63B4, jump(darner_light_at_63b4 as *const () as usize)),
                            ],
                        )
                    }) {
                        Ok(()) => {
                            SPLIT_3WAY_INSTALLED.store(true, Ordering::Release);
                            true
                        }
                        Err(e) => {
                            tracing::warn!("lighting split: 3-way unavailable ({e}); using 2-way");
                            false
                        }
                    };
                    let four_way_ok = if three_way_ok {
                        match verify_byte_checks(base, &LIGHT_4WAY_TARGET_CHECKS)
                            .and_then(|()| install_sites(base, &[(SITE_LIGHT_5120, jump(darner_light_at_5120 as *const () as usize))]))
                        {
                            Ok(()) => {
                                SPLIT_4WAY_INSTALLED.store(true, Ordering::Release);
                                true
                            }
                            Err(e) => {
                                tracing::warn!("lighting split: 4-way unavailable ({e}); using 3-way");
                                false
                            }
                        }
                    } else {
                        false
                    };
                    tracing::info!(
                        "lighting split: installed (3-way={three_way_ok} 4-way={four_way_ok}: A1=0x3e..0x15b511b, A2=0x15b5120..0x48, B=0x49..0x4b, C=0x15b63ab..0x53)"
                    );
                }
                Err(e) => tracing::warn!("lighting split: not installed ({e})"),
            }

            // 4. Phase 11 (`scene, water`) 2-way split.
            let p11 = verify_byte_checks(base, &P11_TARGET_CHECKS).and_then(|()| {
                install_sites(
                    base,
                    &[
                        (SITE_P11_58, jump(darner_p11_at_58 as *const () as usize)),
                        (SITE_P11_6D, jump(darner_p11_at_6d as *const () as usize)),
                    ],
                )
            });
            match p11 {
                Ok(()) => {
                    P11_SPLIT_INSTALLED.store(true, Ordering::Release);
                    tracing::info!("phase=11 split: installed (Part A=0x58..0x6c, Part B=0x6d..0x6f)");
                }
                Err(e) => tracing::warn!("phase=11 split: not installed ({e})"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_set_reuse_is_skipped_while_any_part_is_in_flight() {
        let in_flight = AtomicU32::new(0);
        let mask = LIGHT_PART_A | LIGHT_PART_A2 | LIGHT_PART_B | LIGHT_PART_C;
        assert!(claim_split_set(&in_flight, mask));
        assert!(!claim_split_set(&in_flight, mask), "must reject overlapping frame");
        release_split_part(&in_flight, LIGHT_PART_A);
        release_split_part(&in_flight, LIGHT_PART_A2);
        release_split_part(&in_flight, LIGHT_PART_B);
        assert!(!claim_split_set(&in_flight, mask), "Part C still running");
        release_split_part(&in_flight, LIGHT_PART_C);
        assert!(claim_split_set(&in_flight, mask), "drained set can be reclaimed");
    }

    #[test]
    fn split_source_is_claimed_at_most_once_for_exact_instance() {
        let src = AtomicUsize::new(0xDEAD_0000);
        assert!(!take_split_source(&src, 0xDEAD_1000), "other instance stays unsplit");
        assert!(take_split_source(&src, 0xDEAD_0000), "exact source claimed once");
        assert!(!take_split_source(&src, 0xDEAD_0000), "second claim rejected");
    }

    #[test]
    fn defer_wake_guard_validates_ring_capacity_and_consistency() {
        assert!(may_defer_wake(8, 8, 56, 10, 66));
        assert!(may_defer_wake(5, 5, 123, 20, (20 + 123) % 128));
        assert!(!may_defer_wake(0, 0, 10, 0, 10), "zero wakes");
        assert!(!may_defer_wake(7, 8, 10, 0, 10), "pending != workers");
        assert!(!may_defer_wake(8, 8, 121, 0, 121), "no room for all sentinels");
        assert!(!may_defer_wake(8, 8, 10, 0, 11), "inconsistent ring indices");
    }

    #[test]
    fn part_c_waits_for_claimed_a1_and_times_out_unclaimed_a1() {
        let epoch = light_sync_reset(true);
        TLS_LIGHT_EPOCH.with(|e| e.set(epoch));
        light_signal_past_46();
        // Unclaimed A1 times out cleanly instead of hanging.
        assert!(!light_wait_part_c_for(Duration::from_millis(5)));

        // Claimed A1 blocks Part C until A1 signals exit.
        let epoch = light_sync_reset(true);
        light_claim_part_a1();
        light_signal_past_46();
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let done_bg = done.clone();
        let t = std::thread::spawn(move || {
            TLS_LIGHT_EPOCH.with(|e| e.set(epoch));
            let ok = light_wait_part_c_for(Duration::from_millis(5));
            done_bg.store(true, Ordering::Release);
            ok
        });
        std::thread::sleep(Duration::from_millis(20));
        assert!(!done.load(Ordering::Acquire), "Part C must wait for claimed A1 past cap");
        light_signal_part_a1_done();
        assert!(t.join().unwrap(), "Part C must wake once A1 signals exit");
    }

    #[test]
    fn mirror_weights_capture_and_take_once_per_epoch() {
        let data = [0xABu8; MIRROR_BYTES];
        assert!(MirrorWeights::capture(2, 7, 4, &data).is_none(), "Part B never captures");
        let w = MirrorWeights::capture(4, 7, 12, &data).expect("Part A2 captures");
        let mut slot = Some(w);
        assert!(MirrorWeights::take_for(&mut slot, 6).is_none(), "wrong epoch rejected");
        assert!(slot.is_none());
        let mut slot = Some(w);
        assert_eq!(MirrorWeights::take_for(&mut slot, 7), Some(w));
        assert!(MirrorWeights::take_for(&mut slot, 7).is_none(), "consumed once");
    }

    #[test]
    fn read_light_a2_dil_and_clear_p11_rt_active_flag_match_layout() {
        let mut obj = vec![0u8; 0x260];
        let ptr = obj.as_ptr() as usize;
        // SAFETY: valid test buffer >= 0x250 bytes.
        assert_eq!(unsafe { read_light_a2_dil(&ptr) }, 0);
        obj[0x008..0x00C].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(unsafe { read_light_a2_dil(&ptr) }, 0);
        obj[0x248..0x250].copy_from_slice(&1u64.to_le_bytes());
        assert_eq!(unsafe { read_light_a2_dil(&ptr) }, 1);

        let mut gctx = vec![0u8; 0x12380];
        gctx[0x1237C] = 1;
        // SAFETY: valid test buffer >= 0x1237d bytes.
        unsafe { clear_p11_rt_active_flag(gctx.as_ptr() as usize) };
        assert_eq!(gctx[0x1237C], 0);
    }

    #[test]
    fn virtual_kind_maps_static_phases_and_ignores_null() {
        assert_eq!(virtual_kind(0), None);
        assert_eq!(virtual_kind(PART_A2_PHASE.addr()), Some(KIND_LIGHT_A2));
        assert_eq!(virtual_kind(PART_B_PHASE.addr()), Some(KIND_LIGHT_B));
        assert_eq!(virtual_kind(PART_C_PHASE.addr()), Some(KIND_LIGHT_C));
        assert_eq!(virtual_kind(P11_B_PHASE.addr()), Some(KIND_P11_B));
    }
}
