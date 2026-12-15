//! Exact-build local Store integration. See docs/offline-store.md.
//! Scoped entry checks, native catalogue loading and local product actions.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{Result, bail};
use darner_game::hooks::Function;
use darner_hle::modules::offline_store as store;
use windows_sys::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const IMAGE: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const PROGRAM: u32 = 0x17ca1d94;
// Initial Store entry and the adjacent controller's availability check.
// Post-load checks have separate readiness guards; other native callers use
// their own availability results.
const STORE_SITES: [usize; 2] = [0x2c16fb, 0x2c196c];
// Store post-load/update checks use mode 0 and require an armed Store with
// complete native catalogue data.
const POST_LOAD_SITES: [usize; 3] = [0x29b4c9, 0x29b879, 0x29ba4d];
// This controller's mode-1 entry also requires the already loaded catalogue.
const NESTED_ENTRY_SITE: usize = 0x29b97a;
// The Store loading helper waits while this optional service-list query is
// pending, even after the local XML/SDK catalogue has finished. Its list is
// initialized to null and unused by this helper; rows come from our provider.
const LOADING_LIST_SITE: usize = 0x1a0514;
const LOADING_LIST: Function = Function {
    rva: 0x4c134f0,
    entry: &[0x56, 0x57, 0x48, 0x83, 0xec, 0x28],
    rip_relative: &[],
};
static LOADING_LIST_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
// Native screen release on Back, base cleanup and Store teardown.
const CATALOGUE_CLOSE: Function = Function {
    rva: 0x44ce460,
    entry: &[0x56, 0x48, 0x83, 0xec, 0x30],
    rip_relative: &[],
};
const CATALOGUE_CLOSE_SITES: [usize; 3] = [0xd9863, 0x25b4c4, 0x2c1f38];
static CATALOGUE_CLOSE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CATALOGUE_SCREEN: AtomicUsize = AtomicUsize::new(0);
const ENTRY: Function = Function {
    rva: 0x4c148f0,
    entry: &[0x56, 0x57, 0x48, 0x83, 0xec, 0x38],
    rip_relative: &[],
};
const LOAD: Function = Function {
    rva: 0x3ec2470,
    entry: &[0x56, 0x48, 0x83, 0xec, 0x20],
    rip_relative: &[],
};
const RESET: Function = Function {
    rva: 0x3ec2300,
    entry: &[0x56, 0x57, 0x48, 0x83, 0xec, 0x28],
    rip_relative: &[],
};
const ATTACH: Function = Function {
    rva: 0x3ec2900,
    entry: &[0x48, 0x89, 0x91, 0x10, 0x02, 0, 0],
    rip_relative: &[],
};
const PARSE: Function = Function {
    rva: 0x28d6f50,
    entry: &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54],
    rip_relative: &[],
};
const FINISH: Function = Function {
    rva: 0x28d6f10,
    entry: &[0x56, 0x48, 0x83, 0xec, 0x20],
    rip_relative: &[],
};
// Shared user readiness is kept intact. Redirect only these two Store calls;
// the replacement delegates to the original until a verified Store entry arms it.
const USER_READY: Function = Function {
    rva: 0x10a360,
    entry: &[0x53, 0x48, 0x83, 0xec, 0x20],
    rip_relative: &[],
};
const INIT_CALLS: [(usize, [u8; 5]); 2] = [
    (0x40eb43a, [0xe8, 0x21, 0xef, 0x01, 0xfc]), // manager creation
    (0x40eb526, [0xe8, 0x35, 0xee, 0x01, 0xfc]), // catalogue refresh
];
// Read-only content-provider boundary used under the Store native wrapper's
// existing lock. No service request, model ownership or global online flag changes.
const CONTENT_STATE: Function = Function {
    rva: 0x4c1c440,
    entry: &[0x56, 0x48, 0x83, 0xec, 0x20],
    rip_relative: &[],
};
const CONTENT_COUNT: Function = Function {
    rva: 0x4c1c410,
    ..CONTENT_STATE
};
const CONTENT_ROW: Function = Function {
    rva: 0x4c1bf00,
    entry: &[0x41, 0x56, 0x56, 0x57, 0x55, 0x53],
    rip_relative: &[],
};
const CONTENT_CONVERT: Function = Function {
    rva: 0x4c1bf80,
    ..CONTENT_ROW
};
// ID-based availability and execution use the same local registry as rows.
// Each prologue is a complete sequence of pushes, verified before any hook.
const CONTENT_ACTIONABLE: Function = Function {
    rva: 0x4c1c120,
    entry: &[0x41, 0x56, 0x56, 0x57, 0x53],
    rip_relative: &[],
};
const CONTENT_STATUS: Function = Function {
    rva: 0x4c1c4e0,
    entry: &[0x41, 0x57, 0x41, 0x56, 0x56],
    rip_relative: &[],
};
const CONTENT_NOTIFICATION: Function = Function {
    rva: 0x4c1c1f0,
    ..CONTENT_STATUS
};
// Verified by two X/View presses at script +0x34f7e. This is separate
// from +0x4c1c1f0, which receives automatic false/5000 and true/10000 events.
const CONTENT_VIEW: Function = Function {
    rva: 0x4c1c240,
    entry: &[0x56, 0x57, 0x53, 0x48, 0x81, 0xec, 0x90, 0, 0, 0],
    rip_relative: &[],
};
static CONTENT_VIEW_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CONTENT_ACTIONABLE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CONTENT_STATUS_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CONTENT_NOTIFICATION_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CONTENT_STATE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CONTENT_COUNT_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CONTENT_ROW_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static CONTENT_HEADER_VALIDATED: AtomicBool = AtomicBool::new(false);
static CONTENT_FAILED: AtomicBool = AtomicBool::new(false);
const CONTENT_ROOT: u32 = 0xf10e895c;
const CONTENT_GROUP: u32 = 0xe7c56e9c; // misc; script section object +8
const CONTENT_ROWS: u32 = store::PRODUCT_COUNT as u32 + 1; // one rowconfig plus product cards

// Selector 0 must be visible when SDK Begin invokes an inline completion.
// Completion owns the resulting state; SDK Begin failure sets selector -1.
const QUERY_BEGIN_RVA: usize = 0x3db9877;
const QUERY_BEGIN_BYTES: [u8; 21] = [
    0xe8, 0x34, 0x78, 0x82, 0x01, 0x85, 0xc0, 0x78, 0x79, 0xb0, 0x01, 0xc7, 0x86, 0xc4, 0x01, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00,
];
const QUERY_SDK_RVA: usize = 0x55e10b0;
const QUERY_ERROR_RVA: usize = 0x3db98f9;
const QUERY_ERROR_BYTES: [u8; 5] = [0x89, 0xc7, 0x48, 0x8b, 0x06];

fn query_begin_code(site: usize, sdk: usize, error: usize) -> Result<Vec<u8>> {
    // mov dword [rsi+0x1c4],0; call sdk; test eax,eax; js error; mov al,1.
    // Same 21-byte extent, success fallthrough and native error destination.
    let mut code = vec![0xc7, 0x86, 0xc4, 1, 0, 0, 0, 0, 0, 0, 0xe8];
    let call_end = site
        .checked_add(15)
        .ok_or_else(|| anyhow::anyhow!("query call overflow"))?;
    let relative = i32::try_from(sdk as i128 - call_end as i128)?;
    code.extend(relative.to_le_bytes());
    code.extend([0x85, 0xc0, 0x78]);
    let branch_end = site
        .checked_add(19)
        .ok_or_else(|| anyhow::anyhow!("query branch overflow"))?;
    let relative = i8::try_from(error as i128 - branch_end as i128)?;
    code.push(relative as u8);
    code.extend([0xb0, 1]);
    Ok(code)
}

fn query_error_code() -> Vec<u8> {
    // mov dword [rsi+0x1c4],-1; displaced mov edi,eax; mov rax,[rsi]; ret.
    // No host call, flag changes or argument-register clobber in this stub.
    let mut code = vec![0xc7, 0x86, 0xc4, 1, 0, 0, 0xff, 0xff, 0xff, 0xff];
    code.extend(QUERY_ERROR_BYTES);
    code.push(0xc3);
    code
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static ENTRY_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOAD_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LOAD_FAILED: AtomicBool = AtomicBool::new(false);

fn read<const N: usize>(address: usize) -> Option<[u8; N]> {
    address.checked_add(N)?;
    if address < 0x10000 {
        return None;
    }
    let mut bytes = [0u8; N];
    let mut got = 0;
    // SAFETY: ReadProcessMemory validates the source; bytes is our live output.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as _,
            bytes.as_mut_ptr().cast(),
            N,
            &mut got,
        )
    };
    (ok != 0 && got == N).then_some(bytes)
}

fn word(address: usize) -> Option<usize> {
    read::<8>(address).map(|bytes| u64::from_le_bytes(bytes) as usize)
}

fn dword(address: usize) -> Option<u32> {
    read::<4>(address).map(u32::from_le_bytes)
}

fn write(address: usize, bytes: &[u8]) -> bool {
    if address < 0x10000 || address.checked_add(bytes.len()).is_none() {
        return false;
    }
    let mut written = 0;
    // SAFETY: WriteProcessMemory checks the target; the source is our live slice.
    unsafe {
        WriteProcessMemory(
            GetCurrentProcess(),
            address as _,
            bytes.as_ptr().cast(),
            bytes.len(),
            &mut written,
        ) != 0
            && written == bytes.len()
    }
}

/// The exact interpreter keeps its VM pointer at native-context minus 0x50.
/// All reads are checked: an unrelated direct/native caller takes the original
/// path, including the original error UI, rather than dereferencing guessed data.
fn store_call(context: usize) -> Option<(usize, usize, u32)> {
    let ctx = read::<24>(context)?;
    if u32::from_le_bytes(ctx[16..20].try_into().ok()?) != 3
        || u32::from_le_bytes(ctx[20..24].try_into().ok()?) != 1
    {
        return None;
    }
    let output = u64::from_le_bytes(ctx[8..16].try_into().ok()?) as usize;
    let args = u64::from_le_bytes(ctx[..8].try_into().ok()?) as usize;
    let vm = word(context.checked_sub(0x50)?)?;
    let frame = word(vm.checked_add(0x48)?)?;
    let pc = word(frame)?;
    let program = word(frame.checked_add(8)?)?;
    if dword(program.checked_add(0x10)?)? != PROGRAM {
        return None;
    }
    let code = word(program.checked_add(0xe8)?)?;
    let offset = pc.checked_sub(code)?;
    let mode = dword(args.checked_add(16)?)?;
    let request = word(args.checked_add(8)?)?;
    if read::<16>(request).is_none() || read::<8>(output).is_none() {
        return None;
    }
    Some((output, offset, mode))
}

fn post_load_request(request: [u8; 16], offset: usize, mode: u32, local_header: bool) -> bool {
    // Populated requests describe either an unbound mixed-product section or
    // a single-product section. Those shapes require validated content, mode 0
    // and a supported post-load site. Initial entry requires an empty request.
    // Other counters and flags, including an aborted section, fail.
    let mut one_local_section = [0; 16];
    one_local_section[8] = 1;
    let mut populated_local_section = [0; 16];
    populated_local_section[0] = 1;
    request == [0; 16]
        || (local_header
            && mode == 0
            && POST_LOAD_SITES.contains(&offset)
            && (request == one_local_section || request == populated_local_section))
}

fn store_request(context: usize) -> Option<[u8; 16]> {
    let args = word(context)?;
    read::<16>(word(args.checked_add(8)?)?)
}

fn store_entry(context: usize) -> Option<(usize, usize)> {
    store_entry_with_content(
        context,
        CONTENT_HEADER_VALIDATED.load(Ordering::Acquire) && !CONTENT_FAILED.load(Ordering::Acquire),
    )
}

fn store_entry_with_content(context: usize, local_header: bool) -> Option<(usize, usize)> {
    let (output, offset, mode) = store_call(context)?;
    let request = store_request(context)?;
    if !post_load_request(request, offset, mode, local_header) {
        return None;
    }
    (((STORE_SITES.contains(&offset) || offset == NESTED_ENTRY_SITE) && mode == 1)
        || (POST_LOAD_SITES.contains(&offset) && mode == 0))
        .then_some((output, offset))
}

/// Complete only the phase-2 Store query when the catalogue guard succeeds. Do not overwrite a native list or allocate one:
/// the helper supplies a null local and never consumes that optional list.
fn loading_completion(context: usize, ready: bool) -> Option<usize> {
    if !ready {
        return None;
    }
    let ctx = read::<24>(context)?;
    if u32::from_le_bytes(ctx[16..20].try_into().ok()?) != 1
        || u32::from_le_bytes(ctx[20..24].try_into().ok()?) != 1
    {
        return None;
    }
    let args = u64::from_le_bytes(ctx[..8].try_into().ok()?) as usize;
    let output = u64::from_le_bytes(ctx[8..16].try_into().ok()?) as usize;
    let list = word(args)?;
    if list == output || word(list)? != 0 || read::<8>(output).is_none() {
        return None;
    }
    let vm = word(context.checked_sub(0x50)?)?;
    let frame = word(vm.checked_add(0x48)?)?;
    let program = word(frame.checked_add(8)?)?;
    if dword(program.checked_add(0x10)?)? != PROGRAM
        || word(frame)?.checked_sub(word(program.checked_add(0xe8)?)?)? != LOADING_LIST_SITE
    {
        return None;
    }
    let receiver = word(word(frame.checked_add(0x10)?)?)?;
    if dword(receiver.checked_add(8)?)? != 2
        || read::<1>(receiver.checked_add(0x10)?)? != [1]
        || dword(receiver.checked_add(0x14)?)? != CONTENT_ROOT
    {
        return None;
    }
    Some(output)
}

fn complete_loading(context: usize, ready: bool) -> bool {
    // Native status 3 is complete, including an empty optional service list.
    // Leave the caller's null list and the title's timeout/settings untouched.
    loading_completion(context, ready).is_some_and(|output| write(output, &3u64.to_le_bytes()))
}

extern "system" fn loading_list(context: *mut c_void) {
    if complete_loading(context as usize, local_content(CONTENT_ROOT)) {
        return;
    }
    type Original = extern "system" fn(*mut c_void);
    // SAFETY: exact wrapper ABI and verified whole-instruction prologue.
    let original: Original =
        unsafe { std::mem::transmute(LOADING_LIST_ORIGINAL.load(Ordering::Acquire)) };
    original(context);
}

fn catalogue_state(screen: usize) -> Option<(bool, Option<usize>)> {
    let state = dword(screen.checked_add(0x1c)?)?;
    let active = read::<1>(screen.checked_add(0x80)?)?[0];
    let selected = dword(screen.checked_add(0x108)?)? as usize;
    if state > 4 || active > 1 {
        return None;
    }
    Some((
        state == 3 && active == 1,
        (selected < store::PRODUCT_COUNT).then_some(selected),
    ))
}

fn catalogue_target(context: usize, bound: usize) -> Option<usize> {
    let (_, site, mode) = store_call(context)?;
    let args = word(context)?;
    let screen = word(args.checked_add(8)?)?.checked_sub(0x1d0)?;
    if site == STORE_SITES[0] && mode == 1 {
        let vm = word(context.checked_sub(0x50)?)?;
        let frame = word(vm.checked_add(0x48)?)?;
        // Initial Store entry's receiver must own this exact request field.
        if word(word(frame.checked_add(0x10)?)?)? != screen {
            return None;
        }
        let state = dword(screen.checked_add(0x1c)?)?;
        let active = read::<1>(screen.checked_add(0x80)?)?;
        return (screen >= 0x10000 && state == 1 && active == [1]).then_some(screen);
    }
    (bound >= 0x10000 && screen == bound && mode == 0 && POST_LOAD_SITES.contains(&site))
        .then_some(screen)
}

fn catalogue_released(context: usize, bound: usize) -> bool {
    (|| -> Option<bool> {
        if bound < 0x10000 {
            return None;
        }
        let ctx = read::<24>(context)?;
        if u32::from_le_bytes(ctx[16..20].try_into().ok()?) != 1
            || u32::from_le_bytes(ctx[20..24].try_into().ok()?) != 0
        {
            return None;
        }
        if word(word(context)?)? != bound || read::<1>(bound.checked_add(0x80)?)? != [0] {
            return None;
        }
        let vm = word(context.checked_sub(0x50)?)?;
        let frame = word(vm.checked_add(0x48)?)?;
        let program = word(frame.checked_add(8)?)?;
        if dword(program.checked_add(0x10)?)? != PROGRAM {
            return None;
        }
        let site = word(frame)?.checked_sub(word(program.checked_add(0xe8)?)?)?;
        Some(CATALOGUE_CLOSE_SITES.contains(&site))
    })()
    .unwrap_or(false)
}

extern "system" fn catalogue_close(context: *mut c_void) {
    let bound = CATALOGUE_SCREEN.load(Ordering::Acquire);
    if catalogue_released(context as usize, bound)
        && CATALOGUE_SCREEN
            .compare_exchange(bound, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        store::catalogue_update(false, None);
    }
    type Original = extern "system" fn(*mut c_void);
    // SAFETY: the exact-image whole-instruction prologue and wrapper ABI are
    // checked before startup. Native reference release always runs unchanged.
    let original: Original =
        unsafe { std::mem::transmute(CATALOGUE_CLOSE_ORIGINAL.load(Ordering::Acquire)) };
    original(context);
}

fn verify_entry(base: usize, rva: usize, expected: &[u8]) -> Result<()> {
    let at = base
        .checked_add(rva)
        .ok_or_else(|| anyhow::anyhow!("Store hook address overflow"))?;
    let mut found = vec![0u8; expected.len()];
    let mut got = 0;
    // SAFETY: checked process read into our buffer.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            at as _,
            found.as_mut_ptr().cast(),
            found.len(),
            &mut got,
        )
    };
    if ok == 0 || got != found.len() || found != expected {
        bail!("offline Store: signature mismatch at title+{rva:#x}");
    }
    Ok(())
}

pub fn install(hash: &str, base: usize) -> Result<()> {
    if !store::requested() {
        return Ok(());
    }
    if hash != IMAGE {
        bail!("offline Store: unsupported title build; Store hooks were not installed");
    }
    // Check every entry before any mutation. Startup aborts on installation
    // failure; no title thread can observe partially installed Store hooks.
    for f in [
        LOADING_LIST,
        CATALOGUE_CLOSE,
        ENTRY,
        LOAD,
        RESET,
        ATTACH,
        PARSE,
        FINISH,
        USER_READY,
        CONTENT_STATE,
        CONTENT_COUNT,
        CONTENT_ROW,
        CONTENT_CONVERT,
        CONTENT_ACTIONABLE,
        CONTENT_STATUS,
        CONTENT_NOTIFICATION,
        CONTENT_VIEW,
    ] {
        verify_entry(base, f.rva, f.entry)?;
    }
    for (rva, bytes) in INIT_CALLS {
        verify_entry(base, rva, &bytes)?;
    }
    verify_entry(base, QUERY_BEGIN_RVA, &QUERY_BEGIN_BYTES)?;
    verify_entry(base, QUERY_ERROR_RVA, &QUERY_ERROR_BYTES)?;
    let query_code = query_begin_code(
        base + QUERY_BEGIN_RVA,
        base + QUERY_SDK_RVA,
        base + QUERY_ERROR_RVA,
    )?;
    BASE.store(base, Ordering::Release);
    // SAFETY: exact-image hash and whole-instruction prologues above were checked;
    // the mapped title has not started. Both replacement signatures are known.
    unsafe {
        darner_loader::detour(
            base + LOAD.rva,
            LOAD.entry,
            &[],
            load_xml as *const () as usize,
            &LOAD_ORIGINAL,
        )?;
        darner_loader::detour(
            base + ENTRY.rva,
            ENTRY.entry,
            &[],
            entry as *const () as usize,
            &ENTRY_ORIGINAL,
        )?;
        for (function, hook, original) in [
            (
                CATALOGUE_CLOSE,
                catalogue_close as *const () as usize,
                &CATALOGUE_CLOSE_ORIGINAL,
            ),
            (
                LOADING_LIST,
                loading_list as *const () as usize,
                &LOADING_LIST_ORIGINAL,
            ),
            (
                CONTENT_STATE,
                content_state as *const () as usize,
                &CONTENT_STATE_ORIGINAL,
            ),
            (
                CONTENT_COUNT,
                content_count as *const () as usize,
                &CONTENT_COUNT_ORIGINAL,
            ),
            (
                CONTENT_ROW,
                content_row as *const () as usize,
                &CONTENT_ROW_ORIGINAL,
            ),
            (
                CONTENT_ACTIONABLE,
                content_actionable as *const () as usize,
                &CONTENT_ACTIONABLE_ORIGINAL,
            ),
            (
                CONTENT_STATUS,
                content_status as *const () as usize,
                &CONTENT_STATUS_ORIGINAL,
            ),
            (
                CONTENT_NOTIFICATION,
                content_notification as *const () as usize,
                &CONTENT_NOTIFICATION_ORIGINAL,
            ),
            (
                CONTENT_VIEW,
                content_view as *const () as usize,
                &CONTENT_VIEW_ORIGINAL,
            ),
        ] {
            darner_loader::detour(base + function.rva, function.entry, &[], hook, original)?;
        }
        // Exact-image first-page task correction; the moved store and
        // both branch targets are verified. No query/async service is replaced.
        darner_loader::patch(base + QUERY_BEGIN_RVA, &QUERY_BEGIN_BYTES, &query_code)?;
        darner_loader::call_stub(
            base + QUERY_ERROR_RVA,
            &QUERY_ERROR_BYTES,
            &query_error_code(),
        )?;
        // Both original instructions are direct calls to USER_READY(bool).
        // These relays keep that ABI and leave the shared function unmodified.
        for ((rva, bytes), hook) in INIT_CALLS.into_iter().zip([
            creation_user_ready as *const () as usize,
            refresh_user_ready as *const () as usize,
        ]) {
            darner_loader::call_site(base + rva, &bytes, hook)?;
        }
    }
    store::installed();
    tracing::info!(products = store::PRODUCT_COUNT, "offline Store ready");
    Ok(())
}

fn initialization_ready(armed: bool, required: bool, original: impl FnOnce(bool) -> bool) -> bool {
    if armed && required {
        true
    } else {
        original(required)
    }
}

fn user_ready(required: bool) -> bool {
    initialization_ready(store::active(), required, |required| {
        type Original = extern "system" fn(bool) -> bool;
        // SAFETY: exact image and original entry checked before the two call
        // sites were redirected. USER_READY itself has never been patched.
        let original: Original =
            unsafe { std::mem::transmute(BASE.load(Ordering::Acquire) + USER_READY.rva) };
        original(required)
    })
}

extern "system" fn creation_user_ready(required: bool) -> bool {
    user_ready(required)
}

extern "system" fn refresh_user_ready(required: bool) -> bool {
    user_ready(required)
}

extern "system" fn entry(context: *mut c_void) {
    if let Some((output, offset)) = store_entry(context as usize)
        && (STORE_SITES.contains(&offset)
            || post_load_ready(BASE.load(Ordering::Acquire), store::active()))
        && write(output, &1u64.to_le_bytes())
    {
        store::arm();
        let bound = CATALOGUE_SCREEN.load(Ordering::Acquire);
        if let Some(screen) = catalogue_target(context as usize, bound) {
            // Bind on the initial entry; post-load updates must match it.
            // A concurrent close clears the binding and wins over late updates.
            if offset == STORE_SITES[0] {
                CATALOGUE_SCREEN.store(screen, Ordering::Release);
            }
            if CATALOGUE_SCREEN.load(Ordering::Acquire) == screen {
                let (visible, selected) = catalogue_state(screen).unwrap_or((false, None));
                store::catalogue_update(visible && local_content(CONTENT_ROOT), selected);
                if CATALOGUE_SCREEN.load(Ordering::Acquire) != screen {
                    store::catalogue_update(false, None);
                }
            }
        }
        return;
    }
    type Original = extern "system" fn(*mut c_void);
    // SAFETY: installed before any call, with the displaced original prologue.
    let original: Original = unsafe { std::mem::transmute(ENTRY_ORIGINAL.load(Ordering::Acquire)) };
    original(context);
}

/// Store readiness requires a complete catalogue and both associated queries.
/// Failed or incomplete loads cannot report success.
fn post_load_ready(base: usize, armed: bool) -> bool {
    if !armed {
        return false;
    }
    let Some(manager) = base.checked_add(0xaad5e10).and_then(word) else {
        return false;
    };
    if manager < 0x10000 || manager.checked_add(0x350).is_none() {
        return false;
    }
    if word(manager) != Some(base + 0x654cdc0)
        || read::<1>(manager + 0x2b8) != Some([0])
        || read::<1>(manager + 0x2b9).is_none_or(|v| v[0] & 7 != 3)
        || read::<1>(manager + 0x2e0) != Some([3])
        || read::<2>(manager + 0x2f8) != Some(1u16.to_le_bytes())
        || dword(manager + 0x348) != Some(4)
        || read::<1>(manager + 0x34c) != Some([1])
        || read::<2>(manager + 0x18) != Some(((store::PRODUCT_COUNT + 1) as u16).to_le_bytes())
        || read::<2>(manager + 0x308) != Some((store::PRODUCT_COUNT as u16).to_le_bytes())
    {
        return false;
    }
    let Some(items) = word(manager + 0x10) else {
        return false;
    };
    let ids: Option<[u32; store::PRODUCT_COUNT + 1]> = (0..store::PRODUCT_COUNT + 1)
        .map(|i| {
            word(items + i * 8)
                .and_then(|p| p.checked_add(8))
                .and_then(dword)
        })
        .collect::<Option<Vec<_>>>()
        .and_then(|v| v.try_into().ok());
    ids.is_some_and(|ids| catalogue_ids().iter().all(|id| ids.contains(id)))
}

fn expected_xml_owner(base: usize, owner: usize) -> bool {
    let Some(manager) = word(base + 0xaad5e10) else {
        return false;
    };
    manager.checked_add(8) == Some(owner) && word(owner + 0x48) == Some(base + 0x655d940)
}

fn identifier(text: &str) -> u32 {
    let mut hash = 0u32;
    for byte in text.bytes() {
        hash = hash.wrapping_add(byte.to_ascii_lowercase() as u32);
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash.wrapping_add(hash << 15)
}

fn catalogue_ids() -> [u32; store::PRODUCT_COUNT + 1] {
    std::array::from_fn(|i| {
        identifier(if i == 0 {
            "offline_addons"
        } else {
            store::products()[i - 1].logical_id
        })
    })
}

fn parsed_catalogue(
    consumed: i32,
    tokenizer: u32,
    state: u8,
    count: u16,
    ids: Option<[u32; store::PRODUCT_COUNT + 1]>,
) -> bool {
    consumed == store::xml().len() as i32
        && tokenizer == 0x15
        && state == 0
        && count as usize == store::PRODUCT_COUNT + 1
        && ids.is_some_and(|ids| catalogue_ids().iter().all(|id| ids.contains(id)))
}

fn partial_destructor(base: usize, vtable: usize, function: usize) -> bool {
    [(0x655d2a0, 0x3ec2000), (0x655d980, 0x3ec1e10)]
        .iter()
        .any(|&(table, delete)| vtable == base + table && function == base + delete)
}

/// Completed items belong to the owner's vector. A failed parse can also leave
/// one unfinished item outside it; release only a verified native item type.
fn release_partial(base: usize, parser: usize) -> bool {
    let Some(item) = word(parser + 0x218) else {
        return false;
    };
    if item == 0 {
        return true;
    }
    let Some(table) = word(item) else {
        return false;
    };
    let Some(function) = word(table) else {
        return false;
    };
    if !partial_destructor(base, table, function) || !write(parser + 0x218, &0usize.to_le_bytes()) {
        return false;
    }
    type Delete = extern "system" fn(*mut c_void, u32) -> *mut c_void;
    // SAFETY: exact image/owner plus verified product/category deleting
    // destructor. The unfinished item was never appended to the owner's vector.
    let delete: Delete = unsafe { std::mem::transmute(function) };
    delete(item as _, 1);
    true
}

extern "system" fn load_xml(owner: *mut c_void) {
    let base = BASE.load(Ordering::Acquire);
    let at = owner as usize;
    if !store::active() || !expected_xml_owner(base, at) {
        type Original = extern "system" fn(*mut c_void);
        // SAFETY: installed original, same ABI as this replacement.
        let original: Original =
            unsafe { std::mem::transmute(LOAD_ORIGINAL.load(Ordering::Acquire)) };
        return original(owner);
    }
    // Never retry an incompatible parser repeatedly, allocating partial records.
    if LOAD_FAILED.load(Ordering::Acquire) {
        write(at + 0x2b0, &[0]);
        return;
    }
    type Reset = extern "system" fn(*mut c_void);
    type Attach = extern "system" fn(*mut c_void, *mut c_void);
    type Parse = extern "system" fn(*mut c_void, *const u8, i32) -> i32;
    // SAFETY: exact-build entry checks in install; owner is the current native
    // Store's embedded XML object. All allocation and parsing stay title-owned.
    let (reset, attach, parse, finish): (Reset, Attach, Parse, Reset) = unsafe {
        (
            std::mem::transmute(base + RESET.rva),
            std::mem::transmute(base + ATTACH.rva),
            std::mem::transmute(base + PARSE.rva),
            std::mem::transmute(base + FINISH.rva),
        )
    };
    let flags = read::<1>(at + 0x2b1).map_or(0, |v| v[0]);
    if !write(at + 0x2b1, &[flags & !6]) {
        LOAD_FAILED.store(true, Ordering::Release);
        tracing::error!("offline Store: cannot clear catalogue completion flags");
        return;
    }
    reset(owner); // Same destructor/record reset the native loader calls.
    let parser = (at + 0x48) as *mut c_void;
    attach(parser, owner);
    let xml = store::xml();
    let consumed = parse(parser, xml.as_ptr(), xml.len() as i32);
    finish(parser); // Native end-of-input validation; not just a closed root.
    let tokenizer = dword(at + 0x48 + 8).unwrap_or(u32::MAX);
    let state = read::<1>(at + 0x48 + 0x208).map_or(255, |v| v[0]);
    let count = read::<2>(at + 0x10).map_or(0, u16::from_le_bytes);
    let ids = word(at + 8).and_then(|items| {
        if count as usize != store::PRODUCT_COUNT + 1 {
            return None;
        }
        (0..store::PRODUCT_COUNT + 1)
            .map(|i| dword(word(items + i * 8)?.checked_add(8)?))
            .collect::<Option<Vec<_>>>()
            .and_then(|v| v.try_into().ok())
    });
    let valid = parsed_catalogue(consumed, tokenizer, state, count, ids);
    let mut partial_released = true;
    if !valid {
        partial_released = release_partial(base, parser as usize);
        reset(owner);
    }
    // Mirrors the definition loader's completion flags, never a network status.
    let flags = read::<1>(at + 0x2b1).map_or(0, |v| v[0]);
    let completed =
        write(at + 0x2b1, &[(flags & !6) | if valid { 2 } else { 4 }]) && write(at + 0x2b0, &[0]);
    if !valid || !completed {
        LOAD_FAILED.store(true, Ordering::Release);
        tracing::error!(
            consumed,
            tokenizer,
            parser_state = state,
            records = count,
            valid,
            completed,
            partial_released,
            "offline Store catalogue load failed"
        );
    }
}

// These are BORROWED native views, never native-owned objects. The converter
// only reads their identifier/property vectors. It creates the managed output
// strings/arrays itself, with its normal GC barriers. No native destructor ever
// receives these stack values or their Rust/static string storage.
#[repr(C)]
struct ContentString {
    data: *const u8,
    length: u16,
    capacity: u16,
    flags: u32,
}
impl ContentString {
    fn borrowed(value: &'static std::ffi::CStr) -> Self {
        let length = u16::try_from(value.to_bytes().len()).expect("fixed content string too long");
        Self {
            data: value.as_ptr().cast(),
            length,
            capacity: length,
            flags: 0,
        }
    }
}
#[repr(C)]
struct ContentProperty {
    key: u32,
    padding: u32,
    value: ContentString,
}
impl ContentProperty {
    fn new(key: u32, value: &'static std::ffi::CStr) -> Self {
        Self {
            key,
            padding: 0,
            value: ContentString::borrowed(value),
        }
    }
}
#[repr(C)]
struct ContentVector {
    data: *const ContentProperty,
    length: u16,
    capacity: u16,
    padding: u32,
}
impl ContentVector {
    fn borrowed(values: &[ContentProperty]) -> Self {
        let length = u16::try_from(values.len()).expect("fixed content vector too long");
        Self {
            data: values.as_ptr(),
            length,
            capacity: length,
            padding: 0,
        }
    }
}
#[repr(C)]
struct ContentRecord {
    unused_vtable: usize,
    id: [u8; 16],
    text: ContentVector,
    attributes: ContentVector,
    unused_native_state: [u8; 0x58],
}

fn with_content_record<T>(index: i32, consume: impl FnOnce(&ContentRecord) -> T) -> Option<T> {
    if !(0..CONTENT_ROWS as i32).contains(&index) {
        return None;
    }
    let header = index == 0;
    let spec = &store::products()[if header { 0 } else { index as usize - 1 }];
    let text = [
        ContentProperty::new(
            identifier("title"),
            if header {
                c"The Collection"
            } else {
                spec.title
            },
        ),
        ContentProperty::new(
            identifier("body"),
            if header {
                c"Find something extra for your collection."
            } else {
                spec.description
            },
        ),
        ContentProperty::new(identifier("button"), c"View"),
        ContentProperty::new(
            identifier("footer"),
            if !header && store::product_owned(index as usize - 1) {
                c"Unlocked"
            } else {
                c"Local unlock"
            },
        ),
    ];
    let attributes = [
        ContentProperty::new(
            identifier("ct"),
            if header { c"rowconfig" } else { c"item" },
        ),
        // row is the section identifier, not the ordinal in the group array.
        ContentProperty::new(identifier("row"), c"3888475804"),
        ContentProperty::new(identifier("col"), if header { c"0" } else { spec.column }),
        ContentProperty::new(identifier("prio"), if header { c"1" } else { c"2" }),
        // Cards use the converter's direct-action attribute and native URI
        // parsing. The section must stay unbound: a header product constrains
        // every card to that same ID and rejects a mixed-product section.
        ContentProperty::new(0x3155ed6b, spec.uri),
    ];
    let attributes = if header {
        &attributes[..4]
    } else {
        &attributes[..]
    };
    let id = if index == 0 {
        store::HEADER_ID
    } else {
        spec.guid
    };
    let record = ContentRecord {
        unused_vtable: 0,
        id,
        text: ContentVector::borrowed(&text),
        attributes: ContentVector::borrowed(attributes),
        unused_native_state: [0; 0x58],
    };
    Some(consume(&record))
}

fn content_scope(root: u32, armed: bool, ready: bool, failed: bool) -> bool {
    root == CONTENT_ROOT && armed && ready && !failed
}
fn local_content(root: u32) -> bool {
    root == CONTENT_ROOT
        && content_scope(
            root,
            store::active(),
            post_load_ready(BASE.load(Ordering::Acquire), store::active()),
            CONTENT_FAILED.load(Ordering::Acquire),
        )
}
fn action_record(
    id: Option<[u8; 16]>,
    ready: bool,
    header_validated: bool,
) -> Option<store::LocalRecord> {
    if !ready || !header_validated {
        return None;
    }
    store::local_record(&id?)
}

fn local_action(id: *const [u8; 16]) -> Option<store::LocalRecord> {
    action_record(
        read::<16>(id as usize),
        local_content(CONTENT_ROOT),
        CONTENT_HEADER_VALIDATED.load(Ordering::Acquire),
    )
}

extern "system" fn content_actionable(id: *const [u8; 16]) -> bool {
    if let Some(record) = local_action(id) {
        return record.actionable();
    }
    type Original = extern "system" fn(*const [u8; 16]) -> bool;
    // SAFETY: the exact original ABI/prologue is verified before startup.
    let original: Original =
        unsafe { std::mem::transmute(CONTENT_ACTIONABLE_ORIGINAL.load(Ordering::Acquire)) };
    original(id)
}

extern "system" fn content_status(id: *const [u8; 16], mode: u8) -> u8 {
    if let Some(record) = local_action(id) {
        return record.status();
    }
    type Original = extern "system" fn(*const [u8; 16], u8) -> u8;
    // SAFETY: wrapper passes SETNE DL and consumes AL; preserve that byte ABI.
    let original: Original =
        unsafe { std::mem::transmute(CONTENT_STATUS_ORIGINAL.load(Ordering::Acquire)) };
    original(id, mode)
}

extern "system" fn content_notification(id: *const [u8; 16], flag: u8, parameter: u32) {
    if let Some(record) = local_action(id) {
        store::request_details(
            record,
            store::DetailsEvent::Notification { flag, parameter },
        );

        return;
    }
    type Original = extern "system" fn(*const [u8; 16], u8, u32);
    // SAFETY: original receives the same borrowed GUID and native arguments.
    let original: Original =
        unsafe { std::mem::transmute(CONTENT_NOTIFICATION_ORIGINAL.load(Ordering::Acquire)) };
    original(id, flag, parameter);
}

fn view_status(action: &store::DetailsAction) -> u8 {
    match action {
        store::DetailsAction::Opened | store::DetailsAction::AlreadyOpen => 0,
        store::DetailsAction::Header | store::DetailsAction::Notification => 8,
    }
}

extern "system" fn content_view(id: *const [u8; 16]) -> u8 {
    if let Some(record) = local_action(id) {
        let action = store::request_details(record, store::DetailsEvent::View);
        let status = view_status(&action);

        return status;
    }
    type Original = extern "system" fn(*const [u8; 16]) -> u8;
    // SAFETY: the verified GUID wrapper consumes AL as its small action result.
    let original: Original =
        unsafe { std::mem::transmute(CONTENT_VIEW_ORIGINAL.load(Ordering::Acquire)) };
    original(id)
}

extern "system" fn content_state(root: u32) -> u32 {
    if local_content(root) {
        return 2;
    }
    type Original = extern "system" fn(u32) -> u32;
    // SAFETY: original trampoline installed before title startup, same ABI.
    let original: Original =
        unsafe { std::mem::transmute(CONTENT_STATE_ORIGINAL.load(Ordering::Acquire)) };
    original(root)
}
extern "system" fn content_count(root: u32) -> u32 {
    if local_content(root) {
        return CONTENT_ROWS;
    }
    type Original = extern "system" fn(u32) -> u32;
    // SAFETY: original trampoline installed before title startup, same ABI.
    let original: Original =
        unsafe { std::mem::transmute(CONTENT_COUNT_ORIGINAL.load(Ordering::Acquire)) };
    original(root)
}
fn content_result_matches(index: i32, output: &[u8; 0x88]) -> bool {
    let field = |at| u32::from_le_bytes(output[at..at + 4].try_into().unwrap());
    if !(0..CONTENT_ROWS as i32).contains(&index) {
        return false;
    }
    let spec = &store::products()[if index == 0 { 0 } else { index as usize - 1 }];
    field(0x50) == if index == 0 { 0 } else { index as u32 - 1 }
        && field(0x54) == CONTENT_GROUP
        && field(0x58) == identifier(if index == 0 { "rowconfig" } else { "item" })
        && field(0x5c)
            == if index == 0 {
                0
            } else {
                identifier(spec.logical_id)
            }
        && field(0x60)
            == if index == 0 {
                0
            } else {
                identifier("platformcheckout")
            }
}
extern "system" fn content_row(
    root: u32,
    index: i32,
    output: *mut c_void,
    metadata_only: bool,
) -> bool {
    if !local_content(root) {
        type Original = extern "system" fn(u32, i32, *mut c_void, bool) -> bool;
        // SAFETY: exact original signature and installed trampoline.
        let original: Original =
            unsafe { std::mem::transmute(CONTENT_ROW_ORIGINAL.load(Ordering::Acquire)) };
        return original(root, index, output, metadata_only);
    }
    if read::<0x88>(output as usize).is_none() {
        return false;
    }
    let result = with_content_record(index, |record| {
        type Convert = extern "system" fn(*mut c_void, *const ContentRecord, bool) -> bool;
        // SAFETY: exact image/signature verified in install, while executing
        // inside the original native wrapper's lock/interpreter context. This
        // converter reads the borrowed vectors synchronously and owns all output
        // construction; no view is stored in the native asynchronous model.
        let convert: Convert =
            unsafe { std::mem::transmute(BASE.load(Ordering::Acquire) + CONTENT_CONVERT.rva) };
        let converted = convert(output, record, metadata_only);
        let fields = read::<0x88>(output as usize);
        let valid = converted && fields.is_some_and(|out| content_result_matches(index, &out));
        if !valid {
            if !CONTENT_FAILED.swap(true, Ordering::AcqRel) {
                tracing::error!(
                    index,
                    metadata_only,
                    "offline Store content conversion failed"
                );
            }
        } else if index == 0 && !metadata_only {
            CONTENT_HEADER_VALIDATED.store(true, Ordering::Release);
        }

        valid
    });
    result.unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_instruction_patch_keeps_call_and_error_targets_and_has_no_late_store() {
        let code = query_begin_code(QUERY_BEGIN_RVA, QUERY_SDK_RVA, QUERY_ERROR_RVA).unwrap();
        assert_eq!(code.len(), QUERY_BEGIN_BYTES.len());
        assert_eq!(
            (QUERY_BEGIN_RVA + 5).checked_add_signed(i32::from_le_bytes(
                QUERY_BEGIN_BYTES[1..5].try_into().unwrap()
            ) as isize),
            Some(QUERY_SDK_RVA)
        );
        assert_eq!(&code[..10], &[0xc7, 0x86, 0xc4, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(code[10], 0xe8);
        assert_eq!(
            (QUERY_BEGIN_RVA + 15)
                .checked_add_signed(i32::from_le_bytes(code[11..15].try_into().unwrap()) as isize),
            Some(QUERY_SDK_RVA)
        );
        assert_eq!(&code[15..18], &[0x85, 0xc0, 0x78]);
        assert_eq!(
            (QUERY_BEGIN_RVA + 19).checked_add_signed(code[18] as i8 as isize),
            Some(QUERY_ERROR_RVA)
        );
        assert_eq!(&code[19..], &[0xb0, 1]);
        assert_eq!(&query_error_code()[10..15], &QUERY_ERROR_BYTES);
        assert!(query_begin_code(usize::MAX, 0, 0).is_err());
        assert!(query_begin_code(0x10000, usize::MAX, 0x10020).is_err());
        assert!(query_begin_code(0x10000, 0x10100, 0x11000).is_err());
    }

    #[test]
    fn query_machine_code_handles_inline_completion_and_failure_without_a_late_state_overwrite() {
        use darner_hle::modules::xasync;
        use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc,
            VirtualFree, VirtualProtect,
        };
        struct Consumer {
            observed: u32,
            consumed: bool,
            value: usize,
            fail: bool,
            queue: *const xasync::Queue,
        }
        static IDENTITY: u8 = 0;
        extern "system" fn complete(block: *mut xasync::AsyncBlock) {
            // SAFETY: immediate completion runs with these live stack values.
            let task = unsafe { (*block).context as usize };
            let consumer = unsafe { &mut *(word(task).unwrap() as *mut Consumer) };
            consumer.observed = dword(task + 0x1c4).unwrap();
            if consumer.observed == 0 {
                consumer.consumed =
                    xasync::result(block, (&raw const IDENTITY).cast(), &mut consumer.value) == 0;
                // The native enumeration path marks the query done this way.
                assert!(write(task + 0x1c4, &u32::MAX.to_le_bytes()));
            }
        }
        extern "system" fn sdk(task: usize) -> i32 {
            // SAFETY: the synthetic caller supplies its live task/consumer.
            let consumer = word(task).unwrap() as *mut Consumer;
            // Do not retain a Rust reference across the reentrant callback.
            let (fail, queue) = unsafe { ((*consumer).fail, (*consumer).queue) };
            if fail {
                return -1;
            }
            let mut block = xasync::AsyncBlock {
                queue,
                context: task as _,
                callback: Some(complete),
                internal: [0; 4],
            };
            let hr = xasync::finished_with(
                &mut block,
                (&raw const IDENTITY).cast(),
                Ok(xasync::bytes(0x1234usize)),
            );
            // Release the result when the consumer does not take it.
            if !unsafe { (*consumer).consumed } {
                let mut discarded = 0usize;
                assert_eq!(
                    xasync::result(&mut block, (&raw const IDENTITY).cast(), &mut discarded),
                    0
                );
            }
            hr
        }
        let mut queue = std::ptr::null();
        assert_eq!(xasync::XTaskQueueCreate(3, 3, &mut queue), 0);
        for patched in [false, true] {
            // A real executable caller preserving Windows nonvolatile RSI/RDI.
            // The relative layout matches the native success/error block.
            // From the top of the address space, as an image would be: Wine
            // hands out the lowest free address, right below its heap's 1 GiB
            // reservation, with no page free within `rel32` reach for the stub.
            const MEM_TOP_DOWN: u32 = 0x0010_0000;
            let page = unsafe {
                VirtualAlloc(
                    std::ptr::null(),
                    4096,
                    MEM_COMMIT | MEM_RESERVE | MEM_TOP_DOWN,
                    PAGE_READWRITE,
                )
            };
            assert!(!page.is_null());
            let base = page as usize;
            let mut code = vec![0x90; 0x400];
            let prologue = [0x56, 0x57, 0x48, 0x83, 0xec, 0x28, 0x48, 0x89, 0xce];
            code[..prologue.len()].copy_from_slice(&prologue);
            let site = prologue.len();
            let error = site + 0x82;
            let epilogue = site + 0x79;
            let sdk_relay = 0x300;
            let begin = if patched {
                query_begin_code(base + site, base + sdk_relay, base + error).unwrap()
            } else {
                let mut old = QUERY_BEGIN_BYTES.to_vec();
                old[1..5].copy_from_slice(
                    &((base + sdk_relay) as i64 - (base + site + 5) as i64).to_le_bytes()[..4],
                );
                old
            };
            code[site..site + 21].copy_from_slice(&begin);
            code[site + 21..site + 23].copy_from_slice(&[0xeb, 0x62]);
            let epilogue_bytes = [0x48, 0x83, 0xc4, 0x28, 0x5f, 0x5e, 0xc3];
            code[epilogue..epilogue + epilogue_bytes.len()].copy_from_slice(&epilogue_bytes);
            code[error..error + 5].copy_from_slice(&QUERY_ERROR_BYTES);
            // xor eax,eax; jmp epilogue, after the native error prefix.
            code[error + 5..error + 9].copy_from_slice(&[
                0x31,
                0xc0,
                0xeb,
                ((epilogue as isize) - (error + 9) as isize) as i8 as u8,
            ]);
            code[sdk_relay..sdk_relay + 2].copy_from_slice(&[0x48, 0xb8]);
            code[sdk_relay + 2..sdk_relay + 10]
                .copy_from_slice(&(sdk as *const () as u64).to_le_bytes());
            code[sdk_relay + 10..sdk_relay + 12].copy_from_slice(&[0xff, 0xe0]);
            unsafe {
                std::ptr::copy_nonoverlapping(code.as_ptr(), page.cast::<u8>(), code.len());
                let mut old = 0;
                assert_ne!(VirtualProtect(page, 4096, PAGE_EXECUTE_READ, &mut old), 0);
                FlushInstructionCache(GetCurrentProcess(), page, code.len());
                if patched {
                    darner_loader::call_stub(base + error, &QUERY_ERROR_BYTES, &query_error_code())
                        .unwrap();
                }
            }
            let invoke: extern "system" fn(usize) -> u8 = unsafe { std::mem::transmute(page) };
            for fail in [false, true] {
                let mut task = vec![0u8; 0x1c8];
                let mut consumer = Consumer {
                    observed: 99,
                    consumed: false,
                    value: 0,
                    fail,
                    queue,
                };
                task[..8].copy_from_slice(&((&raw mut consumer) as usize).to_le_bytes());
                task[0x1c4..].copy_from_slice(&u32::MAX.to_le_bytes());
                let result = invoke(task.as_ptr() as usize);
                assert_eq!(result, u8::from(!fail));
                if fail {
                    assert!(!consumer.consumed);
                    assert_eq!(consumer.observed, 99);
                } else {
                    assert_eq!(consumer.consumed, patched);
                    assert_eq!(consumer.observed, if patched { 0 } else { u32::MAX });
                    if patched {
                        assert_eq!(consumer.value, 0x1234);
                    }
                }
                // Completion owns the DONE sentinel; SDK Begin failure uses
                // the unset sentinel.
                assert_eq!(
                    dword(task.as_ptr() as usize + 0x1c4),
                    Some(if patched || fail { u32::MAX } else { 0 })
                );
            }
            unsafe {
                assert_ne!(VirtualFree(page, 0, MEM_RELEASE), 0);
            }
        }
        xasync::XTaskQueueCloseHandle(queue);
    }

    #[test]
    fn only_a_queued_or_existing_local_view_reports_native_action_success() {
        use store::DetailsAction::*;
        assert_eq!(view_status(&Opened), 0);
        assert_eq!(view_status(&AlreadyOpen), 0);
        assert_eq!(view_status(&Header), 8);
        assert_eq!(view_status(&Notification), 8);
    }

    #[test]
    fn actions_require_validated_content_and_match_only_the_two_local_ids() {
        use store::{HEADER_ID, ITEM_ID, LocalRecord};
        assert_eq!(
            action_record(Some(ITEM_ID), true, true),
            Some(LocalRecord::Item(0))
        );
        assert_eq!(
            action_record(Some(HEADER_ID), true, true),
            Some(LocalRecord::Header)
        );
        for ready in [false, true] {
            for header in [false, true] {
                if !ready || !header {
                    assert_eq!(action_record(Some(ITEM_ID), ready, header), None);
                }
                assert_eq!(action_record(None, ready, header), None);
                assert_eq!(action_record(Some([0; 16]), ready, header), None);
            }
        }
    }

    #[test]
    fn populated_post_load_request_requires_exact_observed_shapes_and_validated_content() {
        for populated_at in [0, 8] {
            let mut request = [0; 16];
            request[populated_at] = 1;
            for site in POST_LOAD_SITES {
                assert!(post_load_request(request, site, 0, true));
                assert!(!post_load_request(request, site, 0, false));
                let mut aborted_section = [0; 16];
                aborted_section[12] = 1;
                assert!(!post_load_request(aborted_section, site, 0, true));
                for mode in [1, 2, u32::MAX] {
                    assert!(!post_load_request(request, site, mode, true));
                }
                assert!(!post_load_request(request, site + 1, 0, true));
                for at in 0..16 {
                    let old = request[at];
                    request[at] = old + 1;
                    assert!(!post_load_request(request, site, 0, true));
                    request[at] = old;
                }
            }
            for site in STORE_SITES.into_iter().chain([NESTED_ENTRY_SITE, 0]) {
                assert!(!post_load_request(request, site, 0, true));
                assert!(!post_load_request(request, site, 1, true));
            }
        }
    }

    #[test]
    fn content_native_views_match_converter_layout() {
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<ContentString>(), 0x10);
        assert_eq!(offset_of!(ContentString, length), 8);
        assert_eq!(size_of::<ContentProperty>(), 0x18);
        assert_eq!(offset_of!(ContentProperty, value), 8);
        assert_eq!(size_of::<ContentRecord>(), 0x90);
        assert_eq!(offset_of!(ContentRecord, id), 8);
        assert_eq!(offset_of!(ContentRecord, text), 0x18);
        assert_eq!(offset_of!(ContentRecord, attributes), 0x28);
        assert_eq!(identifier("misc"), CONTENT_GROUP);
        assert_eq!(identifier("rowconfig"), 0x65dcaa96);
        assert_eq!(identifier("platformcheckout"), 0x52b6b041);
        assert_eq!(identifier("buycommerce"), 0xc9f72e10);
        assert_eq!(identifier("commercemode"), 0x66b1e35f);
        assert_eq!(identifier("showcommerce"), 0x2e0b5246);
    }

    #[test]
    fn content_catalogue_has_an_unbound_section_and_independently_bound_product_cards() {
        use std::ffi::CStr;
        let mut ids = Vec::new();
        for index in 0..CONTENT_ROWS as i32 {
            with_content_record(index, |record| {
                ids.push(record.id);
                // SAFETY: the callback runs synchronously while both property
                // arrays are live, and their strings have static CStr storage.
                let properties = unsafe {
                    std::slice::from_raw_parts(
                        record.attributes.data,
                        record.attributes.length as usize,
                    )
                };
                let value = |key: u32| {
                    let p = properties.iter().find(|p| p.key == key).unwrap();
                    let s = unsafe { CStr::from_ptr(p.value.data.cast()) };
                    assert_eq!(s.to_bytes().len(), p.value.length as usize);
                    assert_eq!(p.value.flags, 0);
                    s.to_str().unwrap()
                };
                assert_eq!(
                    value(identifier("row")).parse::<u32>().unwrap(),
                    CONTENT_GROUP
                );
                assert_eq!(
                    value(identifier("col")).parse::<i32>().unwrap(),
                    if index == 0 { 0 } else { index - 1 }
                );
                assert_eq!(
                    value(identifier("ct")),
                    if index == 0 { "rowconfig" } else { "item" }
                );
                if index == 0 {
                    // A section-level checkout URI constrains every card to
                    // that product and aborts the native mixed-product build.
                    assert_eq!(properties.len(), 4);
                    assert!(properties.iter().all(|p| p.key != 0x3155ed6b));
                } else {
                    let uri = value(0x3155ed6b);
                    assert!(uri.starts_with("americas://Current/showCommerce?"));
                    assert!(uri.contains(&format!(
                        "buyCommerce={}",
                        store::products()[index as usize - 1].logical_id
                    )));
                    assert!(uri.contains("commerceMode=platformCheckout"));
                    assert!(!uri.contains("http:"));
                    assert!(!uri.contains("https:"));
                }
                assert_eq!(record.text.length, 4);
            })
            .unwrap();
        }
        assert_ne!(ids[0], ids[1]);
        for index in [-1, CONTENT_ROWS as i32, i32::MIN, i32::MAX] {
            assert!(
                with_content_record(index, |_| panic!("invalid index reached converter")).is_none()
            );
        }
    }

    #[test]
    fn content_scope_keeps_unrelated_roots_unarmed_incomplete_and_failed_calls_original() {
        assert!(content_scope(CONTENT_ROOT, true, true, false));
        for root in [0, CONTENT_ROOT ^ 1, 0x88da788a, u32::MAX] {
            assert!(!content_scope(root, true, true, false));
        }
        assert!(!content_scope(CONTENT_ROOT, false, true, false));
        assert!(!content_scope(CONTENT_ROOT, true, false, false));
        assert!(!content_scope(CONTENT_ROOT, true, true, true));
    }

    #[test]
    fn content_conversion_rejects_wrong_section_type_and_product_action() {
        for index in 0..CONTENT_ROWS as i32 {
            let mut output = [0; 0x88];
            for (at, value) in [
                (0x50, if index == 0 { 0u32 } else { index as u32 - 1 }),
                (0x54, CONTENT_GROUP),
                (
                    0x58,
                    identifier(if index == 0 { "rowconfig" } else { "item" }),
                ),
                (
                    0x5c,
                    if index == 0 {
                        0
                    } else {
                        identifier(store::products()[index as usize - 1].logical_id)
                    },
                ),
                (
                    0x60,
                    if index == 0 {
                        0
                    } else {
                        identifier("platformcheckout")
                    },
                ),
            ] {
                output[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            assert!(content_result_matches(index, &output));
            assert!(!content_result_matches(
                (index + 1) % CONTENT_ROWS as i32,
                &output
            ));
            for at in [0x50, 0x54, 0x58, 0x5c, 0x60] {
                output[at] ^= 1;
                assert!(!content_result_matches(index, &output));
                output[at] ^= 1;
            }
            assert!(!content_result_matches(-1, &output));
            assert!(!content_result_matches(CONTENT_ROWS as i32, &output));
        }
    }

    #[test]
    fn catalogue_lifecycle_and_selection_are_scoped_to_the_observed_screen() {
        let mut screen = vec![0u8; 0x1e2];
        screen[0x1c..0x20].copy_from_slice(&1u32.to_le_bytes());
        screen[0x80] = 1;
        let address = screen.as_ptr() as usize;
        let mut output = 0u64;
        let mut args = [1usize, address + 0x1d0, 1];
        let params = [address];
        let mut program = vec![0u8; 0xf0];
        program[0x10..0x14].copy_from_slice(&PROGRAM.to_le_bytes());
        program[0xe8..0xf0].copy_from_slice(&0x10000000usize.to_le_bytes());
        let mut frame = [
            0x10000000usize + STORE_SITES[0],
            program.as_ptr() as usize,
            params.as_ptr() as usize,
        ];
        let mut vm = [0u8; 0x50];
        vm[0x48..0x50].copy_from_slice(&(frame.as_ptr() as usize).to_le_bytes());
        let mut stack = [0u8; 0x68];
        stack[..8].copy_from_slice(&(vm.as_ptr() as usize).to_le_bytes());
        stack[0x50..0x58].copy_from_slice(&(args.as_ptr() as usize).to_le_bytes());
        stack[0x58..0x60].copy_from_slice(&((&raw mut output) as usize).to_le_bytes());
        stack[0x60..0x64].copy_from_slice(&3u32.to_le_bytes());
        stack[0x64..0x68].copy_from_slice(&1u32.to_le_bytes());
        let context = stack.as_ptr() as usize + 0x50;
        assert_eq!(catalogue_target(context, 0), Some(address));
        assert_eq!(catalogue_state(address), Some((false, Some(0))));
        screen[0x1c] = 3;
        std::hint::black_box(&screen);
        assert_eq!(catalogue_target(context, 0), None); // no initial binding after loading
        frame[0] = 0x10000000 + POST_LOAD_SITES[1];
        args[2] = 0;
        std::hint::black_box((&frame, &args));
        assert_eq!(catalogue_target(context, address), Some(address));
        assert_eq!(catalogue_target(context, 0), None); // closed/unbound cannot reopen
        assert_eq!(catalogue_target(context, address + 8), None);
        assert_eq!(catalogue_state(address), Some((true, Some(0))));
        screen[0x108] = 1;
        std::hint::black_box(&screen);
        assert_eq!(catalogue_state(address), Some((true, Some(1))));
        screen[0x108] = 255;
        std::hint::black_box(&screen);
        assert_eq!(catalogue_state(address), Some((true, None)));
        screen[0x80] = 0;
        screen[0x1c] = 0;
        std::hint::black_box(&screen);
        assert_eq!(catalogue_state(address), Some((false, None)));
        screen[0x80] = 2;
        std::hint::black_box(&screen);
        assert_eq!(catalogue_state(address), None);
        assert_eq!(catalogue_state(0), None);
        assert_eq!(catalogue_state(usize::MAX), None);
        screen[0x80] = 0;
        std::hint::black_box(&screen);
        args[0] = address;
        stack[0x60..0x64].copy_from_slice(&1u32.to_le_bytes());
        stack[0x64..0x68].copy_from_slice(&0u32.to_le_bytes());
        for site in CATALOGUE_CLOSE_SITES {
            frame[0] = 0x10000000 + site;
            std::hint::black_box((&frame, &args, &stack));
            assert!(catalogue_released(context, address));
            screen[0x80] = 1;
            std::hint::black_box(&screen);
            assert!(!catalogue_released(context, address)); // active reference release is not close
            screen[0x80] = 0;
            std::hint::black_box(&screen);
            assert!(!catalogue_released(context, address + 8));
            assert!(!catalogue_released(context, 0));
            frame[0] += 1;
            std::hint::black_box(&frame);
            assert!(!catalogue_released(context, address));
        }
        frame[0] = 0x10000000 + CATALOGUE_CLOSE_SITES[0];
        program[0x10] ^= 1;
        std::hint::black_box((&program, &frame));
        assert!(!catalogue_released(context, address));
        assert!(!catalogue_released(0, address));
        assert!(!catalogue_released(usize::MAX - 4, address));
    }

    #[test]
    fn loading_completion_releases_only_the_ready_store_wait_without_touching_its_list() {
        let mut output = 1u64; // native optional-service query remains pending
        let list = 0usize;
        let args = [(&raw const list) as usize];
        let mut program = vec![0u8; 0xf0];
        program[0x10..0x14].copy_from_slice(&PROGRAM.to_le_bytes());
        program[0xe8..0xf0].copy_from_slice(&0x10000000usize.to_le_bytes());
        let mut receiver = [0u8; 0x18];
        receiver[8..12].copy_from_slice(&2u32.to_le_bytes());
        receiver[0x10] = 1;
        receiver[0x14..0x18].copy_from_slice(&CONTENT_ROOT.to_le_bytes());
        let parameters = [receiver.as_ptr() as usize];
        let mut frame = [
            0x10000000 + LOADING_LIST_SITE,
            program.as_ptr() as usize,
            parameters.as_ptr() as usize,
        ];
        let mut vm = [0u8; 0x50];
        vm[0x48..0x50].copy_from_slice(&(frame.as_ptr() as usize).to_le_bytes());
        let mut stack = [0u8; 0x68];
        stack[..8].copy_from_slice(&(vm.as_ptr() as usize).to_le_bytes());
        stack[0x50..0x58].copy_from_slice(&(args.as_ptr() as usize).to_le_bytes());
        stack[0x58..0x60].copy_from_slice(&((&raw mut output) as usize).to_le_bytes());
        stack[0x60..0x64].copy_from_slice(&1u32.to_le_bytes());
        stack[0x64..0x68].copy_from_slice(&1u32.to_le_bytes());
        let context = stack.as_ptr() as usize + 0x50;

        assert!(!complete_loading(context, false));
        assert_eq!(
            output, 1,
            "incomplete data must retain native pending status"
        );
        assert!(complete_loading(context, true));
        assert_eq!(
            output, 3,
            "ready data must leave the title's pending branch"
        );
        assert_eq!(
            list, 0,
            "optional list stays null; no ownership is fabricated"
        );
        // Reentry is idempotent, with no timer or script-state writes.
        let receiver_before = receiver;
        assert!(complete_loading(context, true));
        assert_eq!(output, 3);
        assert_eq!(receiver, receiver_before);

        for (at, value) in [(8, 1), (8, 3), (0x10, 0), (0x14, receiver[0x14] ^ 1)] {
            let old = receiver[at];
            receiver[at] = value;
            std::hint::black_box(&receiver);
            assert!(
                !complete_loading(context, true),
                "accepted loading field {at:#x}"
            );
            receiver[at] = old;
        }
        for site in [LOADING_LIST_SITE - 1, LOADING_LIST_SITE + 1, STORE_SITES[0]] {
            frame[0] = 0x10000000 + site;
            std::hint::black_box(&frame);
            assert!(!complete_loading(context, true));
        }
        frame[0] = 0x10000000 + LOADING_LIST_SITE;
        program[0x10] ^= 1;
        std::hint::black_box((&program, &frame));
        assert!(!complete_loading(context, true));
        program[0x10] ^= 1;
        for (range, value) in [(0x60..0x64, 0u32), (0x60..0x64, 2), (0x64..0x68, 0)] {
            stack[range.clone()].copy_from_slice(&value.to_le_bytes());
            std::hint::black_box((&stack, &program));
            assert!(!complete_loading(context, true));
            stack[range].copy_from_slice(&1u32.to_le_bytes());
        }
        // Unrelated pointers, a populated native list and output aliasing must
        // delegate instead of discarding objects or corrupting the list slot.
        let populated = 0x12345678usize;
        let mut args = [(&raw const populated) as usize];
        stack[0x50..0x58].copy_from_slice(&(args.as_ptr() as usize).to_le_bytes());
        std::hint::black_box(&stack);
        assert!(!complete_loading(context, true));
        assert_eq!(populated, 0x12345678);
        args[0] = 0;
        std::hint::black_box(&args);
        assert!(!complete_loading(context, true));
        args[0] = (&raw const list) as usize;
        stack[0x58..0x60].copy_from_slice(&args[0].to_le_bytes());
        std::hint::black_box((&args, &stack));
        assert!(!complete_loading(context, true));
        assert_eq!(list, 0);
        stack[0x58..0x60].fill(0);
        std::hint::black_box(&stack);
        assert!(!complete_loading(context, true));
        assert!(!complete_loading(0, true));
        assert!(!complete_loading(usize::MAX - 4, true));
        assert_eq!(output, 3);
    }

    #[test]
    fn post_load_check_requires_armed_complete_native_catalogue() {
        static SLOT: AtomicUsize = AtomicUsize::new(0);
        let base = ((&raw const SLOT) as usize).checked_sub(0xaad5e10).unwrap();
        let mut category = [0u8; 16];
        category[8..12].copy_from_slice(&identifier("offline_addons").to_le_bytes());
        let mut products: Vec<[u8; 16]> = store::products()
            .iter()
            .map(|p| {
                let mut v = [0; 16];
                v[8..12].copy_from_slice(&identifier(p.logical_id).to_le_bytes());
                v
            })
            .collect();
        let mut items = vec![category.as_ptr() as usize];
        items.extend(products.iter().map(|p| p.as_ptr() as usize));
        let mut manager = vec![0u8; 0x350];
        manager[..8].copy_from_slice(&(base + 0x654cdc0).to_le_bytes());
        manager[0x10..0x18].copy_from_slice(&(items.as_ptr() as usize).to_le_bytes());
        manager[0x18..0x1a].copy_from_slice(&((store::PRODUCT_COUNT + 1) as u16).to_le_bytes());
        manager[0x2b9] = 3;
        manager[0x2e0] = 3;
        manager[0x2f8] = 1;
        manager[0x308..0x30a].copy_from_slice(&(store::PRODUCT_COUNT as u16).to_le_bytes());
        manager[0x348..0x34c].copy_from_slice(&4u32.to_le_bytes());
        manager[0x34c] = 1;
        SLOT.store(manager.as_ptr() as usize, Ordering::Release);
        assert!(!post_load_ready(base, false));
        assert!(post_load_ready(base, true));
        for (at, value) in [
            (0, manager[0] ^ 1),
            (0x18, 0),
            (0x2b8, 1),
            (0x2b9, 5),
            (0x2e0, 1),
            (0x2f8, 0),
            (0x2f9, 1),
            (0x308, 0),
            (0x348, 1),
            (0x34c, 0),
        ] {
            let old = manager[at];
            manager[at] = value;
            std::hint::black_box(&manager);
            assert!(
                !post_load_ready(base, true),
                "accepted invalid field at {at:#x}"
            );
            manager[at] = old;
        }
        products[0][8] ^= 1;
        std::hint::black_box((&manager, &products));
        assert!(!post_load_ready(base, true));
        SLOT.store(0, Ordering::Release);
        assert!(!post_load_ready(base, true));
        SLOT.store(usize::MAX, Ordering::Release);
        assert!(!post_load_ready(base, true));
        assert!(!post_load_ready(usize::MAX, true));
    }

    #[test]
    fn initialization_override_requires_armed_store_and_required_check() {
        for armed in [false, true] {
            for required in [false, true] {
                for native_ready in [false, true] {
                    let called = std::cell::Cell::new(false);
                    let ready = initialization_ready(armed, required, |argument| {
                        assert_eq!(argument, required);
                        called.set(true);
                        native_ready
                    });
                    // Avoid the native helper's sign-in side effects only for
                    // the armed, required Store check; all other calls delegate.
                    assert_eq!(called.get(), !(armed && required));
                    assert_eq!(ready, (armed && required) || native_ready);
                }
            }
        }
    }

    #[test]
    fn only_store_creation_and_refresh_calls_target_shared_user_readiness() {
        assert_eq!(INIT_CALLS.map(|(rva, _)| rva), [0x40eb43a, 0x40eb526]);
        for (rva, bytes) in INIT_CALLS {
            assert_eq!(bytes[0], 0xe8);
            let displacement = i32::from_le_bytes(bytes[1..].try_into().unwrap());
            assert_eq!(
                (rva + 5).checked_add_signed(displacement as isize),
                Some(USER_READY.rva)
            );
        }
    }

    #[test]
    fn signature_guard_rejects_changed_unreadable_or_overflowing_entries() {
        let bytes = [0xe8, 0x21, 0xef, 0x01, 0xfc];
        assert!(verify_entry(0, bytes.as_ptr() as usize, &bytes).is_ok());
        let mut changed = bytes;
        changed[1] ^= 1;
        assert!(verify_entry(0, bytes.as_ptr() as usize, &changed).is_err());
        assert!(verify_entry(0, 0, &bytes).is_err());
        assert!(verify_entry(usize::MAX, 1, &bytes).is_err());
    }

    #[test]
    fn scoped_call_relay_preserves_bool_abi_and_other_callers() {
        use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualAlloc,
            VirtualFree, VirtualProtect,
        };
        extern "system" fn local_ready(required: bool) -> bool {
            initialization_ready(true, required, |_| false)
        }
        struct Page(*mut c_void);
        impl Drop for Page {
            fn drop(&mut self) {
                // SAFETY: allocation owned solely by this test; calls finished.
                unsafe {
                    VirtualFree(self.0, 0, MEM_RELEASE);
                }
            }
        }
        // Two x64 callers pass true in CL and call one shared false-returning
        // helper at +32. Only the first call instruction will be redirected.
        let mut code = [0xcc; 96];
        for at in [0, 64] {
            code[at..at + 7].copy_from_slice(&[0x48, 0x83, 0xec, 0x28, 0xb1, 1, 0xe8]);
            code[at + 7..at + 11].copy_from_slice(&(32i32 - (at as i32 + 11)).to_le_bytes());
            code[at + 11..at + 16].copy_from_slice(&[0x48, 0x83, 0xc4, 0x28, 0xc3]);
        }
        code[32..35].copy_from_slice(&[0x31, 0xc0, 0xc3]);
        // SAFETY: test-owned executable allocation, valid Windows x64 stack
        // alignment/shadow space, and whole CALL instruction at +6. No other
        // thread executes this allocation; it is freed after both calls finish.
        unsafe {
            // From the top, as in the test above: under Wine the lowest free
            // page has no room for the relay within `rel32` reach.
            const MEM_TOP_DOWN: u32 = 0x0010_0000;
            let page = Page(VirtualAlloc(
                std::ptr::null(),
                4096,
                MEM_COMMIT | MEM_RESERVE | MEM_TOP_DOWN,
                PAGE_READWRITE,
            ));
            assert!(!page.0.is_null());
            std::ptr::copy_nonoverlapping(code.as_ptr(), page.0.cast(), code.len());
            let mut old = 0;
            assert_ne!(VirtualProtect(page.0, 4096, PAGE_EXECUTE_READ, &mut old), 0);
            assert_ne!(
                FlushInstructionCache(GetCurrentProcess(), page.0, code.len()),
                0
            );
            type Call = extern "system" fn() -> bool;
            let first: Call = std::mem::transmute(page.0);
            let other: Call = std::mem::transmute(page.0.cast::<u8>().add(64));
            assert!(!first());
            assert!(!other());
            let call = page.0 as usize + 6;
            darner_loader::call_site(
                call,
                code[6..11].try_into().unwrap(),
                local_ready as *const () as usize,
            )
            .unwrap();
            assert!(first());
            assert!(!other());
            assert_eq!(
                std::slice::from_raw_parts(page.0.cast::<u8>().add(32), 3),
                &code[32..35]
            );
            assert_eq!(
                std::slice::from_raw_parts(page.0.cast::<u8>().add(64), 16),
                &code[64..80]
            );
        }
    }

    #[test]
    fn script_guard_rejects_unrelated_calls_and_bad_pointers() {
        let zero = [0u8; 16];
        let mut output = 0u64;
        let mut args = [0usize, zero.as_ptr() as usize, 1];
        let mut program = vec![0u8; 0xf0];
        program[0x10..0x14].copy_from_slice(&PROGRAM.to_le_bytes());
        program[0xe8..0xf0].copy_from_slice(&0x10000000usize.to_le_bytes());
        let mut frame = [0x10000000usize + STORE_SITES[0], program.as_ptr() as usize];
        let mut vm = vec![0u8; 0x50];
        vm[0x48..0x50].copy_from_slice(&(frame.as_ptr() as usize).to_le_bytes());
        let mut stack = vec![0u8; 0x50 + 24];
        stack[..8].copy_from_slice(&(vm.as_ptr() as usize).to_le_bytes());
        stack[0x50..0x58].copy_from_slice(&(args.as_ptr() as usize).to_le_bytes());
        stack[0x58..0x60].copy_from_slice(&((&raw mut output) as usize).to_le_bytes());
        stack[0x60..0x64].copy_from_slice(&3u32.to_le_bytes());
        stack[0x64..0x68].copy_from_slice(&1u32.to_le_bytes());
        let context = stack.as_ptr() as usize + 0x50;
        assert_eq!(
            store_entry(context),
            Some(((&raw mut output) as usize, STORE_SITES[0]))
        );
        for (range, invalid) in [(0x60..0x64, 2u32), (0x64..0x68, 0)] {
            let original = stack[range.clone()].to_vec();
            stack[range.clone()].copy_from_slice(&invalid.to_le_bytes());
            std::hint::black_box(&stack);
            assert_eq!(store_entry(context), None);
            stack[range].copy_from_slice(&original);
        }
        args[2] = 0;
        std::hint::black_box(&args);
        assert_eq!(store_entry(context), None);
        args[2] = 1;
        args[1] = 0;
        std::hint::black_box(&args);
        assert_eq!(store_entry(context), None);
        let nonzero = [1u8; 16];
        args[1] = nonzero.as_ptr() as usize;
        std::hint::black_box(&args);
        assert_eq!(store_entry(context), None);
        args[1] = zero.as_ptr() as usize;
        // The native wrapper reads mode as i32; upper slot bits are not input.
        args[2] = 0xdeadbeef00000001;
        std::hint::black_box(&args);
        assert!(store_entry(context).is_some());
        for site in POST_LOAD_SITES {
            frame[0] = 0x10000000 + site;
            args[2] = 0;
            std::hint::black_box((&frame, &args));
            assert_eq!(
                store_entry(context),
                Some(((&raw mut output) as usize, site))
            );
            for populated_at in [0, 8] {
                let mut populated = [0u8; 16];
                populated[populated_at] = 1;
                args[1] = populated.as_ptr() as usize;
                args[2] = 0;
                std::hint::black_box(&args);
                assert_eq!(store_entry_with_content(context, false), None);
                assert_eq!(
                    store_entry_with_content(context, true),
                    Some(((&raw mut output) as usize, site))
                );
                args[2] = 1;
                std::hint::black_box(&args);
                assert_eq!(store_entry_with_content(context, true), None);
            }
            args[1] = zero.as_ptr() as usize;
            assert_eq!(store_entry(context), None);
            args[2] = 0;
            frame[0] += 1;
            std::hint::black_box((&frame, &args));
            assert_eq!(store_entry(context), None);
            // Unhandled sites retain their parsed context without granting Store entry.
            assert_eq!(
                store_call(context),
                Some(((&raw mut output) as usize, site + 1, 0))
            );
        }
        frame[0] = 0x10000000 + NESTED_ENTRY_SITE;
        args[2] = 1;
        std::hint::black_box((&frame, &args));
        assert_eq!(
            store_entry(context),
            Some(((&raw mut output) as usize, NESTED_ENTRY_SITE))
        );
        args[2] = 0;
        std::hint::black_box(&args);
        assert_eq!(store_entry(context), None);
        args[2] = 0xdeadbeef00000001;
        frame[0] = 0x10000000 + STORE_SITES[1];
        std::hint::black_box((&frame, &args));
        assert!(store_entry(context).is_some());
        frame[0] += 1;
        std::hint::black_box(&frame);
        assert_eq!(store_entry(context), None);
        frame[0] -= 1;
        program[0x10] ^= 1;
        std::hint::black_box((&frame, &program));
        assert_eq!(store_entry(context), None);
        assert_eq!(store_entry(0), None);
        assert_eq!(store_entry(usize::MAX - 4), None);
        assert!(!write(0, &[1]));
    }

    #[test]
    fn xml_completion_requires_closed_document_and_all_catalogue_records() {
        let ids = Some(catalogue_ids());
        let count = (store::PRODUCT_COUNT + 1) as u16;
        assert!(parsed_catalogue(
            store::xml().len() as i32,
            0x15,
            0,
            count,
            ids
        ));
        assert!(!parsed_catalogue(0, 0x15, 0, count, ids));
        assert!(!parsed_catalogue(
            store::xml().len() as i32,
            0x16,
            0,
            count,
            ids
        ));
        assert!(!parsed_catalogue(
            store::xml().len() as i32,
            0x15,
            3,
            count,
            ids
        ));
        assert!(!parsed_catalogue(store::xml().len() as i32, 0x15, 0, 1, ids));
        assert!(!parsed_catalogue(
            store::xml().len() as i32,
            0x15,
            0,
            count,
            Some([0; store::PRODUCT_COUNT + 1])
        ));
    }

    #[test]
    fn identifier_and_partial_delete_guards_match_exact_title() {
        for (name, expected) in [
            ("RageCommerceData", 0xbd7370a0),
            ("Category", 0x7a5c560d),
            ("Product", 0x05ac6a7d),
            ("platformProductId", 0x59bf81bc),
        ] {
            assert_eq!(identifier(name), expected);
        }
        let base = 0x140000000;
        assert!(partial_destructor(base, base + 0x655d2a0, base + 0x3ec2000));
        assert!(partial_destructor(base, base + 0x655d980, base + 0x3ec1e10));
        assert!(!partial_destructor(
            base,
            base + 0x655d2a0,
            base + 0x3ec1e10
        ));
        assert!(!partial_destructor(base, 0, base + 0x3ec2000));
    }
}
