//! The DualSense's speaker, played as the console version plays it. Ported
//! from Chris346logo/dualsense-ps5-parity 1.3 (`dualsense/speaker.rs`,
//! GPL-3.0-or-later) onto the PadHaptics player (`haptics`) and HID
//! reports (`playstation`).
//!
//! The title's output selector 6 is for sounds on the controller: a mix group
//! `Pad`, mono, made and registered just before `PadHaptics`. Its send is one
//! mono send at twice the voice's gain, with no pan, before the haptics a
//! flagged sound also gets. This build makes no `Pad` group, and its routing
//! puts selector 6 on selector 2's group, the main output (`0x144de67b0`).
//! Here, while the pad's audio is playing:
//!
//! - `Pad` is made and registered before `PadHaptics` (the call to
//!   `PadHaptics`' maker in the audio set-up, `0x141d2dd9d`);
//! - the fallback leaves selector 6 alone (`0x144de69cf`);
//! - the selector's group lookup (`0x144de7250`, called at `0x144de6ab3`)
//!   gives `Pad` for selector 6;
//! - the selector-6 case (`0x144de6bc0`) makes the send to `Pad` with the
//!   title's own send (`0x144de7800`: group, gain, the voice's sends, the
//!   channel) before the haptics;
//! - the group's frame is taken at the mixer's output step (`haptics`) and
//!   played on the speaker: the pad's 4-channel USB audio, channel 2, with
//!   the pad's output path set to its speaker (`set_report`).
//!
//! The sites are patched before the title runs, as they cannot be changed
//! safely under its audio threads. The group too can only be made in the
//! title's one audio set-up, so [`make_groups`] runs there once whether or not
//! a pad is there: one that is plugged in later then has it. From then on,
//! without a DualSense playing, a gate in assembly ([`ARMED`]) goes straight
//! back to the title's own code: it reads its own flag and no more.
//!
//! The speaker belongs to one connection of one DualSense ([`own`]): only that
//! pad's reader says what is in its jack and whether it took the report that
//! sets its output path. Sounds move to `Pad` once both are known, and are the
//! pad's alone. The setting's "both" also sends the voice to the main output
//! as it goes there without the speaker: the routing's send for its group
//! (`0x144de7060`: the group, the voice's gain, its pan from the routing's
//! frame, its sends). While anything of this is not known, and with the
//! speaker off, not playing or not there, selector 6 goes to the main output
//! alone, so a call is never lost.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use super::endpoint::Container;
use super::lock;
use super::options::{self, ControllerOption};
use super::haptics::{FRAME, GROUP_BUFFERS, GROUP_CHANNELS, GROUP_COUNT, GROUP_SIZE, GROUPS, MANAGER};

/// The call to `PadHaptics`' maker in the audio set-up.
const MAKERS_CALL: usize = 0x1d2_dd9d;
const MAKERS_CALL_BYTES: [u8; 5] = [0xe8, 0x2e, 0x52, 0xf8, 0x03];
const PAD_HAPTICS_MAKER: usize = 0x5cb_2fd0;
/// The mix manager's group maker and its registration.
const MAKE_GROUP: usize = 0x180_e380;
const REGISTER_GROUP: usize = 0x58f_baa0;
/// In the manager: the room for groups (u32, beside the count of groups
/// made), and the registered groups' count (of 18 places from +0x1240).
const GROUP_ROOM: usize = 0x10;
const REGISTERED: usize = 0x12d0;
const REGISTER_ROOM: u32 = 18;
/// The groups the title makes and registers from here to the end of its
/// set-up: `PadHaptics`, and two more in the next call (`0x145cb3030`). Its
/// maker and registration do not check for room: past the last place the
/// registration writes over its own count.
const TITLES_OWN: u32 = 3;

/// The routing's fallback, `mov edi, 2` (the voice's selector 6 made 2).
const FALLBACK: usize = 0x4de_69cf;
const FALLBACK_BYTES: [u8; 5] = [0xbf, 0x02, 0x00, 0x00, 0x00];
/// The selector's group lookup and its call in the routing.
const LOOKUP: usize = 0x4de_7250;
const LOOKUP_CALL: usize = 0x4de_6ab3;
const LOOKUP_CALL_BYTES: [u8; 5] = [0xe8, 0x98, 0x07, 0x00, 0x00];
/// The routing's `je` to its selector-6 case, and the case.
const SELECTOR_6: usize = 0x4de_6bc0;
const SELECTOR_6_BYTES: [u8; 6] = [0x0f, 0x84, 0xf6, 0x03, 0x00, 0x00];
const SELECTOR_6_CASE: usize = 0x4de_6fbc;
/// The title's single-channel send: group (ecx), gain (xmm1), the voice's
/// sends (r8), the channel (r9d); its first bytes.
const SEND: usize = 0x4de_7800;
const SEND_ENTRY: [u8; 8] = [0x48, 0x83, 0xec, 0x48, 0x83, 0xf9, 0xff, 0x74];

/// The routing's send to a group with the voice's pan: group (ecx), gain
/// (xmm1), the pan (r8: four vectors in the routing's frame at +0x50), the
/// voice's sends (r9); its first bytes.
const PAN_SEND: usize = 0x4de_7060;
const PAN_SEND_ENTRY: [u8; 8] = [0x83, 0xf9, 0xff, 0x74, 0x3d, 0xc4, 0xe2, 0x79];

/// The most samples kept waiting (50 ms).
const BACKLOG: usize = 2400;

/// The output report's audio fields (SDL's `DS5EffectsState_t`): the
/// enable bits for the speaker's volume (0x20) and the audio control
/// (0x80) in byte 0, the speaker's volume (byte 5), and the output path
/// (bits 4-5 of byte 7): 3, the right channel on the speaker.
const ENABLE_SPEAKER_VOLUME: u8 = 0x20;
const ENABLE_AUDIO_CONTROL: u8 = 0x80;
/// The PS5's volume, and the loudest the pad takes.
pub(super) const SPEAKER_VOLUME: u8 = 0x64;
/// The quietest of the menu's: below 0x3d the pad is silent (Linux's
/// `hid-playstation`: "the accepted range seems to be [0x3d..0x64]").
const QUIETEST: u8 = 0x40;
const PATH_SPEAKER: u8 = 0x30;

static BASE: AtomicUsize = AtomicUsize::new(0);
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// `Pad`: the group and its index. Until it is made not -1, which is the
/// title's "no group" and must not pass for it in [`selector_6`].
static GROUP: AtomicUsize = AtomicUsize::new(0);
static GROUP_ID: AtomicI32 = AtomicI32::new(i32::MIN);
/// The title's audio set-up came by [`make_groups`].
static SET_UP: AtomicBool = AtomicBool::new(false);
/// 1 while a DualSense's audio runs and the speaker is not turned off. Every
/// hook tests it first: while it is 0 no code of ours follows voices or lines.
pub(super) static ARMED: AtomicU32 = AtomicU32::new(0);
/// Whether the pad's speaker plays: its output path is confirmed.
static ROUTED: AtomicU32 = AtomicU32::new(0);
/// Read by the fallback's stub: 1 while selector 6, the phone's own sounds and
/// the GPS, goes to `Pad`, and the voices from the phone to the pad as well.
static PHONE_ROUTED: AtomicU32 = AtomicU32::new(0);
/// The selector's group lookup in the image, for [`group_for`].
static LOOKUP_AT: AtomicUsize = AtomicUsize::new(0);
static SEND_AT: AtomicUsize = AtomicUsize::new(0);
static PAN_SEND_AT: AtomicUsize = AtomicUsize::new(0);
/// Whether a voice for `Pad` also goes to the main output, read by
/// [`selector_6`]: 1 unless the pad plays it alone ([`pad_only`]).
static MAIN_TOO: AtomicU32 = AtomicU32::new(1);
static CASE_AT: AtomicUsize = AtomicUsize::new(0);
/// The streams a sound has come from ([`FROM_PAD`] and the others), set by the
/// mixer and told in the log by the player ([`tell_first_sounds`]).
static HEARD: AtomicU8 = AtomicU8::new(0);
const FROM_PAD: u8 = 1;
const FROM_RADIO: u8 = 2;
const FROM_HANDSET: u8 = 4;
/// The group's samples from the mixer to the player.
static RING: Mutex<VecDeque<f32>> = Mutex::new(VecDeque::new());

/// The sounds on the main output as well, where the player chose that.
fn both() -> bool {
    options::chosen(ControllerOption::Speaker) == Some(2.0)
}

/// The connection whose speaker plays, and what its own reader has said of it.
/// The hooks never take its lock: they read what [`Owner::publish`] stores.
struct Owner {
    /// The connection's id; `None` without a DualSense, with two on cables, or
    /// with one on a cable whose sound output cannot be told.
    id: Option<u64>,
    /// Over the cable: the physical device it is, which its sound output is
    /// a part of too.
    wired: Option<Container>,
    /// Whether headphones are in its jack, once it has said.
    jack: Option<bool>,
    /// Whether its reports are to turn its speaker on.
    asked: bool,
    /// Whether it took the last report that did.
    path: bool,
}

static OWNER: Mutex<Owner> = Mutex::new(Owner::none());

impl Owner {
    const fn none() -> Owner {
        Owner { id: None, wired: None, jack: None, asked: false, path: false }
    }

    /// Lets the hooks move sounds to the pad, or not any more. They do only
    /// while the pad's output path is confirmed to be its speaker.
    fn publish(&self) {
        let on = self.asked && self.path;
        MAIN_TOO.store(u32::from(!pad_only(both(), self.path)), Ordering::Release);
        // Its sounds that already go to `Pad` still end there.
        PHONE_ROUTED.store(u32::from(on && options::on(ControllerOption::PhoneSpeaker)), Ordering::Release);
        let was = ROUTED.swap(u32::from(on), Ordering::AcqRel) != 0;
        if was != on {
            for ring in rings() {
                lock(ring).clear();
            }
            if on {
                tracing::info!("controller speaker: phone, calls and police radio go to the pad");
            }
        }
    }
}

/// The pads open now: `id` is the connection whose speaker is used, over the
/// cable when `wired` (the device it is). Another one than before starts with
/// nothing known, and nothing moves to it until it has said its own; with
/// `None` the hooks are the title's own code again when this returns.
pub(super) fn own(id: Option<u64>, wired: Option<Container>) {
    let mut owner = lock(&OWNER);
    if (owner.id, owner.wired) == (id, wired) {
        return;
    }
    *owner = Owner { id, wired, ..Owner::none() };
    owner.publish();
    ARMED.store(0, Ordering::Release);
}

/// Whether the speaker is that of connection `id`.
pub(super) fn owned_by(id: u64) -> bool {
    lock(&OWNER).id == Some(id)
}

/// The connection whose USB sound output is the one of the device `container`:
/// none for an output that Windows still lists for another pad.
pub(super) fn usb_owner(container: Container) -> Option<u64> {
    let owner = lock(&OWNER);
    owner.id.filter(|_| owner.wired == Some(container))
}

/// Whether headphones are in the jack of that one, once it has said.
#[cfg(test)]
pub(super) fn usb_headphones(container: Container) -> Option<bool> {
    let owner = lock(&OWNER);
    owner.jack.filter(|_| owner.wired == Some(container))
}

/// The reader of connection `id`: whether the pad's speaker is on, as far as
/// the pad confirmed. Another's than the owner's says nothing.
pub(super) fn path_set(id: u64, on: bool) {
    let mut owner = lock(&OWNER);
    if owner.id == Some(id) && owner.path != on {
        owner.path = on;
        owner.publish();
        tracing::info!(on, "controller speaker: output path set");
    }
}

/// Whether a voice for the pad's speaker skips the main output.
fn pad_only(both: bool, path_set: bool) -> bool {
    path_set && !both
}

/// Places the hooks.
///
/// # Safety
/// The title image of `size` bytes is mapped at `base` and no title code
/// runs yet.
pub(super) unsafe fn install(base: usize, size: usize) -> Result<(), String> {
    // All or none: every site is compared before any is written.
    let sites: [(usize, &[u8]); 6] = [
        (MAKERS_CALL, &MAKERS_CALL_BYTES),
        (FALLBACK, &FALLBACK_BYTES),
        (LOOKUP_CALL, &LOOKUP_CALL_BYTES),
        (SELECTOR_6, &SELECTOR_6_BYTES),
        (SEND, &SEND_ENTRY),
        (PAN_SEND, &PAN_SEND_ENTRY),
    ];
    for (rva, bytes) in sites {
        if rva + bytes.len() > size {
            return Err(format!("title+{rva:#x} is outside the image"));
        }
        // SAFETY: the caller's; mapped code.
        if unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) } != bytes {
            return Err(format!("title+{rva:#x} is not the expected code"));
        }
    }
    BASE.store(base, Ordering::Release);
    LOOKUP_AT.store(base + LOOKUP, Ordering::Release);
    SEND_AT.store(base + SEND, Ordering::Release);
    PAN_SEND_AT.store(base + PAN_SEND, Ordering::Release);
    CASE_AT.store(base + SELECTOR_6_CASE, Ordering::Release);
    for ring in rings() {
        lock(ring).reserve(BACKLOG);
    }
    let stores = [(SCANNER_STORE, SCANNER_STORE_BYTES), (HANDSET_STORE, HANDSET_STORE_BYTES)];
    let found = stores.iter().all(|&(rva, bytes)| {
        // SAFETY: the caller's; mapped code, inside the image (checked).
        rva + bytes.len() <= size
            && unsafe { std::slice::from_raw_parts((base + rva) as *const u8, bytes.len()) } == bytes
    });
    BUSES_READY.store(found, Ordering::Release);
    if !found {
        tracing::warn!("controller speaker: the police radio's and the phone's buses are not where they were; they stay on the normal output");
    }
    // SAFETY: the caller's; each site was compared above.
    unsafe {
        darner_loader::call_site(base + MAKERS_CALL, &MAKERS_CALL_BYTES, make_groups as *const () as usize)
            .map_err(|e| format!("the group makers: {e}"))?;
        darner_loader::call_stub(base + FALLBACK, &FALLBACK_BYTES, &fallback_stub())
            .map_err(|e| format!("the routing's fallback: {e}"))?;
        darner_loader::call_site(base + LOOKUP_CALL, &LOOKUP_CALL_BYTES, group_for_voice as *const () as usize)
            .map_err(|e| format!("the group lookup: {e}"))?;
        darner_loader::jump_site(base + SELECTOR_6, &SELECTOR_6_BYTES, selector_6 as *const () as usize)
            .map_err(|e| format!("the selector-6 case: {e}"))?;
    }
    // SAFETY: the caller's.
    unsafe { lines::install(base, size) };
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

/// In place of `mov edi, 2`: 6 (the voice's own selector) while selector 6
/// goes to `Pad`, else 2; every other register and the flags as they were.
fn fallback_stub() -> Vec<u8> {
    let mut code = vec![0x50, 0x9c]; // push rax; pushfq
    code.extend_from_slice(&[0x48, 0xb8]); // mov rax, &PHONE_ROUTED
    code.extend_from_slice(&(&PHONE_ROUTED as *const AtomicU32 as u64).to_le_bytes());
    code.extend_from_slice(&[0x83, 0x38, 0x00]); // cmp dword [rax], 0
    code.extend_from_slice(&[0xbf, 0x02, 0x00, 0x00, 0x00]); // mov edi, 2
    code.extend_from_slice(&[0x74, 0x05]); // je +5
    code.extend_from_slice(&[0xbf, 0x06, 0x00, 0x00, 0x00]); // mov edi, 6
    code.extend_from_slice(&[0x9d, 0x58, 0xc3]); // popfq; pop rax; ret
    code
}

/// In place of the call to `PadHaptics`' maker: `Pad` first, as the console
/// version has it (one channel, then registered), then `PadHaptics`.
extern "system" fn make_groups() {
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: the title's mix manager, during its audio set-up, on its
    // thread; its own makers and registration.
    unsafe {
        // Not with only some of the hooks placed.
        let manager = INSTALLED.load(Ordering::Acquire).then(|| *((base + MANAGER) as *const usize));
        make_pad_and(
            manager,
            std::mem::transmute::<usize, MakeGroup>(base + MAKE_GROUP),
            std::mem::transmute::<usize, RegisterGroup>(base + REGISTER_GROUP),
            std::mem::transmute::<usize, extern "system" fn()>(base + PAD_HAPTICS_MAKER),
        );
    }
}

/// [`make_pad`] in the mix manager, if one is given, and in any case what the
/// title calls here.
///
/// # Safety
/// As [`make_pad`].
unsafe fn make_pad_and(manager: Option<usize>, make: MakeGroup, register: RegisterGroup, titles: extern "system" fn()) {
    if let Some(manager) = manager {
        // SAFETY: the caller's.
        unsafe { make_pad(manager, make, register) };
        SET_UP.store(true, Ordering::Release);
    }
    titles();
}

type MakeGroup = extern "system" fn(usize, *const u8, u32, u8, u8, i32) -> usize;
type RegisterGroup = extern "system" fn(usize, usize);

/// Whether `Pad` fits beside the groups the title still makes.
fn has_room(made: u32, room: u32, registered: u32) -> bool {
    let after = |count: u32| count.saturating_add(1 + TITLES_OWN);
    after(made) <= room && after(registered) <= REGISTER_ROOM
}

/// Makes and registers `Pad` with the title's `make` and `register`, if there
/// is room. It says nothing here, on the title's thread: [`tell_group`] does.
///
/// # Safety
/// `manager` is the title's mix manager, or 0.
unsafe fn make_pad(manager: usize, make: MakeGroup, register: RegisterGroup) {
    if manager == 0 {
        return;
    }
    // SAFETY: the manager's fields.
    unsafe {
        let count = |at: usize| *((manager + at) as *const u32);
        if !has_room(count(GROUP_COUNT), count(GROUP_ROOM), count(REGISTERED)) {
            return;
        }
        let group = make(manager, c"Pad".as_ptr().cast(), 1, 1, 0, -1);
        if let Some(id) = index(group, *((manager + GROUPS) as *const usize)) {
            register(manager, group);
            GROUP.store(group, Ordering::Release);
            GROUP_ID.store(id, Ordering::Release);
        }
    }
}

/// Says in the log, once, whether the title has the group: on the player's
/// thread, with a pad there.
fn tell_group() {
    static TOLD: AtomicBool = AtomicBool::new(false);
    if SET_UP.load(Ordering::Acquire) && !TOLD.swap(true, Ordering::Relaxed) {
        let group = GROUP_ID.load(Ordering::Acquire);
        if group >= 0 {
            tracing::info!(group, "controller speaker: the Pad group is made");
        } else {
            tracing::warn!("controller speaker: no room for the Pad group; its sounds stay on the main output");
        }
    }
}

/// A group's index among the manager's groups (`0x144eef150`).
fn index(group: usize, groups: usize) -> Option<i32> {
    let offset = group.checked_sub(groups).filter(|_| groups != 0)?;
    (offset % GROUP_SIZE == 0).then(|| i32::try_from(offset / GROUP_SIZE).ok()).flatten()
}

/// [`group_for`] with the voice being routed (the routing holds its settings
/// in rbx; r9 is the lookup's to overwrite), or the lookup itself unless
/// [`ARMED`].
#[unsafe(naked)]
extern "system" fn group_for_voice() {
    core::arch::naked_asm!(
        "cmp dword ptr [rip + {armed}], 0",
        "je 2f",
        "mov r9, rbx",
        "jmp {to}",
        "2:",
        "jmp qword ptr [rip + {lookup}]",
        armed = sym ARMED,
        to = sym group_for,
        lookup = sym LOOKUP_AT,
    )
}

/// In place of the routing's call to the selector's group lookup: `Pad` for
/// selector 6 while it is routed there.
extern "system" fn group_for(engine: usize, selector: u32, flag: u32, voice: usize) -> i32 {
    // SAFETY: the lookup as it was, with its arguments.
    let original: extern "system" fn(usize, u32, u32) -> i32 =
        unsafe { std::mem::transmute(LOOKUP_AT.load(Ordering::Relaxed)) };
    let id = GROUP_ID.load(Ordering::Relaxed);
    if selector == 6 && id >= 0 && PHONE_ROUTED.load(Ordering::Relaxed) != 0 {
        return id;
    }
    if phone::watched(selector) {
        phone::routed(voice, selector);
    }
    // A voice from the phone: its own group, the normal output, gives way to
    // the phone's bus, which the pad plays.
    if selector == HANDSET_SELECTOR
        && PHONE_ROUTED.load(Ordering::Relaxed) != 0
        && BUSES_READY.load(Ordering::Relaxed)
        && MAIN_TOO.load(Ordering::Relaxed) == 0
    {
        // SAFETY: the mapped image.
        if let Some(id) = unsafe { group_id(BASE.load(Ordering::Relaxed), HANDSET_ID) } {
            return i32::from(id);
        }
    }
    original(engine, selector, flag)
}

/// The routing's selector-6 case, entered from its `je`: when the voice's
/// group (r15d) is `Pad`, the send to it, `0x144de7800(Pad, 2 x gain (xmm6),
/// the voice's sends (rdi), channel 0)`, and with [`MAIN_TOO`] the routing's
/// own send to the main output, `0x144de7060(0, gain (xmm6), the voice's pan
/// (the routing's frame +0x50), the voice's sends (rdi))`, as the voice gets
/// without the speaker; then the case as it was (the haptics of a flagged
/// sound). Group 0 is what the lookup gives for selector 2 in this build.
///
/// The sends use only registers the case sets before it reads them
/// (callee-saved: r14, r15, rbx, rdi, xmm6). The routing's frame already
/// holds the 32 bytes the calls need, and rsp is 16-aligned. This code has no
/// unwind data, so a crash stack taken below it is not reliable.
#[unsafe(naked)]
extern "system" fn selector_6() {
    core::arch::naked_asm!(
        "cmp r15d, dword ptr [rip + {id}]",
        "jne 2f",
        "mov ecx, r15d",
        "vaddss xmm1, xmm6, xmm6",
        "mov r8, rdi",
        "xor r9d, r9d",
        "call qword ptr [rip + {send}]",
        "cmp dword ptr [rip + {main_too}], 0",
        "je 2f",
        "xor ecx, ecx",
        "vmovaps xmm1, xmm6",
        "lea r8, [rsp + 0x50]",
        "mov r9, rdi",
        "call qword ptr [rip + {pan_send}]",
        "2:",
        "jmp qword ptr [rip + {case}]",
        id = sym GROUP_ID,
        send = sym SEND_AT,
        main_too = sym MAIN_TOO,
        pan_send = sym PAN_SEND_AT,
        case = sym CASE_AT,
    )
}

/// Whether a DualSense's audio runs with its speaker turned on: only then does
/// anything here follow the title's voices.
#[inline]
pub(super) fn armed() -> bool {
    ARMED.load(Ordering::Relaxed) != 0
}

/// Whether the pad's speaker is to play now. `stream`: the connection whose
/// USB or Bluetooth audio the player has open, `None` for none that is known.
/// Called by the player with every turn while it plays, and once when it stops.
pub(super) fn route(stream: Option<u64>) {
    let aside = super::pad::playstation_aside();
    if stream.is_some() {
        tell_group();
    }
    let mut owner = lock(&OWNER);
    let armed = stream.is_some() && stream == owner.id && available() && options::on(ControllerOption::Speaker);
    // Headphones: the PS5 then leaves the speaker off, and the sounds stay on
    // the main output. So they do until the pad has said there are none, and
    // while the keyboard and mouse or another pad is in use.
    owner.asked = armed && owner.jack == Some(false) && !muted() && !aside;
    if armed && !self::armed() {
        // Nothing made ready before counts as a call.
        phone::reset();
    }
    if armed {
        // The gate opens before any sound moves.
        ARMED.store(1, Ordering::Release);
    }
    owner.publish();
    if !armed {
        // And closes after the last one stopped moving.
        ARMED.store(0, Ordering::Release);
    }
}

/// The reader of connection `id`: whether headphones are in the pad's jack.
/// The speaker stops at once when they are plugged in.
pub(super) fn headphones(id: u64, plugged: bool) {
    let mut owner = lock(&OWNER);
    if owner.id != Some(id) || owner.jack == Some(plugged) {
        return;
    }
    let before = owner.jack.replace(plugged);
    if plugged {
        owner.asked = false;
        owner.publish();
    }
    // Told when they are plugged in or out, not for every pad without them.
    if plugged || before.is_some() {
        tracing::info!(plugged, "controller speaker: headphones in the controller (its speaker is off while they are)");
    }
}

/// Whether the mute button turned the speaker off. Never at the start.
static MUTED: AtomicBool = AtomicBool::new(false);

/// Whether the mute button mutes the speaker: only once chosen.
pub(super) fn mute_button() -> bool {
    options::chosen(ControllerOption::MuteButton) == Some(1.0) && options::on(ControllerOption::Speaker)
}

/// Whether the speaker is muted: its sounds are on the normal output, as with
/// the speaker turned off.
pub(super) fn muted() -> bool {
    mute_button() && MUTED.load(Ordering::Relaxed)
}

/// The mute button went down.
pub(super) fn mute_pressed() {
    if mute_button() {
        let muted = !MUTED.fetch_xor(true, Ordering::Relaxed);
        tracing::info!(muted, "controller speaker: mute button");
    }
}

/// The button mutes nothing any more: not muted when it next does.
pub(super) fn unmute() {
    MUTED.store(false, Ordering::Relaxed);
}

/// The mute button's light in the report, after `before`: lit while `muted`,
/// put out once after that, and otherwise not touched.
pub(super) fn mute_light(before: Option<bool>, muted: bool) -> Option<bool> {
    if muted { Some(true) } else { (before == Some(true)).then_some(false) }
}

/// Whether the speaker is playing.
pub(super) fn routed() -> bool {
    ROUTED.load(Ordering::Relaxed) != 0
}

/// What the report says of the pad's audio.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Audio {
    /// Nothing: the pad's audio as it is.
    Untouched,
    /// The speaker's volume, and the output path to the speaker.
    Speaker,
    /// The output path back to the pad's own (headphones), once the speaker
    /// is done with.
    Restored,
}

/// The report's audio for now of connection `id`, after `before`: the speaker
/// while it is to play, its path given back when it stops (or on the way out,
/// `ending`) or is another pad's, and otherwise nothing.
pub(super) fn audio(id: u64, before: Audio, ending: bool) -> Audio {
    let asked = || {
        let owner = lock(&OWNER);
        owner.asked && owner.id == Some(id)
    };
    if !ending && asked() {
        Audio::Speaker
    } else if before == Audio::Speaker {
        Audio::Restored
    } else {
        Audio::Untouched
    }
}

/// The speaker's volume in the report: the F1 menu's, else the PS5's.
pub(super) fn volume() -> u8 {
    volume_of(options::chosen(ControllerOption::SpeakerVolume))
}

fn volume_of(chosen: Option<f32>) -> u8 {
    chosen.map_or(SPEAKER_VOLUME, |v| (v.round() as u8).clamp(QUIETEST, SPEAKER_VOLUME))
}

/// The quietest and the loudest level the menu's 10 to 100 % are kept as (`dualsense::volume`).
const CHOSEN: [f32; 2] = [64.0, 100.0];

/// How much of the sound's own level is played. The controller's volume alone is not heard to change on every one of them over USB (issue 1371), so
/// what it is given gets quieter as well: 50 % is half as high, 10 % a tenth. As the console has it unless something is chosen.
fn share(chosen: Option<f32>) -> f32 {
    chosen.filter(|v| v.is_finite()).map_or(1.0, |v| (v.clamp(CHOSEN[0], CHOSEN[1]) - 60.0) / 40.0)
}

/// The report's audio fields for `audio`, in `e`: the part of the output
/// report both transports share. `volume` is the speaker's.
pub(super) fn set_report(e: &mut [u8], audio: Audio, volume: u8) {
    match audio {
        Audio::Untouched => {}
        Audio::Speaker => {
            e[0] |= ENABLE_AUDIO_CONTROL | ENABLE_SPEAKER_VOLUME;
            e[5] = volume;
            e[7] = (e[7] & !0x30) | PATH_SPEAKER;
        }
        Audio::Restored => {
            e[0] |= ENABLE_AUDIO_CONTROL;
            e[7] &= !0x30;
        }
    }
}

/// At the mixer's output step: whether `group` is `Pad`.
pub(super) fn is_pad(group: usize) -> bool {
    group != 0 && GROUP.load(Ordering::Relaxed) == group
}

/// The title mixes some of the pad's sounds on mono buses of their own, which
/// never take selector 6. Their indices among the mix groups (u16 globals):
///
/// - the police radio heard directly (`ScannerFE`), which sends to the one
///   heard from a place (`ScannerPos`, made at `0x145cb2830`);
/// - a voice from the phone (`HdSt`, made at `0x145cb2ec0`), where the routing
///   sends selector 0x5a beside that voice's own group (`0x144de6f74`).
///
/// The instructions that store the last two are compared before they are used.
const SCANNER_DIRECT_ID: usize = 0xaa3_692e;
const SCANNER_ID: usize = 0xaa3_6930;
const HANDSET_ID: usize = 0xaa3_693e;
const SCANNER_STORE: usize = 0x5cb_288f;
const SCANNER_STORE_BYTES: [u8; 7] = [0x66, 0x89, 0x05, 0x9a, 0x40, 0xd8, 0x04];
const HANDSET_STORE: usize = 0x5cb_2f18;
const HANDSET_STORE_BYTES: [u8; 7] = [0x66, 0x89, 0x05, 0x1f, 0x3a, 0xd8, 0x04];
/// The routing's selector for a voice from the phone.
const HANDSET_SELECTOR: u32 = 0x5a;
/// Other buses, only named in the log: the eight for processed speech (which
/// send to the police radio) and public announcements.
const SPEECH_IDS: usize = 0xaa3_4696;
const ANNOUNCEMENTS_ID: usize = 0xaa3_6940;
static BUSES_READY: AtomicBool = AtomicBool::new(false);

/// A bus the pad's speaker plays, or one the log names.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Bus {
    RadioDirect,
    Radio,
    Handset,
    Speech(u8),
    Announcements,
}

/// The group index stored at `rva`; `None` until the title makes the group.
unsafe fn group_id(base: usize, rva: usize) -> Option<u16> {
    // SAFETY: a global of the mapped image.
    let id = unsafe { std::ptr::read_volatile((base + rva) as *const u16) };
    (id != 0 && id != 0xffff).then_some(id)
}

/// Which of the buses `group` is.
///
/// # Safety
/// The title's image is mapped at `base`, and its mixer runs.
pub(super) unsafe fn bus(base: usize, group: usize) -> Option<Bus> {
    if !BUSES_READY.load(Ordering::Relaxed) {
        return None;
    }
    // SAFETY: the image's globals; the manager and its groups live while its
    // mixer runs.
    unsafe {
        let manager = std::ptr::read_volatile((base + MANAGER) as *const usize);
        if manager == 0 {
            return None;
        }
        let groups = std::ptr::read_volatile((manager + GROUPS) as *const usize);
        let mine = u16::try_from(index(group, groups)?).ok()?;
        let is = |rva| group_id(base, rva) == Some(mine);
        if is(SCANNER_ID) {
            Some(Bus::Radio)
        } else if is(SCANNER_DIRECT_ID) {
            Some(Bus::RadioDirect)
        } else if is(HANDSET_ID) {
            Some(Bus::Handset)
        } else if is(ANNOUNCEMENTS_ID) {
            Some(Bus::Announcements)
        } else {
            (0..8u8).find(|&n| is(SPEECH_IDS + 2 * usize::from(n))).map(Bus::Speech)
        }
    }
}

/// One mixer frame put together from several buses: each adds its samples,
/// and the frame goes out with the last of them, or before a bus adds to it
/// a second time (the last was skipped).
struct Gather {
    frame: [f32; FRAME],
    seen: u8,
}

impl Gather {
    const fn new() -> Gather {
        Gather { frame: [0.0; FRAME], seen: 0 }
    }

    /// Adds `samples` of bus number `from`; a whole frame to play, if this
    /// begins the next or is `last`.
    fn add(&mut self, from: u8, samples: &[f32], last: bool) -> [Option<[f32; FRAME]>; 2] {
        let before = (self.seen & (1 << from) != 0).then(|| self.take());
        for (sum, &s) in self.frame.iter_mut().zip(samples) {
            *sum += if s.is_finite() { s } else { 0.0 };
        }
        self.seen |= 1 << from;
        [before, last.then(|| self.take())]
    }

    fn take(&mut self) -> [f32; FRAME] {
        self.seen = 0;
        std::mem::replace(&mut self.frame, [0.0; FRAME])
    }
}

static RADIO: Mutex<Gather> = Mutex::new(Gather::new());
/// The police radio's samples from the mixer to the player.
static SCANNER: Mutex<VecDeque<f32>> = Mutex::new(VecDeque::new());
/// And a call's: the speech buses, then the phone's own ([`Bus::Handset`]), each
/// in a ring of its own. Every line of a call takes the next bus, and the one
/// before goes on for a while with silence, or with the end of its line: in one
/// ring their frames would stand in turns, a voice cut into pieces of 5 ms.
static CALL: [Mutex<VecDeque<f32>>; 9] = [const { Mutex::new(VecDeque::new()) }; 9];

/// Every stream for the pad's speaker.
fn rings() -> [&'static Mutex<VecDeque<f32>>; 11] {
    std::array::from_fn(|n| match n {
        0 => &RING,
        1 => &SCANNER,
        n => &CALL[n - 2],
    })
}

/// Notes that a sound came from stream `from`: only a flag, on the mixer's
/// thread. One load once it is set.
fn heard(from: u8, samples: &[f32]) {
    if HEARD.load(Ordering::Relaxed) & from == 0 && samples.iter().any(|s| s.abs() > 0.001) {
        HEARD.fetch_or(from, Ordering::Relaxed);
    }
}

/// Says in the log, once each, which streams have had a sound: on the
/// player's thread.
pub(super) fn tell_first_sounds() {
    static TOLD: AtomicU8 = AtomicU8::new(0);
    let heard = HEARD.load(Ordering::Relaxed);
    let new = heard & !TOLD.fetch_or(heard, Ordering::Relaxed);
    for (from, what) in [(FROM_PAD, "phone"), (FROM_RADIO, "police radio"), (FROM_HANDSET, "phone voice")] {
        if new & from != 0 {
            tracing::info!(controller_only = !both(), "controller speaker: first {what} sound for the pad's speaker");
        }
    }
}

/// Takes a bus's frame for the pad's speaker, at the gain the title's send to
/// `Pad` has (2), and leaves silence for the groups that read the bus after
/// this step: the main output. Only while [`routed`]; the setting's "both"
/// leaves the bus as it is.
///
/// # Safety
/// `group` is the bus `which`, in its output step.
pub(super) unsafe fn take_bus(group: usize, which: Bus) {
    if !routed() {
        return;
    }
    let phone = || PHONE_ROUTED.load(Ordering::Relaxed) != 0;
    let wanted = match which {
        Bus::RadioDirect | Bus::Radio => options::on(ControllerOption::CopScanner),
        Bus::Handset => phone(),
        // A line over the phone: its bus holds the one at the other end, and
        // is silent while the player's character speaks, whom the title plays
        // in the world.
        Bus::Speech(n) => phone() && phone::on_slot(n),
        Bus::Announcements => false,
    };
    if !wanted {
        return;
    }
    // SAFETY: the group's first channel buffer, of FRAME floats, this
    // frame's own until the groups after it are mixed.
    let samples = unsafe {
        if *((group + GROUP_CHANNELS) as *const u32) == 0 {
            return;
        }
        let samples = *((group + GROUP_BUFFERS) as *const *mut f32);
        if samples.is_null() {
            return;
        }
        std::slice::from_raw_parts_mut(samples, FRAME)
    };
    let both = both();
    match which {
        Bus::RadioDirect | Bus::Radio => {
            heard(FROM_RADIO, samples);
            let last = which == Bus::Radio;
            // With the buses left as they are, the last holds the first's.
            if last || !both {
                for frame in lock(&RADIO).add(u8::from(last), samples, last).into_iter().flatten() {
                    push(&SCANNER, &frame, 2.0);
                }
            }
        }
        Bus::Handset => {
            heard(FROM_HANDSET, samples);
            push(&CALL[8], samples, 2.0);
        }
        Bus::Speech(n) => {
            heard(FROM_HANDSET, samples);
            push(&CALL[usize::from(n & 7)], samples, 1.5);
        }
        Bus::Announcements => return,
    }
    if !both {
        samples.fill(0.0);
    }
}

/// `DARNER_DS_SPEAKER_GAIN_DB`: the speaker's level on top of the title's.
fn extra_gain() -> f32 {
    static GAIN: OnceLock<f32> = OnceLock::new();
    *GAIN.get_or_init(|| {
        let db = std::env::var("DARNER_DS_SPEAKER_GAIN_DB").ok().and_then(|v| v.trim().parse::<f32>().ok());
        10f32.powf(db.filter(|db| db.is_finite()).unwrap_or(0.0).clamp(-24.0, 24.0) / 20.0)
    })
}

/// Adds a mixer frame to `ring`; silence into an empty ring is left out, and
/// the oldest samples go past [`BACKLOG`]. The level is held in
/// [`drain_into`], over the whole mix. A ring that begins while others wait
/// is first filled up to theirs, so that it is taken from at the same pace: it
/// would run empty between the mixer's bursts, a gap in its sound each time.
fn push(ring: &Mutex<VecDeque<f32>>, samples: &[f32], gain: f32) {
    if samples.iter().all(|&s| s == 0.0) && lock(ring).is_empty() {
        return;
    }
    // One lock at a time: the player holds all of them at once.
    let waiting = if lock(ring).is_empty() { queued() } else { 0 };
    let mut ring = lock(ring);
    if ring.is_empty() {
        ring.resize(waiting.min(BACKLOG - FRAME), 0.0);
    }
    let gain = gain * extra_gain();
    ring.extend(samples.iter().map(|&s| if s.is_finite() { s * gain } else { 0.0 }));
    let over = ring.len().saturating_sub(BACKLOG);
    ring.drain(..over);
}

/// Keeps the mix within -1..1 by turning it down around its peaks and back up
/// over some 80 ms, where cutting the peaks off is heard as crackling.
struct Limiter {
    level: f32,
}

impl Limiter {
    const MOST: f32 = 0.97;
    /// Per sample at 48 kHz.
    const RELEASE: f32 = 1.0 / (48_000.0 * 0.08);

    const fn new() -> Limiter {
        Limiter { level: 1.0 }
    }

    /// How many samples were over.
    fn hold(&mut self, samples: &mut [f32]) -> u32 {
        let mut over = 0;
        for s in samples {
            let peak = s.abs();
            self.level += (1.0 - self.level) * Self::RELEASE;
            if peak * self.level > Self::MOST {
                self.level = Self::MOST / peak;
            }
            over += u32::from(peak > 1.0);
            *s *= self.level;
        }
        over
    }
}

static LIMITER: Mutex<Limiter> = Mutex::new(Limiter::new());
/// Samples over full scale before the limiter, and the times a stream gave
/// less than asked while another went on, since [`trouble`] was last asked.
static OVER: AtomicU32 = AtomicU32::new(0);
static GAPS: AtomicU32 = AtomicU32::new(0);

/// Samples that were over full scale, and gaps in one of the streams, since
/// the last time: for the log.
pub(super) fn trouble() -> (u32, u32) {
    (OVER.swap(0, Ordering::Relaxed), GAPS.swap(0, Ordering::Relaxed))
}

/// Copies `Pad`'s frame (channel 1) into its ring, while routed.
///
/// # Safety
/// `group` is `Pad`, in its output step.
pub(super) unsafe fn take(group: usize) {
    if !routed() {
        return;
    }
    // SAFETY: the group's first channel buffer, of FRAME floats.
    let samples = unsafe {
        if *((group + GROUP_CHANNELS) as *const u32) == 0 {
            return;
        }
        let samples = *((group + GROUP_BUFFERS) as *const *const f32);
        if samples.is_null() {
            return;
        }
        std::slice::from_raw_parts(samples, FRAME)
    };
    heard(FROM_PAD, samples);
    push(&RING, samples, 1.0);
}

/// Fills `out` with the oldest samples of every stream, mixed and as loud as
/// the player chose, as far as there are: how many.
pub(super) fn drain_into(out: &mut [f32]) -> usize {
    let mut held = rings().map(|ring| lock(ring));
    let (most, gaps) = mix(held.each_mut().map(|ring| &mut **ring), out);
    drop(held);
    GAPS.fetch_add(gaps, Ordering::Relaxed);
    OVER.fetch_add(lock(&LIMITER).hold(&mut out[..most]), Ordering::Relaxed);
    // (Behind the limiter: quieter peaks would be turned down less, and a loud call stay nearly as loud.)
    quieter(&mut out[..most], share(options::chosen(ControllerOption::SpeakerVolume)));
    most
}

fn quieter(samples: &mut [f32], share: f32) {
    if share < 1.0 {
        samples.iter_mut().for_each(|s| *s *= share);
    }
}

/// The most that a stream gave, and how many gave some but less than that.
fn mix<const N: usize>(rings: [&mut VecDeque<f32>; N], out: &mut [f32]) -> (usize, u32) {
    out.fill(0.0);
    let mut given = [0; N];
    for (ring, given) in rings.into_iter().zip(&mut given) {
        *given = out.len().min(ring.len());
        for (slot, s) in out.iter_mut().zip(ring.drain(..*given)) {
            *slot += s;
        }
    }
    let most = given.into_iter().max().unwrap_or(0);
    (most, given.into_iter().filter(|&n| n > 0 && n < most).count() as u32)
}

/// Samples waiting.
pub(super) fn queued() -> usize {
    rings().map(|ring| lock(ring).len()).into_iter().max().unwrap_or(0)
}

#[cfg(test)]
pub(super) fn push_for_test(samples: &[f32]) {
    push(&RING, samples, 1.0);
}

/// Whether nothing waiting is louder than `floor`.
pub(super) fn silent(floor: f32) -> bool {
    rings().iter().all(|ring| lock(ring).iter().all(|s| s.abs() <= floor))
}

/// Drops the oldest samples so that `n` fewer wait (the mixer's clock ahead
/// of the pad's).
pub(super) fn drop_oldest(n: usize) {
    if n == 0 {
        return;
    }
    let keep = queued().saturating_sub(n);
    for ring in rings() {
        let mut ring = lock(ring);
        let over = ring.len().saturating_sub(keep);
        ring.drain(..over);
    }
}

/// Whether the title has the `Pad` group: the pad's stream then runs for the
/// speaker even while the title's vibration setting mutes the haptics.
pub(super) fn available() -> bool {
    #[cfg(test)]
    if TESTED.load(Ordering::Acquire) {
        return true;
    }
    INSTALLED.load(Ordering::Acquire) && GROUP_ID.load(Ordering::Acquire) >= 0
}

/// Set by the tests, which have no title.
#[cfg(test)]
static TESTED: AtomicBool = AtomicBool::new(false);

/// Held by the tests of any module that own the speaker or route to it.
#[cfg(test)]
pub(super) static ROUTING: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(super) fn test(on: bool) {
    TESTED.store(on, Ordering::Release);
}

/// How many frames to take when both streams come from the same mixer
/// frames: together, and one alone only while the other has none.
pub(super) fn together(haptics: usize, speaker: usize) -> usize {
    match (haptics, speaker) {
        (n, 0) | (0, n) => n,
        (h, s) => h.min(s),
    }
}

/// Puts `samples` on channel 2, the pad's speaker, of `out` (interleaved,
/// `channels` channels).
pub(super) fn interleave(samples: &[f32], channels: usize, out: &mut [f32]) {
    if channels < 4 {
        return;
    }
    for (&s, o) in samples.iter().zip(out.chunks_exact_mut(channels)) {
        o[1] = s;
    }
}

/// Which speech buses hold a line spoken over the phone.
///
/// A scripted line plays as several voices that start together: one on a
/// speech bus of its own (selectors 0x6b to 0x72) and others in the world's
/// dialogue (12 and 13), of which the title turns up the one that fits: in a
/// call the world's for the player's character and the bus for the other end,
/// as for a message on the voicemail. A line of the police radio has a voice of
/// selector 15 or 21 beside it. The voices do not name their line, but lines
/// start in the order they were made ready.
mod phone {
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::time::{Duration, Instant};

    use super::lines::read;
    use super::lock;

    const SLOTS: std::ops::RangeInclusive<u32> = 0x6b..=0x72;
    /// Voices that start this close together are one line's.
    const TOGETHER: Duration = Duration::from_millis(4);
    /// A voice not routed for so long is over.
    const GONE: Duration = Duration::from_millis(150);
    /// A line made ready waits no longer than this for its voices.
    const STALE: Duration = Duration::from_secs(120);
    /// With nothing spoken for so long, what was left of a talk is dropped
    /// when the next one is made ready.
    const PAUSE: Duration = Duration::from_secs(6);
    /// Lines made ready this close together are one talk's.
    const BATCH: Duration = Duration::from_secs(1);

    struct Line {
        sound: usize,
        by_phone: bool,
        at: Instant,
    }

    struct Voice {
        selector: u32,
        began: Instant,
        seen: Instant,
        /// Told from here on: over the phone or not.
        known: Option<bool>,
        /// The sound of the line it names, when it does.
        sound: Option<usize>,
    }

    pub(super) struct Phone {
        lines: VecDeque<Line>,
        voices: BTreeMap<usize, Voice>,
        spoken: Option<Instant>,
        /// The line spoken last: its voice on a bus, the selector, whose.
        last: Option<(usize, u32, bool)>,
        /// Per speech bus: it holds a line over the phone.
        pub(super) slots: [bool; 8],
    }

    pub(super) static PHONE: Mutex<Phone> = Mutex::new(Phone::new());
    /// [`Phone::slots`] as a bit each, for the mixer: it must not wait for
    /// [`PHONE`].
    static ON_PHONE: AtomicU8 = AtomicU8::new(0);

    /// Whether speech bus `n` holds a line over the phone.
    pub(super) fn on_slot(n: u8) -> bool {
        ON_PHONE.load(Ordering::Acquire) & (1 << (n & 7)) != 0
    }

    /// The speech buses of `bits` hold lines over the phone.
    #[cfg(test)]
    pub(super) fn hold(bits: u8) {
        ON_PHONE.store(bits, Ordering::Release);
    }

    fn publish(phone: &Phone) {
        let bits = phone.slots.iter().enumerate().fold(0, |bits, (n, &on)| bits | u8::from(on) << n);
        ON_PHONE.store(bits, Ordering::Release);
    }

    /// Forgets every line and voice.
    pub(super) fn reset() {
        let mut phone = lock(&PHONE);
        *phone = Phone::new();
        publish(&phone);
    }

    pub(super) fn slot(selector: u32) -> bool {
        SLOTS.contains(&selector)
    }

    pub(super) fn watched(selector: u32) -> bool {
        slot(selector) || matches!(selector, 15 | 21)
    }

    /// What is read of a voice's settings, and where they name the voice
    /// itself: they are a copy, at one place for all.
    const SETTINGS: usize = 0x5e0;
    const VOICE: usize = 0x548;

    /// The sound of `sounds` that the voice's settings name.
    fn named(settings: &[u8; SETTINGS], sounds: &[usize]) -> Option<usize> {
        const SOUND: usize = 0x2c0;
        settings.as_chunks::<8>().0.iter().find_map(|word| {
            let word = usize::from_le_bytes(*word);
            sounds.iter().copied().find(|&sound| (sound..sound + SOUND).contains(&word))
        })
    }

    /// A voice in the routing, with its settings: read once, before the lock.
    pub(super) fn routed(settings: usize, selector: u32) {
        let Some(settings) = read::<SETTINGS>(settings) else {
            return;
        };
        let voice = usize::from_le_bytes(settings[VOICE..VOICE + 8].try_into().unwrap_or_default());
        let mut phone = lock(&PHONE);
        phone.voice(voice, selector, Instant::now(), |sounds| named(&settings, sounds));
        publish(&phone);
    }

    impl Phone {
        pub(super) const fn new() -> Phone {
            Phone { lines: VecDeque::new(), voices: BTreeMap::new(), spoken: None, last: None, slots: [false; 8] }
        }

        /// A line was made ready.
        pub(super) fn line(&mut self, sound: usize, by_phone: bool, now: Instant) {
            let fresh = self.lines.back().is_none_or(|last| now - last.at > BATCH);
            if fresh && self.spoken.is_none_or(|at| now - at > PAUSE) {
                // A call may be quiet for so long between two of its lines.
                self.lines.retain(|line| by_phone && line.by_phone);
            }
            self.lines.retain(|line| now - line.at < STALE && line.sound != sound);
            if by_phone {
                // People in the street have many lines made ready at once and
                // speak few of them: what they left is not what the call says.
                self.lines.retain(|line| line.by_phone || now - line.at < BATCH);
            }
            self.lines.push_back(Line { sound, by_phone, at: now });
        }

        /// Whether the voice is one of a line over the phone, once that is told.
        pub(super) fn voice(
            &mut self,
            voice: usize,
            selector: u32,
            now: Instant,
            named: impl FnOnce(&[usize]) -> Option<usize>,
        ) -> bool {
            if slot(selector) {
                self.spoken = Some(now);
            }
            let known = self.voices.get_mut(&voice).filter(|v| v.selector == selector && now - v.seen < GONE).map(|v| {
                v.seen = now;
                (v.began, v.known)
            });
            let began = match known {
                Some((_, Some(by_phone))) => return by_phone,
                Some((began, None)) => began,
                None => {
                    self.voices.retain(|_, v| now - v.seen < GONE);
                    let sound = if slot(selector) {
                        self.slots[(selector - SLOTS.start()) as usize] = self.phones(selector);
                        let sounds: Vec<usize> = self.lines.iter().map(|line| line.sound).collect();
                        (!sounds.is_empty()).then(|| named(&sounds)).flatten()
                    } else {
                        None
                    };
                    self.voices.insert(voice, Voice { selector, began: now, seen: now, known: None, sound });
                    return false;
                }
            };
            // The voices that start with it are all here by its second turn.
            if !slot(selector) || now - began < TOGETHER {
                return false;
            }
            let beside = |v: &Voice| v.began.max(began) - v.began.min(began) < TOGETHER;
            let radio = self.voices.values().any(|v| matches!(v.selector, 15 | 21) && beside(v));
            // The same voice on the same bus again, with no line between: the
            // game was paused. Each line takes the next bus.
            let resumed = self.last.filter(|&(who, on, _)| (who, on) == (voice, selector));
            // Two voices that start on one bus together are one line's.
            let twin = self.voices.iter().find_map(|(&who, v)| v.known.filter(|_| who != voice && v.selector == selector && beside(v)));
            let by_phone = if let Some((.., by_phone)) = resumed {
                by_phone
            } else if let Some(by_phone) = twin {
                by_phone
            } else if radio {
                false
            } else {
                let sound = self.voices[&voice].sound;
                let at = sound.and_then(|s| self.lines.iter().position(|line| line.sound == s)).unwrap_or(0);
                let line = self.lines.drain(..(at + 1).min(self.lines.len())).next_back();
                let by_phone = line.as_ref().is_some_and(|line| line.by_phone);
                self.last = Some((voice, selector, by_phone));
                by_phone
            };
            if let Some(v) = self.voices.get_mut(&voice) {
                v.known = Some(by_phone);
            }
            self.slots[(selector - SLOTS.start()) as usize] = by_phone || self.phones(selector);
            by_phone
        }

        /// Whether a voice over the phone is still heard on that bus. A bus can
        /// get another line's voice meanwhile, the police radio's above all,
        /// which is silent there: the title turns up the one beside it. The call
        /// goes on where it was. (Voices that are over were dropped before.)
        fn phones(&self, selector: u32) -> bool {
            self.voices.values().any(|v| v.selector == selector && v.known == Some(true))
        }
    }
}

/// Tells of each spoken line, when it is made ready, whether it is one over
/// the phone.
mod lines {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use super::lock;

    /// `aud_speech_line_play_q(line, params)` (`darner-game`'s `Speech`).
    const LINE_PLAY: usize = 0x1aa_9bb0;
    const LINE_PLAY_ENTRY: [u8; 6] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55];

    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    /// # Safety
    /// The caller's of [`super::install`].
    pub(super) unsafe fn install(base: usize, size: usize) {
        if LINE_PLAY + LINE_PLAY_ENTRY.len() > size {
            return;
        }
        // SAFETY: the caller's; the detour compares the entry first.
        match unsafe { darner_loader::detour(base + LINE_PLAY, &LINE_PLAY_ENTRY, &[], play_gate as *const () as usize, &ORIGINAL) } {
            Ok(()) => {}
            Err(error) => tracing::warn!(%error, "controller speaker: spoken lines are not followed; the other end of a call stays on the main output"),
        }
    }

    /// The detour's entry: [`play`], or the function itself unless
    /// [`super::ARMED`].
    #[unsafe(naked)]
    pub(super) extern "system" fn play_gate() {
        core::arch::naked_asm!(
            "cmp dword ptr [rip + {armed}], 0",
            "je 2f",
            "jmp {play}",
            "2:",
            "jmp qword ptr [rip + {original}]",
            armed = sym super::ARMED,
            play = sym play,
            original = sym ORIGINAL,
        )
    }

    /// Copies from our own process, failing rather than faulting on memory
    /// the title has let go.
    pub(super) fn read<const N: usize>(at: usize) -> Option<[u8; N]> {
        use windows_sys::Win32::System::{Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess};
        let mut out = [0; N];
        let mut got = 0;
        // SAFETY: room for `N` bytes.
        (at != 0
            && unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const _, out.as_mut_ptr().cast(), N, &mut got) } != 0
            && got == N)
            .then_some(out)
    }

    fn pointer(at: usize) -> usize {
        read::<8>(at).map_or(0, usize::from_le_bytes)
    }

    fn text(at: usize) -> String {
        let bytes: Vec<u8> = (0..64).map_while(|i| read::<1>(at + i).map(|b| b[0]).filter(|&b| b != 0)).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// The routes of a line over the phone: calls with most messages, and one
    /// message that has its own.
    const PHONE_ROUTES: [u32; 2] = [0x8_77b9, 0x8_5456];

    /// Whether a line is one over the phone. Face to face it has no route; an
    /// alarm's or a recording's is another one, and those are the world's. A
    /// route not known is the phone's when the line is named for a call or a
    /// message.
    fn over_the_phone(route: u32, name: impl FnOnce() -> String) -> bool {
        route != u32::MAX && (PHONE_ROUTES.contains(&route) || name().split('_').any(|part| matches!(part, "VM" | "CALL")))
    }

    /// A line has its sound: its voices are told by whether it is one over
    /// the phone.
    pub(super) fn made_ready(phone: &Mutex<super::phone::Phone>, sound: usize, route: u32, name: impl FnOnce() -> String) -> bool {
        let by_phone = over_the_phone(route, name);
        lock(phone).line(sound, by_phone, Instant::now());
        by_phone
    }

    extern "system" fn play(line: usize, params: usize) -> u64 {
        // SAFETY: the function as it was.
        let original: extern "system" fn(usize, usize) -> u64 = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
        // It is asked again each frame until the line is loaded: told once
        // it has its sound.
        let before = pointer(line + 24);
        let result = original(line, params);
        let sound = pointer(line + 24);
        if sound == 0 || sound == before {
            return result;
        }
        let route = read::<4>(params + 96).map_or(0, u32::from_le_bytes);
        let about = pointer(line + 48);
        let _by_phone = made_ready(&super::phone::PHONE, sound, route, || text(pointer(about + 8)));
        // Only the log has an end: the lines are followed for as long as the
        // game runs.
        result
    }

}


#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: u128) -> Container {
        Container::new(id).unwrap()
    }

    /// One wired DualSense with nothing in its jack that took its report, or
    /// what of it is asked for: until dropped, with nothing else routing.
    struct Pad(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

    impl Pad {
        const ID: u64 = 70;

        /// The device it is.
        fn device() -> Container {
            device(1)
        }

        fn new(jack: Option<bool>, path: bool) -> Pad {
            let pad = Pad(lock(&ROUTING));
            test(true);
            own(Some(Self::ID), Some(Self::device()));
            if let Some(jack) = jack {
                headphones(Self::ID, jack);
            }
            path_set(Self::ID, path);
            pad
        }
    }

    impl Drop for Pad {
        fn drop(&mut self) {
            route(None);
            own(None, None);
            test(false);
        }
    }

    fn hooks() -> [u32; 3] {
        [&ARMED, &ROUTED, &PHONE_ROUTED].map(|flag| flag.load(Ordering::Relaxed))
    }

    #[test]
    fn the_sites_line_up() {
        // The pan send starts `cmp ecx, -1; je` (no group, no send).
        assert_eq!(PAN_SEND_ENTRY[..4], [0x83, 0xf9, 0xff, 0x74]);
        // The calls' displacements name the functions they call.
        let target = |site: usize, bytes: &[u8]| {
            (site + 5).wrapping_add_signed(i32::from_le_bytes(bytes[1..5].try_into().unwrap()) as isize)
        };
        assert_eq!(target(MAKERS_CALL, &MAKERS_CALL_BYTES), PAD_HAPTICS_MAKER);
        assert_eq!(target(LOOKUP_CALL, &LOOKUP_CALL_BYTES), LOOKUP);
        let je = (SELECTOR_6 + 6).wrapping_add_signed(i32::from_le_bytes(SELECTOR_6_BYTES[2..].try_into().unwrap()) as isize);
        assert_eq!(je, SELECTOR_6_CASE);
    }

    #[test]
    fn group_indices_as_the_title_counts_them() {
        assert_eq!(index(0x1000 + 3 * GROUP_SIZE, 0x1000), Some(3));
        assert_eq!(index(0x1000, 0x1000), Some(0));
        assert_eq!(index(0x1001, 0x1000), None);
        assert_eq!(index(0x800, 0x1000), None);
        assert_eq!(index(0x1000, 0), None);
    }

    #[test]
    fn the_fallback_stub_fits_a_slot_and_picks_the_selector() {
        let code = fallback_stub();
        assert!(code.len() <= 48);
        assert_eq!(code[..2], [0x50, 0x9c]);
        assert_eq!(code[code.len() - 3..], [0x9d, 0x58, 0xc3]);
        // `je` skips exactly the `mov edi, 6`, right before the end. Not
        // searched for: PHONE_ROUTED's address is in the code and can have any byte.
        let je = code.len() - 10;
        assert_eq!(code[je..je + 7], [0x74, 5, 0xbf, 0x06, 0, 0, 0]);
    }

    #[test]
    fn report_fields() {
        let mut e = [0u8; 47];
        e[0] = 0x0d;
        e[10] = 0x21;
        set_report(&mut e, Audio::Speaker, SPEAKER_VOLUME);
        assert_eq!((e[0], e[5], e[7], e[10]), (0x0d | 0xa0, 0x64, 0x30, 0x21));
        set_report(&mut e, Audio::Speaker, QUIETEST);
        assert_eq!((e[0], e[5], e[7]), (0x0d | 0xa0, 0x40, 0x30));
        set_report(&mut e, Audio::Restored, SPEAKER_VOLUME);
        assert_eq!(e[7] & 0x30, 0);
        assert_eq!(e[0] & 0x80, 0x80);
        // Untouched: the pad's audio as SDL and the pad have it.
        let mut e = [0u8; 47];
        set_report(&mut e, Audio::Untouched, SPEAKER_VOLUME);
        assert!(e.iter().all(|&b| b == 0));
    }

    #[test]
    fn the_volume_is_the_consoles_unless_chosen_and_never_silent_or_louder() {
        assert_eq!(volume_of(None), 0x64);
        for (chosen, level) in [(64.0, 64), (80.0, 80), (100.0, 0x64)] {
            assert_eq!(volume_of(Some(chosen)), level);
        }
        for (out, kept) in [(-1.0, QUIETEST), (0.0, QUIETEST), (255.0, 0x64), (1e9, 0x64)] {
            assert_eq!(volume_of(Some(out)), kept);
        }
    }

    #[test]
    fn the_sound_itself_gets_quieter_with_the_volume() {
        // As the menu's steps are kept: 60 and four tenths of the per cent.
        for percent in (10..=100u8).step_by(10) {
            let share = share(Some(60.0 + f32::from(percent) * 0.4));
            assert!((share - f32::from(percent) / 100.0).abs() < 1e-5, "{percent} %: {share}");
        }
        assert_eq!([None, Some(100.0), Some(f32::NAN), Some(1e9)].map(share), [1.0; 4], "never louder than the console's");
        assert!((share(Some(0.0)) - 0.1).abs() < 1e-5, "never silent");
        let mut samples = [0.8, -0.4, 0.0];
        quieter(&mut samples, 1.0);
        assert_eq!(samples, [0.8, -0.4, 0.0], "untouched unless chosen");
        quieter(&mut samples, 0.5);
        assert_eq!(samples, [0.4, -0.2, 0.0]);
    }

    #[test]
    fn what_the_controller_is_given_is_as_loud_as_chosen() {
        let _routing = ROUTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let played = |chosen: Option<f32>| {
            options::set(ControllerOption::SpeakerVolume, chosen);
            drop_oldest(queued());
            push_for_test(&[0.5; 64]);
            let mut out = [0.0; 64];
            assert_eq!(drain_into(&mut out), 64);
            options::set(ControllerOption::SpeakerVolume, None);
            out[63]
        };
        assert!((played(None) - 0.5).abs() < 0.01);
        assert!((played(Some(64.0)) - 0.05).abs() < 0.001, "10 %");
    }

    #[test]
    fn the_buses_indices_are_where_their_makers_store_them() {
        for (store, bytes, id) in
            [(SCANNER_STORE, SCANNER_STORE_BYTES, SCANNER_ID), (HANDSET_STORE, HANDSET_STORE_BYTES, HANDSET_ID)]
        {
            let at = i32::from_le_bytes(bytes[3..].try_into().unwrap());
            assert_eq!((store + bytes.len()).wrapping_add_signed(at as isize), id);
        }
    }

    #[test]
    fn buses_gather_into_one_frame() {
        let (a, b) = ([0.25f32; FRAME], [0.5f32; FRAME]);
        let mut g = Gather::new();
        // The first, then the last: one frame, both in it.
        assert_eq!(g.add(0, &a, false), [None, None]);
        let [before, whole] = g.add(1, &b, true);
        assert!(before.is_none() && whole.unwrap().iter().all(|&s| s == 0.75));
        // The last was skipped: its frame goes out before the next begins.
        assert_eq!(g.add(0, &a, false), [None, None]);
        let [before, whole] = g.add(0, &b, false);
        assert!(whole.is_none() && before.unwrap().iter().all(|&s| s == 0.25));
        // The last alone.
        g.take();
        assert!(g.add(1, &b, true)[1].unwrap().iter().all(|&s| s == 0.5));
    }

    /// An alarm or a recording has a route too, and is not the phone's.
    #[test]
    fn a_line_over_the_phone_is_told_by_its_route() {
        let phone = std::sync::Mutex::new(phone::Phone::new());
        let told = |route: u32, name: &str| lines::made_ready(&phone, 0x1000, route, || name.to_owned());
        assert!(told(0x8_77b9, "PSUM_X_MEET_1"));
        assert!(told(0x8_5456, "FLOW_X_VM_1"));
        assert!(told(0x1234, "FLOW_X_VM_1") && told(0x1234, "X_CALL_Y_1"));
        assert!(!told(0x8_002a, "X_ALARM_START_1") && !told(0x8_44d9, "X_RECORDING_1"));
        assert!(!told(u32::MAX, "X_CALL_Y_1"));
    }

    #[test]
    fn the_mute_button_mutes_only_once_chosen_and_starts_unmuted() {
        let choose = |option, value| options::set(option, value);
        mute_pressed();
        assert!(!muted());
        choose(ControllerOption::MuteButton, Some(1.0));
        assert!(!muted());
        mute_pressed();
        assert!(muted());
        // Nothing to mute while the speaker is off.
        choose(ControllerOption::Speaker, Some(0.0));
        assert!(!muted());
        choose(ControllerOption::Speaker, None);
        // Another option, or the same choice again, leaves it muted.
        choose(ControllerOption::SpeakerVolume, None);
        choose(ControllerOption::MuteButton, Some(1.0));
        assert!(muted());
        mute_pressed();
        assert!(!muted());
        // Turned off while muted: unmuted, also when turned on again.
        mute_pressed();
        choose(ControllerOption::MuteButton, None);
        assert!(!muted());
        choose(ControllerOption::MuteButton, Some(1.0));
        assert!(!muted());
        choose(ControllerOption::MuteButton, None);
    }

    #[test]
    fn the_mute_light_is_put_out_once() {
        let mut light = None;
        let told = [false, true, true, false, false].map(|muted| {
            light = mute_light(light, muted);
            light
        });
        assert_eq!(told, [None, Some(true), Some(true), Some(false), None]);
    }

    /// A call right after people in the street who said few of the lines they
    /// had ready.
    #[test]
    fn a_call_is_told_from_the_lines_left_by_the_street() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut phone = phone::Phone::new();
        for i in 0..23 {
            phone.line(0x1_0000 + i * 0x2c0, false, at(0));
        }
        let mut who = 0;
        // A line's voice on `selector`, `twice` as two voices at once; whose it was.
        let mut say = |phone: &mut phone::Phone, selector: u32, from: u64, twice: bool| {
            who += 2;
            let mut told = [false; 2];
            for ms in (from..from + 900).step_by(15) {
                told[0] = phone.voice(who, selector, at(ms), |_| None);
                told[1] = if twice { phone.voice(who + 1, selector, at(ms), |_| None) } else { told[0] };
            }
            assert_eq!(told[0], told[1]);
            told[0]
        };
        assert!(!say(&mut phone, 109, 30_600, true) && !say(&mut phone, 110, 36_900, true));
        assert!(!say(&mut phone, 112, 45_600, false) && !say(&mut phone, 113, 49_100, true));
        // The radio, just before the call is made ready.
        for ms in (71_300..71_500).step_by(15) {
            phone.voice(500, 21, at(ms), |_| None);
            phone.voice(501, 107, at(ms), |_| None);
        }
        for i in 0..6 {
            phone.line(0x1_0000 + i * 0x2c0 * 2, true, at(71_531));
        }
        for (selector, from) in [(108, 78_700), (108, 83_900), (109, 92_500), (108, 96_200), (108, 99_900)] {
            assert!(say(&mut phone, selector, from, false), "{from}");
        }
        phone.line(0x1_0000, true, at(107_862));
        assert!(say(&mut phone, 109, 108_100, true) && say(&mut phone, 108, 111_700, false));
        // A voice that no line was made ready for is not the call's, however
        // soon after it.
        assert!(!say(&mut phone, 110, 113_000, false));
    }

    /// A call: the player, then the other end, with a
    /// police radio between them; their buses are the phone's, no other is.
    #[test]
    fn the_buses_of_a_call_are_told_from_the_radios() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut phone = phone::Phone::new();
        phone.line(0x1000, true, at(0));
        phone.line(0x2000, true, at(0));
        // Routes `voices` (who, selector) from `from` to `to`; who was the other end's at the end.
        let play = |phone: &mut phone::Phone, voices: &[(usize, u32)], from: u64, to: u64| -> Vec<bool> {
            let mut last = Vec::new();
            for ms in (from..to).step_by(15) {
                last = voices.iter().map(|&(who, selector)| phone.voice(who, selector, at(ms), |_| None)).collect();
            }
            last
        };
        // The radio has a bus too, and takes no line.
        assert_eq!(play(&mut phone, &[(2, 21), (3, 107)], 1200, 1500), [false, false]);
        assert_eq!(play(&mut phone, &[(5, 110)], 1586, 3394), [true]);
        assert_eq!(phone.slots, [false, false, false, true, false, false, false, false]);
        // The game is paused and goes on.
        assert_eq!(play(&mut phone, &[(5, 110)], 3700, 3760), [true]);
        assert_eq!(play(&mut phone, &[(10, 111)], 3769, 5577), [true]);
        // A bus is not the other end's for ever.
        assert_eq!(play(&mut phone, &[(12, 15), (13, 110)], 7000, 7300), [false, false]);
        assert_eq!(phone.slots, [false, false, false, false, true, false, false, false]);
        // A message on the voicemail; a line the voice names itself.
        phone.line(0x3000, false, at(28_000));
        phone.line(0x4000, true, at(28_000));
        for ms in [29_600, 29_615, 29_630] {
            phone.voice(14, 114, at(ms), |sounds| sounds.contains(&0x4000).then_some(0x4000));
        }
        assert!(phone.slots[7]);
        // Talk face to face leaves the next line alone.
        phone.line(0x5000, false, at(60_000));
        assert_eq!(play(&mut phone, &[(15, 107)], 61_000, 62_000), [false]);
    }

    /// The radio begins on the bus the other end is speaking on: the call stays
    /// on the pad, and the bus is free of it once that voice is over.
    #[test]
    fn a_call_stays_where_it_is_when_the_radio_begins_on_its_bus() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut phone = phone::Phone::new();
        phone.line(0x1000, true, at(0));
        phone.line(0x2000, true, at(0));
        for ms in (1000..3000).step_by(15) {
            phone.voice(5, 108, at(ms), |_| None);
            if ms >= 1600 {
                phone.voice(6, 21, at(ms), |_| None);
                assert!(!phone.voice(7, 108, at(ms), |_| None), "the radio's");
            }
            assert!(ms < 1015 || phone.slots[1], "{ms}");
        }
        // The call's voice is over, and the radio has the bus to itself.
        for ms in (3300..3600).step_by(15) {
            phone.voice(8, 15, at(ms), |_| None);
            phone.voice(9, 108, at(ms), |_| None);
        }
        assert!(!phone.slots[1]);
        // The radio took no line: the call's next one is still the call's.
        for ms in (4000..4100).step_by(15) {
            phone.voice(10, 109, at(ms), |_| None);
        }
        assert!(phone.slots[2]);
    }

    #[test]
    fn a_call_and_the_police_radio_mix() {
        let mut call = VecDeque::from(vec![0.5, 0.9, 0.1]);
        let mut radio = VecDeque::from(vec![0.25, 0.9]);
        let mut out = [9.0; 4];
        assert_eq!(mix([&mut call, &mut radio], &mut out), (3, 1));
        assert_eq!(out, [0.75, 1.8, 0.1, 0.0]);
        assert!(call.is_empty() && radio.is_empty());
    }

    #[test]
    fn a_loud_mix_is_turned_down_without_flat_peaks() {
        let wave = |level: f32| -> Vec<f32> { (0..9600).map(|i| (i as f32 * 0.05).sin() * level).collect() };
        let mut quiet = wave(0.9);
        assert_eq!(Limiter::new().hold(&mut quiet), 0);
        assert_eq!(quiet, wave(0.9));
        let mut loud = wave(2.5);
        assert!(Limiter::new().hold(&mut loud) > 0);
        assert!(loud.iter().all(|s| s.abs() <= 0.9701));
        // Once it has settled it is the same wave, only lower.
        let (was, now) = (&wave(2.5)[4800..], &loud[4800..]);
        let level = now.iter().zip(was).map(|(a, b)| a * b).sum::<f32>() / was.iter().map(|b| b * b).sum::<f32>();
        let off = now.iter().zip(was).map(|(a, b)| (a - b * level).abs()).fold(0.0, f32::max);
        let cut = was.iter().map(|b| (b.clamp(-1.0, 1.0) - b * level).abs()).fold(0.0, f32::max);
        assert!(off < 0.03 && cut > 0.3, "{off} {cut}");
    }

    #[test]
    fn the_police_radio_bus_is_silenced_only_while_the_pad_plays_it() {
        let _pad = Pad::new(Some(false), false);
        // A stand-in image: a manager with three groups, the third the bus.
        let mut samples = vec![0.25f32; FRAME];
        let mut groups = vec![0u8; GROUP_SIZE * 3];
        let at = groups.as_mut_ptr() as usize;
        let bus = at + 2 * GROUP_SIZE;
        // SAFETY: inside our own buffers.
        unsafe {
            ((bus + GROUP_CHANNELS) as *mut u32).write_unaligned(1);
            ((bus + GROUP_BUFFERS) as *mut usize).write_unaligned(samples.as_mut_ptr() as usize);
            // Not routed: left to the normal output.
            take_bus(bus, Bus::Radio);
            assert!(samples.iter().all(|&s| s == 0.25));
            route(Some(Pad::ID));
            take_bus(bus, Bus::Radio);
            assert!(samples.iter().all(|&s| s == 0.25), "the speaker is not confirmed on");
            path_set(Pad::ID, true);
            take_bus(bus, Bus::Radio);
        }
        assert!(samples.iter().all(|&s| s == 0.0));
        let taken: Vec<f32> = lock(&SCANNER).drain(..).collect();
        assert_eq!(taken.len(), FRAME);
        assert!(taken.iter().all(|&s| s == 0.5));
    }

    #[test]
    fn the_phone_and_the_radio_are_switched_apart() {
        let _pad = Pad::new(Some(false), true);
        let mut samples = vec![0.25f32; FRAME];
        let mut bus = vec![0u8; GROUP_SIZE];
        let at = bus.as_mut_ptr() as usize;
        // SAFETY: inside our own buffers.
        unsafe {
            ((at + GROUP_CHANNELS) as *mut u32).write_unaligned(1);
            ((at + GROUP_BUFFERS) as *mut usize).write_unaligned(samples.as_mut_ptr() as usize);
        }
        for (phone, radio) in [(None, None), (Some(0.0), None), (None, Some(0.0)), (Some(0.0), Some(0.0)), (Some(1.0), Some(1.0))] {
            options::set(ControllerOption::PhoneSpeaker, phone);
            options::set(ControllerOption::CopScanner, radio);
            route(Some(Pad::ID));
            assert!(routed(), "the speaker itself stays on");
            for (which, on) in [(Bus::Handset, phone != Some(0.0)), (Bus::Radio, radio != Some(0.0))] {
                samples.fill(0.25);
                // SAFETY: as above.
                unsafe { take_bus(at, which) };
                assert!(samples.iter().all(|&s| s == if on { 0.0 } else { 0.25 }), "{which:?} {phone:?} {radio:?}");
            }
        }
        options::set(ControllerOption::PhoneSpeaker, None);
        options::set(ControllerOption::CopScanner, None);
        route(None);
        assert_eq!(hooks(), [0; 3]);
        assert_eq!(queued(), 0);
    }

    /// A call's next line on the next bus, while the bus of the line before still runs, with silence or with its last word.
    #[test]
    fn the_buses_of_a_call_are_added_and_not_put_in_turns() {
        let _pad = Pad::new(Some(false), true);
        route(Some(Pad::ID));
        phone::hold(0b11);
        let mut bus = vec![0u8; GROUP_SIZE];
        let at = bus.as_mut_ptr() as usize;
        let plays = |which: Bus, level: f32| {
            let mut samples = vec![level; FRAME];
            // SAFETY: inside our own buffers.
            unsafe {
                ((at + GROUP_CHANNELS) as *mut u32).write_unaligned(1);
                ((at + GROUP_BUFFERS) as *mut usize).write_unaligned(samples.as_mut_ptr() as usize);
                take_bus(at, which);
            }
        };
        for (before, level) in [(0.0, 0.3), (0.1, 0.45)] {
            // The line before is alone at first.
            plays(Bus::Speech(0), 0.2);
            for n in 0..6 {
                plays(Bus::Speech(0), before);
                plays(Bus::Speech(1), 0.2);
                plays(Bus::Handset, 0.0);
                // (A stream that begins is one frame behind the others, and stays so: `push`.)
                assert_eq!(queued(), (n + 3) * FRAME, "as long as the mixer's frames, not twice that");
            }
            let mut out = vec![9.0; 9 * FRAME];
            assert_eq!(drain_into(&mut out), 8 * FRAME);
            // The next line comes whole, not cut up by the frames of the one before.
            for (n, want) in [0.3, before * 1.5, level, level, level, level, level, 0.3].into_iter().enumerate() {
                assert!(out[n * FRAME..][..FRAME].iter().all(|s| (s - want).abs() < 1e-5), "frame {n} after {before}: {}", out[n * FRAME]);
            }
            assert_eq!(queued(), 0);
        }
        phone::reset();
    }

    #[test]
    fn the_main_output_is_left_out_only_once_the_pad_plays() {
        assert!(pad_only(false, true));
        assert!(!pad_only(false, false));
        assert!(!pad_only(true, true));
    }

    /// Without a DualSense the hooks go straight to the title's functions.
    #[test]
    fn the_gates_are_the_titles_own_code_until_armed() {
        extern "system" fn lookup(engine: usize, selector: u32, flag: u32) -> i32 {
            engine as i32 + 10 * selector as i32 + 100 * flag as i32
        }
        let _routed = ROUTING.lock();
        LOOKUP_AT.store(lookup as *const () as usize, Ordering::Release);
        // SAFETY: the stub takes the lookup's arguments and, armed, whatever
        // is in rbx, which is only read for the selectors of voices.
        let gate: extern "system" fn(usize, u32, u32) -> i32 =
            unsafe { std::mem::transmute(group_for_voice as extern "system" fn()) };
        let phone = PHONE_ROUTED.swap(1, Ordering::Relaxed);
        let id = GROUP_ID.swap(77, Ordering::Relaxed);
        assert!(!armed());
        assert_eq!([gate(1, 6, 1), gate(2, 3, 0)], [161, 32]);
        ARMED.store(1, Ordering::Release);
        assert_eq!([gate(1, 6, 1), gate(2, 3, 0)], [77, 32]);
        ARMED.store(0, Ordering::Release);
        GROUP_ID.store(id, Ordering::Relaxed);
        PHONE_ROUTED.store(phone, Ordering::Relaxed);
        assert!(id < -1, "no group yet, and not the title's -1");
    }

    #[test]
    fn the_hooks_are_armed_while_a_pad_streams_and_the_speaker_is_on() {
        let _pad = Pad::new(Some(false), true);
        for (stream, choice, wanted) in [
            (Some(Pad::ID), None, true),
            (None, None, false),
            (Some(Pad::ID), Some(1.0), true),
            (Some(Pad::ID), Some(2.0), true),
            (Some(Pad::ID), Some(0.0), false),
            // The sound output of another pad.
            (Some(Pad::ID + 1), None, false),
        ] {
            options::set(ControllerOption::Speaker, choice);
            route(stream);
            assert_eq!(hooks(), [u32::from(wanted); 3], "{stream:?} {choice:?}");
        }
        options::set(ControllerOption::Speaker, None);
        // Headphones: nothing moves, at once and not with the player's next
        // turn.
        route(Some(Pad::ID));
        headphones(Pad::ID, true);
        assert_eq!(hooks(), [1, 0, 0]);
        route(Some(Pad::ID));
        assert_eq!(hooks(), [1, 0, 0]);
        headphones(Pad::ID, false);
        route(Some(Pad::ID));
        assert_eq!(hooks(), [1; 3]);
    }

    /// The pad's sound output is open before its first report, and its first
    /// report comes before it took ours: the main output has it until then.
    #[test]
    fn nothing_moves_until_the_pad_has_said_its_jack_and_taken_the_path() {
        let _pad = Pad::new(None, false);
        let asked = || audio(Pad::ID, Audio::Untouched, false) == Audio::Speaker;
        route(Some(Pad::ID));
        assert_eq!((asked(), hooks()), (false, [1, 0, 0]));
        headphones(Pad::ID, false);
        route(Some(Pad::ID));
        assert_eq!((asked(), hooks()), (true, [1, 0, 0]));
        assert_eq!(MAIN_TOO.load(Ordering::Relaxed), 1);
        // The report failed.
        path_set(Pad::ID, false);
        assert_eq!(hooks(), [1, 0, 0]);
        path_set(Pad::ID, true);
        assert_eq!((hooks(), MAIN_TOO.load(Ordering::Relaxed)), ([1; 3], 0));
    }

    /// The hooks are the title's own code when the pad is gone, with its
    /// sound output still open, and come back with the next connection.
    #[test]
    fn a_pad_that_goes_disarms_the_hooks_at_once() {
        let _pad = Pad::new(Some(false), true);
        route(Some(Pad::ID));
        assert_eq!(hooks(), [1; 3]);
        push_for_test(&[0.5; 8]);
        own(None, None);
        assert_eq!((hooks(), queued()), ([0; 3], 0));
        // The player's next turns, its output not ended yet.
        route(Some(Pad::ID));
        assert_eq!(hooks(), [0; 3]);
        assert_eq!((usb_owner(Pad::device()), usb_headphones(Pad::device())), (None, None));
        // Again, as another connection: nothing of the first is kept.
        own(Some(Pad::ID + 1), Some(Pad::device()));
        assert_eq!((usb_owner(Pad::device()), usb_headphones(Pad::device())), (Some(Pad::ID + 1), None));
        route(Some(Pad::ID + 1));
        assert_eq!(hooks(), [1, 0, 0]);
        headphones(Pad::ID + 1, false);
        path_set(Pad::ID + 1, true);
        route(Some(Pad::ID + 1));
        assert_eq!(hooks(), [1; 3]);
    }

    /// Another pad's reader, or one of a connection that was replaced and is
    /// still on its way out.
    #[test]
    fn only_the_owners_reader_is_heard() {
        let _pad = Pad::new(Some(false), true);
        route(Some(Pad::ID));
        let other = Pad::ID + 5;
        headphones(other, true);
        path_set(other, false);
        route(Some(Pad::ID));
        assert_eq!(hooks(), [1; 3]);
        assert_eq!(usb_headphones(Pad::device()), Some(false));
        assert_eq!(audio(other, Audio::Speaker, false), Audio::Restored);
        // Bluetooth takes over: the cable's reader has no say in it, and the
        // USB output is nobody's.
        own(Some(other), None);
        path_set(Pad::ID, true);
        headphones(Pad::ID, false);
        route(Some(other));
        assert_eq!(hooks(), [1, 0, 0]);
        assert_eq!((usb_owner(Pad::device()), usb_headphones(Pad::device())), (None, None));
        assert_eq!(audio(Pad::ID, Audio::Speaker, false), Audio::Restored);
    }

    /// Windows still lists the first pad's output when another of the same
    /// model is there: neither the second's speaker nor what is in its jack is
    /// the first output's.
    #[test]
    fn an_output_left_by_one_pad_is_not_another_pads() {
        let _pad = Pad::new(Some(false), true);
        let (stale, there) = (Pad::device(), device(2));
        let second = Pad::ID + 1;
        own(Some(second), Some(there));
        headphones(second, true);
        assert_eq!([stale, there].map(usb_owner), [None, Some(second)]);
        assert_eq!([stale, there].map(usb_headphones), [None, Some(true)]);
        headphones(second, false);
        path_set(second, true);
        route(usb_owner(stale));
        assert_eq!(hooks(), [0; 3]);
        route(usb_owner(there));
        assert_eq!(hooks(), [1; 3]);
    }

    /// The hooks were not all placed, or the title has no group.
    #[test]
    fn without_the_group_nothing_is_armed() {
        let _pad = Pad::new(Some(false), true);
        test(false);
        assert!(!available());
        route(Some(Pad::ID));
        assert_eq!(hooks(), [0; 3]);
        test(true);
    }

    /// `Pad` leaves the title its own three, and never more than one less than
    /// the places there are.
    #[test]
    fn the_group_is_made_only_beside_the_titles_own() {
        use std::sync::atomic::AtomicUsize;
        for (made, room, registered, wanted) in [
            (10, 64, 10, true),
            (60, 64, 14, true),
            // One short, of either.
            (61, 64, 10, false),
            (10, 64, 15, false),
            (63, 64, 10, false),
            (10, 64, 17, false),
            (64, 64, 18, false),
            (u32::MAX, 64, u32::MAX, false),
        ] {
            assert_eq!(has_room(made, room, registered), wanted, "{made} {room} {registered}");
        }
        assert_eq!((MAKERS_CALL + 5, TITLES_OWN), (0x1d2_dda2, 3));

        static MADE: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn make(manager: usize, _: *const u8, _: u32, _: u8, _: u8, _: i32) -> usize {
            MADE.fetch_add(1, Ordering::Relaxed);
            // Not one of the manager's groups: nothing is kept of it.
            manager
        }
        extern "system" fn register(_: usize, _: usize) {
            unreachable!("not the manager's");
        }
        static TITLES: AtomicUsize = AtomicUsize::new(0);
        extern "system" fn titles() {
            TITLES.fetch_add(1, Ordering::Relaxed);
        }
        let mut manager = vec![0u64; 0x1300 / 8];
        let at = manager.as_mut_ptr() as usize;
        // The title's own is made once whatever becomes of `Pad`: no room,
        // room, no manager, and hooks that were not all placed.
        for (n, (made, manager, calls)) in
            [(61u32, Some(at), 0), (60, Some(at), 1), (60, Some(0), 1), (60, None, 1)].into_iter().enumerate()
        {
            // SAFETY: inside our own buffer.
            unsafe {
                ((at + GROUP_ROOM) as *mut u32).write(64);
                ((at + GROUP_COUNT) as *mut u32).write(made);
                make_pad_and(manager, make, register, titles);
            }
            assert_eq!((MADE.load(Ordering::Relaxed), TITLES.load(Ordering::Relaxed)), (calls, n + 1));
        }
    }

    #[test]
    fn both_is_the_menus_choice_and_keeps_the_main_output() {
        let _pad = Pad::new(Some(false), true);
        for (choice, main_too) in [(Some(1.0), 0), (Some(2.0), 1)] {
            options::set(ControllerOption::Speaker, choice);
            route(None);
            assert_eq!(MAIN_TOO.load(Ordering::Relaxed), main_too);
        }
        options::set(ControllerOption::Speaker, None);
        path_set(Pad::ID, false);
        assert_eq!(MAIN_TOO.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_path_is_given_back_once() {
        // Not routed: untouched, unless the speaker played in the last report.
        let _pad = Pad::new(None, false);
        assert_eq!(audio(Pad::ID, Audio::Untouched, false), Audio::Untouched);
        assert_eq!(audio(Pad::ID, Audio::Speaker, false), Audio::Restored);
        assert_eq!(audio(Pad::ID, Audio::Restored, false), Audio::Untouched);
    }

    #[test]
    fn speaker_is_channel_2_beside_the_haptics() {
        assert_eq!((together(0, 5), together(7, 0), together(7, 5), together(0, 0)), (5, 7, 5, 0));
        let mut out = [0.0, 0.0, 0.2, 0.3, 0.0, 0.0, 0.4, 0.5];
        interleave(&[0.6, -0.7], 4, &mut out);
        assert_eq!(out, [0.0, 0.6, 0.2, 0.3, 0.0, -0.7, 0.4, 0.5]);
        let mut stereo = [0.0; 4];
        interleave(&[0.6, -0.7], 2, &mut stereo);
        assert_eq!(stereo, [0.0; 4]);
    }
}
