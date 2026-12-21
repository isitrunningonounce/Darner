//! Online (F1 > Online): play together, with Menyoo DX12's multiplayer (crate `darner_coop`).
//!
//! `darner_coop` is Menyoo DX12 v4.3.2's co-op engine by joeplenty (MIT; credited in
//! NOTICE.md): the session (direct UDP, room codes through Menyoo's relays, LAN), and the game
//! side (other players' characters with their outfits, animations, aiming and weapons, their
//! vehicles, the shared world). A Darner player and a Menyoo DX12 player can be in one session.
//!
//! This module is Darner's side: it attaches the engine to the title the first time a session
//! is asked for ([`attach`]), runs the engine's game-thread step from `crate::trainer`'s script
//! update ([`tick`]), and gives the F1 tab what it shows and does.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use darner_coop::{coop, hook, trainer::RvaTable};

/// The engine's notes (a session started, a code copied, an error), newest last.
static NOTES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
/// The notes kept.
const NOTES_KEPT: usize = 4;
/// Set once the engine has the title's base and addresses.
static ATTACHED: AtomicBool = AtomicBool::new(false);

/// Another player in the session.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub id: u32,
    pub name: String,
    pub pos: [f32; 3],
    pub in_vehicle: bool,
    pub health_pct: u8,
}

/// Gives the engine the title's image base and its address table (build 1.0.2.1, from Menyoo
/// DX12's release), and a folder for its files (`online\` beside `settings.ini`). Once.
pub fn attach(settings: &Path) -> Result<(), String> {
    if ATTACHED.load(Ordering::Acquire) {
        return Ok(());
    }
    let base = crate::scripthook::base();
    if base == 0 {
        return Err("the game isn't running yet".to_owned());
    }
    let dir = settings.with_file_name("online");
    let _ = std::fs::create_dir_all(&dir);
    darner_coop::config::darner_set_stuff_dir(dir.clone());
    let rvas = RvaTable::load(&dir);
    if !rvas.loaded {
        return Err("the multiplayer has no addresses for this game build".to_owned());
    }
    hook::darner_attach(base as u64, rvas);
    ATTACHED.store(true, Ordering::Release);
    tracing::info!("online: Menyoo DX12's multiplayer attached");
    Ok(())
}

/// The engine's game-thread step; from the script update, every frame. Cheap with no session.
pub fn tick() {
    if ATTACHED.load(Ordering::Acquire) {
        hook::darner_tick();
    }
}

/// The pad as the title last read it (GameInput's button masks, triggers 0..1): the engine sends
/// aiming and firing from it. Lock-free; from the input thread.
pub(crate) fn pad(buttons: u32, left_trigger: f32, right_trigger: f32) {
    use darner_coop::menu::BRIDGE;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    BRIDGE.pad_buttons.store(buttons, Ordering::Relaxed);
    BRIDGE.pad_lt_u8.store(byte(left_trigger), Ordering::Relaxed);
    BRIDGE.pad_rt_u8.store(byte(right_trigger), Ordering::Relaxed);
}

/// Hosts a session on `port` (0: 7788), direct: friends join this PC's address.
pub fn host(settings: &Path, port: u16, name: &str) -> Result<String, String> {
    attach(settings)?;
    coop::host_lobby(port, name)
}

/// Hosts a session with a room code on Menyoo DX12's public relay (friends behind any router
/// can join with the code), or a local relay if that fails. The outcome comes in [`chat`].
pub fn host_room(settings: &Path, name: &str) -> Result<(), String> {
    attach(settings)?;
    coop::start_host_session_smart_async(name.to_owned()).then_some(()).ok_or_else(|| "already connecting".to_owned())
}

/// Joins `text`: an address (`ip[:port]`), a room code (`K7M-9P2[:password]`) or an invite.
/// The outcome comes in [`chat`].
pub fn join(settings: &Path, text: &str, name: &str) -> Result<(), String> {
    attach(settings)?;
    coop::start_join_smart_async(text.to_owned(), name.to_owned()).then_some(()).ok_or_else(|| "already connecting".to_owned())
}

/// Leaves the session; other players' characters go on the next step.
pub fn leave() {
    if ATTACHED.load(Ordering::Acquire) {
        coop::leave_lobby_and_queue_despawns();
    }
}

/// Whether a session is on (lock-free).
pub fn active() -> bool {
    ATTACHED.load(Ordering::Acquire) && coop::is_active()
}

/// The session, in a few words: the engine's own status, the room code, the ping.
pub fn status() -> String {
    if !ATTACHED.load(Ordering::Acquire) {
        return String::new();
    }
    let s = coop::status();
    let mut out = coop::last_connection_status();
    if !s.room_code.is_empty() {
        out = format!("{out} · {}", s.room_code);
    }
    if let Some(ms) = s.rtt_ms {
        out = format!("{out} · {ms} ms");
    }
    out
}

/// The other players.
pub fn players() -> Vec<Player> {
    if !active() {
        return Vec::new();
    }
    coop::connected_peers()
        .into_iter()
        .map(|p| Player { id: p.peer_id, name: p.name, pos: p.pos, in_vehicle: p.in_vehicle, health_pct: p.health_pct })
        .collect()
}

/// The engine's notes and the chat, oldest first.
pub fn chat() -> Vec<String> {
    if !ATTACHED.load(Ordering::Acquire) {
        return Vec::new();
    }
    let mut notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    for (title, body) in coop::drain_async_toasts() {
        if notes.len() == NOTES_KEPT {
            notes.pop_front();
        }
        notes.push_back(format!("{title}: {body}"));
    }
    let mut out: Vec<String> = notes.iter().cloned().collect();
    out.extend(coop::recent_chat_history().into_iter().map(|m| format!("{}: {}", m.sender, m.text)));
    out
}

/// Says `text` to everyone.
pub fn say(text: &str) -> bool {
    active() && coop::send_chat(text)
}

/// Moves the player to another player.
pub fn teleport_to(id: u32) -> bool {
    match players().into_iter().find(|p| p.id == id) {
        Some(p) => hook::enqueue(hook::MainThreadCmd::TeleportSafe(p.pos)),
        None => false,
    }
}

/// Whether the engine is attached (its settings and lists can be read).
pub fn attached() -> bool {
    ATTACHED.load(Ordering::Acquire)
}

/// Runs a command on the game thread (the engine's queue); false if it is not attached.
pub fn send(cmd: hook::MainThreadCmd) -> bool {
    attached() && hook::enqueue(cmd)
}

/// Moves the player to `pos`, a little beside it.
pub fn teleport(pos: [f32; 3]) -> bool {
    send(hook::MainThreadCmd::TeleportSafe([pos[0] + 2.0, pos[1], pos[2] + 0.4]))
}
