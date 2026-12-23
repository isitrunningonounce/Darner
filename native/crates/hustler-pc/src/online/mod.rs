//! Online (F1 > Online): play together, with Menyoo DX12's multiplayer (crate `darner_coop`).
//!
//! `darner_coop` is Menyoo DX12 v4.3.2's co-op engine by joeplenty (MIT; credited in
//! NOTICE.md): the session (direct UDP, room codes through Menyoo's relays, LAN), and the game
//! side (other players' characters with their outfits, animations, aiming and weapons, their
//! vehicles, the shared world). A Darner player and a Menyoo DX12 player can be in one session.
//!
//! Ported from Darner's `darner_hle::online`. It attaches the engine to the game the first time a
//! session is asked for ([`attach`]); until then it opens no socket, starts no thread and touches
//! nothing of the game. The engine's game-thread step runs after the script update
//! (`crate::scripthook`). [`menu`] has the rows of F1's Online tab.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, TryLockError};
use std::sync::atomic::{AtomicBool, Ordering};

use darner_coop::{coop, hook, trainer::RvaTable};

pub mod menu;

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

/// The player's `settings.ini`; the engine's files are in `online\` beside it, as Darner has them.
static SETTINGS: OnceLock<PathBuf> = OnceLock::new();

/// Says where the player's settings are and has [`tick`] run with the game's scripts. At the start.
pub(crate) fn install(settings: PathBuf) {
    let _ = SETTINGS.set(settings);
    crate::scripthook::each_update(tick);
}

/// The file every function of [`menu`] takes as `settings`; none before the start has set it.
pub fn settings() -> Option<&'static Path> {
    SETTINGS.get().map(PathBuf::as_path)
}

/// The engine's game-thread step, after every script update. One look at a flag until a session was asked for.
fn tick() {
    if ATTACHED.load(Ordering::Acquire) {
        one_at_a_time(|| {
            let now = hustler_input::shown_now();
            pad(now.buttons, now.left_trigger, now.right_trigger);
            hook::darner_tick();
        });
    }
}

/// The game runs its script update on whichever of its worker threads takes it, and the engine's step is for one thread at a time: a thread that
/// finds another in it skips its turn. (Darner's trainer, which called the step, kept the same lock around it.) Whether it ran.
fn one_at_a_time(step: impl FnOnce()) -> bool {
    static STEP: Mutex<()> = Mutex::new(());
    let _turn = match STEP.try_lock() {
        Ok(turn) => turn,
        Err(TryLockError::Poisoned(turn)) => turn.into_inner(),
        Err(TryLockError::WouldBlock) => return false,
    };
    step();
    true
}

/// The pad as the game has it in this frame (GameInput's button masks, triggers 0..1), keyboard and
/// mouse in it: the engine sends aiming and firing from it.
fn pad(buttons: u32, left_trigger: f32, right_trigger: f32) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_finds_another_in_the_step_skips_its_turn() {
        let mut other = true;
        assert!(one_at_a_time(|| other = std::thread::scope(|s| s.spawn(|| one_at_a_time(|| ())).join().unwrap())));
        assert!(!other);
        // A step that failed does not stop those after it.
        assert!(std::panic::catch_unwind(|| one_at_a_time(|| panic!("a test's"))).is_err());
        assert!(one_at_a_time(|| ()));
    }

    #[test]
    fn nothing_is_attached_before_the_game_runs() {
        assert_eq!(attach(Path::new("settings.ini")), Err("the game isn't running yet".to_owned()));
        assert!(!attached() && !active() && !send(hook::MainThreadCmd::CoopRideWithFriend) && !say("hello"));
        assert_eq!((status(), players(), chat()), (String::new(), Vec::new(), Vec::new()));
    }
}
