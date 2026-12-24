//! F1's Online tab (`crate::online`): Menyoo DX12's Online menu, page for page: the session
//! (host story co-op or free roam, join by code or password), PLAYERS & TELEPORT (and a page
//! a player), SESSION OPTIONS, CHAT, PARTY MODES, ADVANCED NETWORK and PUBLIC & LAN LOBBIES.
//! Each row does what the same row of Menyoo's menu does (its `menu/coop.rs`), with the same
//! engine (`darner_coop`), so Darner and Menyoo DX12 players see the same session.
//!
//! The settings are Menyoo's own file, `menyooConfig.ini` in the `online\` folder beside
//! `settings.ini` (the name and port of the `online.ini` of before are read into it once).
//! A row that needs words answers [`Done::Type`]: the menu asks for them and hands them to [`commit`].
//!
//! Ported from Darner's `darner_hle::settings::online`, with the same names and arguments; `settings` is
//! [`super::settings`].

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use darner_coop::config::MenyooConfig;
use darner_coop::coop;
use darner_coop::hook::MainThreadCmd;
use darner_core::i18n::{format as tf, text as t};

/// A page of the tab: the first, or one opened from it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Root,
    Players,
    /// One player's page (their peer id).
    Player(u32),
    Session,
    Chat,
    Party,
    Net,
    Lobbies,
}

/// A row of a page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    // The session's state, shown while one is on.
    Status,
    Mission,
    TpHost,
    VoteSkip,
    Error,
    FarAway,
    // Hosting and joining.
    HostStory,
    PartySize,
    HostFreeRoam,
    CopyInvite,
    CopyLan,
    Leave,
    JoinCode,
    JoinPassword,
    Open(Page),
    // PLAYERS & TELEPORT.
    NoSession,
    TpFriend,
    Ride,
    TpObjective,
    SummonAll,
    SendInvite,
    AcceptInvite,
    Player(u32),
    // A player's page.
    PlayerInfo(u32),
    Partner(u32),
    TpTo(u32),
    Board(u32),
    Kick(u32),
    Ban(u32),
    // SESSION OPTIONS.
    Name,
    Uid,
    CopyUid,
    Public,
    LobbyName,
    Password,
    MaxPlayers,
    FriendlyFire,
    Passive,
    SharedWanted,
    AcceptSummons,
    Traffic,
    // CHAT.
    Say,
    Quick(u8),
    // PARTY MODES.
    Chaos,
    Race,
    Tag,
    Spooner,
    // ADVANCED NETWORK.
    Transport,
    Nat,
    Upnp,
    Ipv6,
    Stun,
    Region,
    Probe,
    Relay,
    Recent(u8),
    ClearRecent,
    FairPlay,
    AutoTp,
    VehCap,
    NpcCap,
    LocalRelay,
    LocalRoom,
    DirectHost,
    CopyV6,
    JoinAddr,
    PasteJoin,
    ScanLan,
    Lan(u8),
    // PUBLIC & LAN LOBBIES.
    Refresh,
    Browser,
    Room(u8),
}

/// What needs words typed (F1's text box).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Name,
    Code,
    /// The password of a lobby: one picked in the list (its code kept), or the saved one's.
    JoinPassword,
    Addr,
    Chat,
    LobbyName,
    RoomPassword,
    Relay,
}

/// What Enter (or left / right) on a row did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Done {
    /// A note for the menu's foot.
    Note(String),
    /// The text box is to open for this.
    Type(Field),
    /// A page opened or the row changed in place.
    Quiet,
}

static PAGE: Mutex<Page> = Mutex::new(Page::Root);
static CONFIG: Mutex<Option<MenyooConfig>> = Mutex::new(None);
/// LAN sessions found by the last scan.
static LAN: Mutex<Vec<coop::LanHostInfo>> = Mutex::new(Vec::new());
/// The code of a password lobby picked in the list, for the password typed next.
static PENDING_ROOM: Mutex<Option<String>> = Mutex::new(None);
/// The player id is shown (masked otherwise).
static UID_SHOWN: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn page() -> Page {
    *lock(&PAGE)
}

pub fn set_page(p: Page) {
    *lock(&PAGE) = p;
}

/// The page Back goes to from `p` (none from the first).
pub fn parent(p: Page) -> Option<Page> {
    match p {
        Page::Root => None,
        Page::Player(_) => Some(Page::Players),
        Page::Chat | Page::Party | Page::Net => Some(Page::Session),
        _ => Some(Page::Root),
    }
}

/// The page's heading (a locale key).
pub fn section(p: Page) -> &'static str {
    match p {
        Page::Root => "online.section",
        Page::Players | Page::Player(_) => "online.page.players",
        Page::Session => "online.page.session",
        Page::Chat => "online.page.chat",
        Page::Party => "online.page.party",
        Page::Net => "online.page.net",
        Page::Lobbies => "online.page.lobbies",
    }
}

fn dir(settings: &Path) -> PathBuf {
    settings.with_file_name("online")
}

/// The `online.ini` of before: `name = ...` and `port = ...`.
pub fn parse(text: &str) -> (String, u16) {
    let mut name = String::from("Player");
    let mut port = darner_mp::DEFAULT_COOP_PORT;
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim() {
            "name" if !v.trim().is_empty() => name = v.trim().chars().take(12).collect(),
            "port" => port = v.trim().parse().unwrap_or(port),
            _ => {}
        }
    }
    (name, port)
}

/// Menyoo's settings, read once (and handed to the engine), then changed by `f`.
fn with<R>(settings: &Path, f: impl FnOnce(&mut MenyooConfig) -> R) -> R {
    let mut g = lock(&CONFIG);
    let c = g.get_or_insert_with(|| {
        let d = dir(settings);
        let _ = std::fs::create_dir_all(&d);
        darner_coop::config::darner_set_stuff_dir(d.clone());
        let mut c = MenyooConfig::load(&d);
        let old = settings.with_file_name("online.ini");
        if let Ok(text) = std::fs::read_to_string(&old) {
            (c.coop_player_name, c.coop_port) = parse(&text);
            if c.save(&d).is_ok() {
                let _ = std::fs::remove_file(old);
            }
        }
        if c.coop_player_uid.trim().is_empty() {
            c.coop_player_uid = new_uid();
            let _ = c.save(&d);
        }
        apply(&c);
        c
    });
    f(c)
}

/// Hands the settings to the engine (Menyoo's `sync_coop_v340_config`).
fn apply(c: &MenyooConfig) {
    coop::apply_config(c);
    coop::set_local_player_uid(&c.coop_player_uid);
    coop::set_recent_custom_relays(&c.coop_recent_relays);
}

/// Changes the settings and saves them.
fn change(settings: &Path, f: impl FnOnce(&mut MenyooConfig)) {
    with(settings, |c| {
        f(c);
        let _ = c.save(&dir(settings));
    });
}

/// A new player id: 32 hex digits.
fn new_uid() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i ^ std::process::id() as u64);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

fn name(settings: &Path) -> String {
    with(settings, |c| c.coop_player_name.clone())
}

fn active() -> bool {
    crate::online::active()
}

fn host() -> bool {
    active() && coop::status().mode == coop::COOP_MODE_HOST
}

/// The text the clipboard has, one line.
pub fn clipboard() -> Option<String> {
    coop::read_clipboard_text().map(|s| s.lines().next().unwrap_or("").trim().to_owned()).filter(|s| !s.is_empty())
}

/// The page's rows.
pub fn rows(settings: &Path) -> Vec<Row> {
    let on = active();
    let mut out = Vec::new();
    match page() {
        Page::Root => {
            if on {
                out.push(Row::Status);
                if coop::is_story_mission_active() {
                    out.push(Row::Mission);
                }
                if !host() {
                    out.push(Row::TpHost);
                }
                if coop::is_cutscene_paused() {
                    out.push(Row::VoteSkip);
                }
                if coop::peers_out_of_bubble_summary().is_some() {
                    out.push(Row::FarAway);
                }
                out.push(if coop::status().room_code.is_empty() { Row::CopyLan } else { Row::CopyInvite });
                out.push(Row::Leave);
            } else {
                out.extend([Row::HostStory, Row::PartySize, Row::HostFreeRoam]);
            }
            if crate::online::attached() && coop::last_connection_error().is_some() {
                out.push(Row::Error);
            }
            out.extend([Row::JoinCode, Row::JoinPassword, Row::Open(Page::Lobbies), Row::Open(Page::Players), Row::Open(Page::Session)]);
        }
        Page::Players => {
            if on {
                out.extend([Row::TpFriend, Row::Ride]);
                if coop::host_mission_objective().is_some_and(|o| o.mission_active) {
                    out.push(Row::TpObjective);
                }
                if host() || coop::is_dedicated_server() {
                    out.push(Row::SummonAll);
                }
                out.push(Row::SendInvite);
                if coop::last_teleport_invite().is_some() {
                    out.push(Row::AcceptInvite);
                }
                out.extend(coop::scoreboard_snapshot().into_iter().filter(|r| !r.is_local).map(|r| Row::Player(r.peer_id)));
            } else {
                out.push(Row::NoSession);
            }
        }
        Page::Player(id) => {
            out.push(Row::PlayerInfo(id));
            if host() && coop::is_story_coop_mode() {
                out.push(Row::Partner(id));
            }
            out.extend([Row::TpTo(id), Row::Board(id)]);
            if host() {
                out.extend([Row::Kick(id), Row::Ban(id)]);
            }
        }
        Page::Session => out.extend([
            Row::Name,
            Row::Uid,
            Row::CopyUid,
            Row::Public,
            Row::LobbyName,
            Row::Password,
            Row::MaxPlayers,
            Row::FriendlyFire,
            Row::Passive,
            Row::SharedWanted,
            Row::AcceptSummons,
            Row::Traffic,
            Row::Open(Page::Chat),
            Row::Open(Page::Party),
            Row::Open(Page::Net),
        ]),
        Page::Chat => {
            out.push(Row::Say);
            out.extend((0..coop::COOP_QUICK_CHAT_PRESETS.len() as u8).map(Row::Quick));
        }
        Page::Party => out.extend([Row::Chaos, Row::Race, Row::Tag, Row::Spooner]),
        Page::Net => {
            out.extend([Row::Transport, Row::Nat, Row::Upnp, Row::Ipv6, Row::Stun, Row::Region, Row::Probe, Row::Relay]);
            let recent = with(settings, |c| c.coop_recent_relays.len()).min(8);
            out.extend((0..recent as u8).map(Row::Recent));
            if recent > 0 {
                out.push(Row::ClearRecent);
            }
            out.extend([Row::FairPlay, Row::AutoTp, Row::VehCap, Row::NpcCap, Row::LocalRelay]);
            if !on {
                out.extend([Row::LocalRoom, Row::DirectHost]);
            }
            if host() {
                out.extend([Row::CopyLan, Row::CopyV6]);
            }
            out.extend([Row::JoinAddr, Row::PasteJoin, Row::ScanLan]);
            out.extend((0..lock(&LAN).len().min(16) as u8).map(Row::Lan));
        }
        Page::Lobbies => {
            out.extend([Row::Refresh, Row::Browser]);
            out.extend((0..lock(&LAN).len().min(16) as u8).map(Row::Lan));
            out.extend((0..coop::public_rooms_snapshot().len().min(64) as u8).map(Row::Room));
        }
    }
    out
}

/// The locale key of a row's name (and, with `.about`, its help).
fn key(row: Row) -> &'static str {
    match row {
        Row::Status => "online.status",
        Row::Mission => "online.mission",
        Row::TpHost => "online.tp_host",
        Row::VoteSkip => "online.vote_skip",
        Row::Error => "online.error",
        Row::FarAway => "online.far_away",
        Row::HostStory => "online.host_story",
        Row::PartySize => "online.party_size",
        Row::HostFreeRoam => "online.host_free_roam",
        Row::CopyInvite => "online.copy_invite",
        Row::CopyLan => "online.copy_lan",
        Row::Leave => "online.leave",
        Row::JoinCode => "online.join_code",
        Row::JoinPassword => "online.join_password",
        Row::Open(Page::Lobbies) => "online.page.lobbies",
        Row::Open(Page::Players | Page::Player(_)) => "online.page.players",
        Row::Open(Page::Session) => "online.page.session",
        Row::Open(Page::Chat) => "online.page.chat",
        Row::Open(Page::Party) => "online.page.party",
        Row::Open(Page::Net) => "online.page.net",
        Row::Open(Page::Root) => "online.section",
        Row::NoSession => "online.no_session",
        Row::TpFriend => "online.tp_friend",
        Row::Ride => "online.ride",
        Row::TpObjective => "online.tp_objective",
        Row::SummonAll => "online.summon_all",
        Row::SendInvite => "online.send_invite",
        Row::AcceptInvite => "online.accept_invite",
        Row::Player(_) => "online.player",
        Row::PlayerInfo(_) => "online.player_info",
        Row::Partner(_) => "online.partner",
        Row::TpTo(_) => "online.tp_to",
        Row::Board(_) => "online.board",
        Row::Kick(_) => "online.kick",
        Row::Ban(_) => "online.ban",
        Row::Name => "online.name",
        Row::Uid => "online.uid",
        Row::CopyUid => "online.copy_uid",
        Row::Public => "online.public",
        Row::LobbyName => "online.lobby_name",
        Row::Password => "online.password",
        Row::MaxPlayers => "online.max_players",
        Row::FriendlyFire => "online.friendly_fire",
        Row::Passive => "online.passive",
        Row::SharedWanted => "online.shared_wanted",
        Row::AcceptSummons => "online.accept_summons",
        Row::Traffic => "online.traffic",
        Row::Say => "online.say",
        Row::Quick(_) => "online.quick",
        Row::Chaos => "online.chaos",
        Row::Race => "online.race",
        Row::Tag => "online.tag",
        Row::Spooner => "online.spooner",
        Row::Transport => "online.transport",
        Row::Nat => "online.nat",
        Row::Upnp => "online.upnp",
        Row::Ipv6 => "online.ipv6",
        Row::Stun => "online.stun",
        Row::Region => "online.region",
        Row::Probe => "online.probe",
        Row::Relay => "online.relay",
        Row::Recent(_) => "online.recent",
        Row::ClearRecent => "online.clear_recent",
        Row::FairPlay => "online.fair_play",
        Row::AutoTp => "online.auto_tp",
        Row::VehCap => "online.veh_cap",
        Row::NpcCap => "online.npc_cap",
        Row::LocalRelay => "online.local_relay",
        Row::LocalRoom => "online.local_room",
        Row::DirectHost => "online.direct_host",
        Row::CopyV6 => "online.copy_v6",
        Row::JoinAddr => "online.join_addr",
        Row::PasteJoin => "online.paste_join",
        Row::ScanLan => "online.scan_lan",
        Row::Lan(_) => "online.lan",
        Row::Refresh => "online.refresh",
        Row::Browser => "online.browser",
        Row::Room(_) => "online.room",
    }
}

fn peer_name(id: u32) -> String {
    coop::scoreboard_snapshot()
        .into_iter()
        .find(|r| r.peer_id == id)
        .map(|r| r.name)
        .unwrap_or_else(|| format!("Player {}", id & 0xFF))
}

fn shorten(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_owned() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

/// The row's name as the list shows it.
pub fn label(settings: &Path, row: Row) -> String {
    match row {
        Row::Player(id) => peer_name(id),
        Row::PlayerInfo(id) => tf("online.player_info", &[&peer_name(id)]),
        Row::TpTo(id) => tf("online.tp_to", &[&peer_name(id)]),
        Row::Board(id) => tf("online.board", &[&peer_name(id)]),
        Row::Quick(i) => coop::COOP_QUICK_CHAT_PRESETS.get(usize::from(i)).copied().unwrap_or("").to_owned(),
        Row::Recent(i) => with(settings, |c| c.coop_recent_relays.get(usize::from(i)).cloned().unwrap_or_default()),
        Row::Lan(i) => lock(&LAN).get(usize::from(i)).map_or_else(String::new, |h| tf("online.lan", &[&shorten(&h.host_name, 20)])),
        Row::Room(i) => coop::public_rooms_snapshot().get(usize::from(i)).map_or_else(String::new, |r| {
            let mut badges = String::new();
            for (on, b) in [
                (r.is_dedicated, " [DEDICATED]"),
                (r.has_lua, " [LUA]"),
                (r.flags & darner_mp::ROOM_FLAG_PASSWORD_PROTECTED != 0, " [PW]"),
            ] {
                if on {
                    badges.push_str(b);
                }
            }
            format!("{}{badges}", shorten(&r.name, 28))
        }),
        r => t(key(r)).to_owned(),
    }
}

/// An on / off row's state (shown as a switch); none for the others.
pub fn switch(settings: &Path, row: Row) -> Option<bool> {
    let st = || coop::status();
    Some(match row {
        Row::Public => with(settings, |c| c.coop_lobby_public),
        Row::FriendlyFire => with(settings, |c| c.coop_friendly_fire),
        Row::Passive => st().passive_mode,
        Row::SharedWanted => st().shared_wanted,
        Row::AcceptSummons => with(settings, |c| c.coop_accept_summons),
        Row::FairPlay => with(settings, |c| c.coop_fair_play),
        Row::AutoTp => with(settings, |c| c.coop_auto_tp_host),
        Row::LocalRelay => coop::embedded_relay_port().is_some(),
        Row::Chaos => coop::party_hud_snapshot().chaos_together_active,
        Row::Race => coop::party_hud_snapshot().race_phase != darner_mp::RACE_PHASE_IDLE,
        Row::Tag => coop::party_hud_snapshot().tag_active,
        _ => return None,
    })
}

/// The row's value as shown.
pub fn value(settings: &Path, row: Row) -> String {
    let typed = || t("online.v.type").to_owned();
    if let Some(on) = switch(settings, row) {
        return t(if on { "online.v.on" } else { "online.v.off" }).to_owned();
    }
    match row {
        Row::Status => crate::online::status(),
        Row::Mission => t("online.v.active").to_owned(),
        Row::Error => coop::last_connection_error().unwrap_or_default(),
        Row::FarAway => coop::peers_out_of_bubble_summary().unwrap_or_default(),
        Row::HostStory => {
            let public = with(settings, |c| c.coop_lobby_public);
            let pw = if coop::has_room_password() { " [PW]" } else { "" };
            let size = with(settings, |c| if c.coop_story_party_size >= 4 { 4 } else { 2 });
            format!("{size}P · {}{pw}", t(if public { "online.v.public" } else { "online.v.private" }))
        }
        Row::PartySize => t(if with(settings, |c| c.coop_story_party_size >= 4) { "online.v.squad" } else { "online.v.duo" }).to_owned(),
        Row::CopyInvite => coop::status().room_code,
        Row::CopyLan => coop::status().lan_ipv4_display,
        Row::CopyV6 => coop::status().ipv6_display,
        Row::JoinCode | Row::JoinPassword | Row::JoinAddr | Row::Say => typed(),
        Row::Open(_) => "›".to_owned(),
        Row::Player(id) => coop::scoreboard_snapshot()
            .into_iter()
            .find(|r| r.peer_id == id)
            .map_or_else(String::new, |r| format!("{} ms · K/D {}/{}", r.rtt_ms, r.kills, r.deaths)),
        Row::PlayerInfo(id) => coop::scoreboard_snapshot()
            .into_iter()
            .find(|r| r.peer_id == id)
            .map_or_else(String::new, |r| format!("{}% · K/D {}/{} · {} ms", r.health_pct, r.kills, r.deaths, r.rtt_ms)),
        Row::Name => name(settings),
        Row::Uid => {
            let uid = with(settings, |c| c.coop_player_uid.clone());
            if UID_SHOWN.load(Ordering::Relaxed) { uid } else { t("online.v.hidden").to_owned() }
        }
        Row::LobbyName => with(settings, |c| c.coop_lobby_name.clone()),
        Row::Password => coop::room_password_masked_tag(),
        Row::MaxPlayers => with(settings, |c| c.coop_lobby_max_players.clamp(2, 16)).to_string(),
        Row::Traffic => t(if coop::status().empty_world { "online.v.empty" } else { "online.v.normal" }).to_owned(),
        Row::Transport => coop::status().transport_tier_badge,
        Row::Nat => coop::transport_summary().nat_label.to_owned(),
        Row::Upnp => coop::status().upnp_mapped_addr.unwrap_or_default(),
        Row::Ipv6 => coop::status().global_ipv6_addr.unwrap_or_default(),
        Row::Stun => coop::status().public_stun_addr.unwrap_or_default(),
        Row::Region => coop::relay_region_display(),
        Row::Relay => with(settings, |c| c.coop_relay_addr.clone()),
        Row::VehCap => with(settings, |c| c.coop_veh_sync_cap).to_string(),
        Row::NpcCap => with(settings, |c| c.coop_npc_sync_cap).to_string(),
        Row::Lan(i) => lock(&LAN).get(usize::from(i)).map_or_else(String::new, |h| format!("{} · {}", h.addr, h.peer_count)),
        Row::Browser => {
            if coop::is_fetching_public_rooms() {
                t("online.v.scanning").to_owned()
            } else {
                coop::public_rooms_status()
            }
        }
        Row::Room(i) => coop::public_rooms_snapshot().get(usize::from(i)).map_or_else(String::new, |r| {
            let kind = if r.is_dedicated {
                "DEDICATED"
            } else if r.flags & darner_mp::ROOM_FLAG_PASSWORD_PROTECTED != 0 {
                "PASSWORD"
            } else {
                "PUBLIC"
            };
            format!("{kind} · {}/{}", r.player_count, r.max_players)
        }),
        _ => String::new(),
    }
}

/// The row's help, and the notes under it (the engine's notes and the chat, on every row).
pub fn about(row: Row) -> (String, Vec<String>) {
    let help = match row {
        Row::Open(p) => format!("{}.about", section(p)),
        r => format!("{}.about", key(r)),
    };
    (darner_core::i18n::lookup(&help).unwrap_or("").to_owned(), crate::online::chat())
}

/// What the box for `field` starts with, the most letters it takes, and whether it shows dots.
pub fn field(settings: &Path, field: Field) -> (String, usize, bool) {
    match field {
        Field::Name => (name(settings), 24, false),
        Field::LobbyName => (with(settings, |c| c.coop_lobby_name.clone()), 24, false),
        Field::Relay => (with(settings, |c| c.coop_relay_addr.clone()), 64, false),
        Field::RoomPassword | Field::JoinPassword => (String::new(), 32, true),
        Field::Chat => (String::new(), 120, false),
        Field::Code | Field::Addr => (String::new(), 64, false),
    }
}

/// The text box's title (a locale key).
pub fn field_title(field: Field) -> &'static str {
    match field {
        Field::Name => "online.name",
        Field::Code => "online.join_code",
        Field::JoinPassword => "online.join_password",
        Field::Addr => "online.join_addr",
        Field::Chat => "online.say",
        Field::LobbyName => "online.lobby_name",
        Field::RoomPassword => "online.password",
        Field::Relay => "online.relay",
    }
}

/// The words typed for `field`, done: what came of them.
pub fn commit(settings: &Path, field: Field, text: &str) -> String {
    let text = text.trim();
    let me = name(settings);
    match field {
        Field::Name => {
            let mut clean = String::new();
            for ch in text.chars().filter(|c| !c.is_control()) {
                if clean.len() + ch.len_utf8() > 24 {
                    break;
                }
                clean.push(ch);
            }
            if clean.is_empty() {
                return t("online.done.empty").to_owned();
            }
            change(settings, |c| c.coop_player_name = clean.clone());
            tf("online.done.named", &[&clean])
        }
        Field::Code | Field::Addr => {
            if text.is_empty() {
                return t("online.done.empty").to_owned();
            }
            if field == Field::Addr {
                change(settings, |c| c.coop_last_peer = text.to_owned());
            }
            match crate::online::join(settings, text, &me) {
                Ok(()) => {
                    let (addr, code, _) = coop::parse_coop_join_input(text);
                    tf("online.done.joining", &[&code.or(addr).unwrap_or_else(|| shorten(text, 24))])
                }
                Err(e) => e,
            }
        }
        Field::JoinPassword => {
            let pending = lock(&PENDING_ROOM).take();
            let pw = darner_coop::config::sanitize_coop_room_password(text);
            if pw.is_empty() && (pending.is_some() || !coop::has_room_password()) {
                return t("online.done.empty").to_owned();
            }
            if let Err(e) = crate::online::attach(settings) {
                return e;
            }
            let shown = pending.clone().unwrap_or_else(|| t("online.v.lobby").to_owned());
            if coop::start_join_by_password_async(pw, pending, me) {
                tf("online.done.joining", &[&shown])
            } else {
                t("online.done.busy").to_owned()
            }
        }
        Field::Chat => {
            if text.is_empty() {
                String::new()
            } else if crate::online::say(text) {
                t("online.done.said").to_owned()
            } else {
                t("online.done.not_in_session").to_owned()
            }
        }
        Field::LobbyName => {
            let clean: String = text.chars().filter(|c| !c.is_control()).take(24).collect();
            if clean.is_empty() {
                return t("online.done.empty").to_owned();
            }
            change(settings, |c| c.coop_lobby_name = clean.clone());
            coop::set_lobby_name(&clean);
            tf("online.done.set", &[&clean])
        }
        Field::RoomPassword => {
            let clean = darner_coop::config::sanitize_coop_room_password(text);
            change(settings, |c| c.coop_room_password = clean.clone());
            coop::set_room_password(&clean);
            if clean.is_empty() {
                t("online.done.password_cleared").to_owned()
            } else {
                let code = coop::room_password_static_code().map(|c| c.format_string()).unwrap_or_default();
                tf("online.done.password_set", &[&code])
            }
        }
        Field::Relay => {
            if text.is_empty() {
                return t("online.done.empty").to_owned();
            }
            coop::push_recent_custom_relay(text);
            change(settings, |c| {
                c.coop_relay_addr = text.to_owned();
                c.coop_recent_relays = coop::recent_custom_relays();
                apply(c);
            });
            tf("online.done.set", &[&text])
        }
    }
}

/// Copies `text`: the note.
fn copy(text: &str) -> String {
    if text.is_empty() {
        t("online.done.nothing").to_owned()
    } else if coop::copy_text_to_clipboard(text) {
        tf("online.done.copied", &[&text])
    } else {
        text.to_owned()
    }
}

fn note(key: &str) -> Done {
    Done::Note(t(key).to_owned())
}

fn need_session() -> Option<Done> {
    (!active()).then(|| note("online.done.not_in_session"))
}

/// Enter (`step` 0) or left / right (-1, 1) on a row: what it did.
pub fn run(settings: &Path, row: Row, step: i32) -> Done {
    // Left and right only change the rows with values to step through, and switches.
    let steps = matches!(row, Row::PartySize | Row::MaxPlayers | Row::Region | Row::VehCap | Row::NpcCap | Row::Traffic) || switch(settings, row).is_some();
    if step != 0 && !steps {
        return Done::Quiet;
    }
    let me = name(settings);
    match row {
        Row::Status | Row::Mission | Row::Error | Row::FarAway | Row::NoSession | Row::PlayerInfo(_) | Row::Transport | Row::Nat | Row::Upnp | Row::Ipv6 | Row::Stun | Row::Browser => Done::Quiet,
        Row::Open(p) => {
            set_page(p);
            Done::Quiet
        }
        Row::Player(id) => {
            set_page(Page::Player(id));
            Done::Quiet
        }
        Row::HostStory => {
            if let Err(e) = crate::online::attach(settings) {
                return Done::Note(e);
            }
            let size = with(settings, |c| if c.coop_story_party_size >= 4 { 4 } else { 2 });
            if coop::start_host_story_coop(me, size) { note("online.done.starting") } else { note("online.done.busy") }
        }
        Row::PartySize => {
            change(settings, |c| c.coop_story_party_size = if c.coop_story_party_size >= 4 { 2 } else { 4 });
            Done::Quiet
        }
        Row::HostFreeRoam => {
            if let Err(e) = crate::online::attach(settings) {
                return Done::Note(e);
            }
            let max = with(settings, |c| c.coop_lobby_max_players.clamp(2, 16));
            if coop::start_host_free_roam(me, coop::status().empty_world) {
                coop::set_lobby_max_players(max);
                note("online.done.starting")
            } else {
                note("online.done.busy")
            }
        }
        Row::CopyInvite => {
            let st = coop::status();
            let text = if st.embedded_relay_active && !st.lan_ipv4_display.is_empty() { format!("{} {}", st.lan_ipv4_display, st.room_code) } else { st.room_code };
            Done::Note(copy(&text))
        }
        Row::CopyLan => Done::Note(copy(&coop::status().lan_ipv4_display)),
        Row::CopyV6 => Done::Note(copy(&coop::status().ipv6_display)),
        Row::Leave => {
            coop::set_local_typing(false);
            if coop::party_hud_snapshot().chaos_together_active {
                let _ = coop::stop_chaos_together();
            }
            if coop::status().empty_world {
                coop::set_session_mode(coop::CoopSessionMode::SharedWorld);
                density(1.0);
            }
            crate::online::leave();
            set_page(Page::Root);
            note("online.done.left")
        }
        Row::JoinCode => Done::Type(Field::Code),
        Row::JoinPassword => {
            *lock(&PENDING_ROOM) = None;
            Done::Type(Field::JoinPassword)
        }
        Row::JoinAddr => Done::Type(Field::Addr),
        Row::Say => Done::Type(Field::Chat),
        Row::Name => Done::Type(Field::Name),
        Row::LobbyName => Done::Type(Field::LobbyName),
        Row::Password => Done::Type(Field::RoomPassword),
        Row::Relay => Done::Type(Field::Relay),
        Row::TpHost => {
            if coop::is_cutscene_paused() {
                return note("online.done.cutscene");
            }
            let objective = coop::host_mission_objective()
                .filter(|o| o.mission_active && o.objective_pos.iter().all(|v| v.is_finite()) && (o.objective_pos[0].abs() + o.objective_pos[1].abs()) > 1.0)
                .map(|o| o.objective_pos);
            if let Some(p) = objective {
                crate::online::send(MainThreadCmd::TeleportSafe([p[0], p[1], p[2] + 1.0]));
                return note("online.done.objective");
            }
            let host = coop::scoreboard_snapshot()
                .into_iter()
                .find(|r| r.is_host && !r.is_local)
                .and_then(|r| coop::peer_pos_by_id(r.peer_id).map(|p| (r.name, p)))
                .or_else(coop::first_peer_pos);
            match host {
                Some((who, p)) if crate::online::teleport(p) => Done::Note(tf("online.done.teleporting", &[&who])),
                _ => note("online.done.no_position"),
            }
        }
        Row::VoteSkip => {
            if coop::send_cutscene_skip_vote() { note("online.done.voted") } else { note("online.done.not_in_session") }
        }
        Row::TpFriend => match coop::first_peer_pos() {
            Some((who, p)) if crate::online::teleport(p) => Done::Note(tf("online.done.teleporting", &[&who])),
            _ => note("online.done.no_friends"),
        },
        Row::Ride => {
            if let Some(d) = need_session() {
                return d;
            }
            if coop::ride_along_peer_id() != 0 {
                if !crate::online::send(MainThreadCmd::CoopRideWithFriend) {
                    coop::set_ride_along_peer(0);
                }
                note("online.done.ride_off")
            } else if let Some((_, who, _, _)) = coop::first_peer_in_vehicle() {
                crate::online::send(MainThreadCmd::CoopRideWithFriend);
                Done::Note(tf("online.done.ride_on", &[&who]))
            } else {
                note("online.done.no_driver")
            }
        }
        Row::TpObjective => {
            if coop::is_cutscene_paused() {
                return note("online.done.cutscene");
            }
            match coop::host_mission_objective().filter(|o| o.mission_active) {
                Some(o) => {
                    let p = o.objective_pos;
                    crate::online::send(MainThreadCmd::TeleportSafe([p[0], p[1], p[2] + 1.0]));
                    note("online.done.objective")
                }
                None => note("online.done.no_objective"),
            }
        }
        Row::SummonAll => {
            if let Some(d) = need_session() {
                return d;
            }
            if !host() && !coop::is_dedicated_server() {
                return note("online.done.host_only");
            }
            if coop::status().peer_count == 0 {
                return note("online.done.no_friends");
            }
            crate::online::send(MainThreadCmd::CoopSummonAllFriends);
            note("online.done.summoned")
        }
        Row::SendInvite => {
            if let Some(d) = need_session() {
                return d;
            }
            crate::online::send(MainThreadCmd::CoopSendTeleportInvite);
            note("online.done.invited")
        }
        Row::AcceptInvite => match coop::last_teleport_invite() {
            Some((who, p)) if crate::online::teleport(p) => Done::Note(tf("online.done.teleporting", &[&who])),
            _ => note("online.done.no_position"),
        },
        Row::Partner(id) => {
            if coop::set_designated_story_partner(id) { Done::Note(tf("online.done.partner", &[&peer_name(id)])) } else { note("online.done.host_only") }
        }
        Row::TpTo(id) => match coop::peer_pos_by_id(id) {
            Some(p) if crate::online::teleport(p) => Done::Note(tf("online.done.teleporting", &[&peer_name(id)])),
            _ => note("online.done.no_position"),
        },
        Row::Board(id) => {
            if let Some(d) = need_session() {
                return d;
            }
            crate::online::send(MainThreadCmd::CoopBoardFriendsCar { peer_id: id });
            Done::Note(tf("online.done.boarding", &[&peer_name(id)]))
        }
        Row::Kick(id) | Row::Ban(id) => {
            let ban = matches!(row, Row::Ban(_));
            let who = peer_name(id);
            if coop::kick_or_ban_peer(id, ban) {
                set_page(Page::Players);
                Done::Note(tf(if ban { "online.done.banned" } else { "online.done.kicked" }, &[&who]))
            } else {
                note("online.done.host_only")
            }
        }
        Row::Uid => {
            UID_SHOWN.fetch_xor(true, Ordering::Relaxed);
            Done::Quiet
        }
        Row::CopyUid => Done::Note(copy(&with(settings, |c| c.coop_player_uid.clone()))),
        Row::Public => {
            change(settings, |c| {
                c.coop_lobby_public = !c.coop_lobby_public;
                coop::set_lobby_public(c.coop_lobby_public);
            });
            Done::Quiet
        }
        Row::MaxPlayers => {
            let d = if step == 0 { 1 } else { step };
            change(settings, |c| {
                let now = i32::from(c.coop_lobby_max_players.clamp(2, 16)) - 2;
                c.coop_lobby_max_players = ((now + d).rem_euclid(15) + 2) as u8;
                coop::set_lobby_max_players(c.coop_lobby_max_players);
            });
            Done::Quiet
        }
        Row::FriendlyFire => {
            change(settings, |c| {
                c.coop_friendly_fire = !c.coop_friendly_fire;
                coop::set_friendly_fire(c.coop_friendly_fire);
            });
            Done::Quiet
        }
        Row::Passive => {
            coop::toggle_passive_mode();
            Done::Quiet
        }
        Row::SharedWanted => {
            coop::toggle_shared_wanted();
            Done::Quiet
        }
        Row::AcceptSummons => {
            change(settings, |c| {
                c.coop_accept_summons = !c.coop_accept_summons;
                coop::set_accept_summons(c.coop_accept_summons);
            });
            Done::Quiet
        }
        Row::Traffic => {
            if coop::coop_world_policy_status().0 {
                return note("online.done.host_controls");
            }
            if coop::status().empty_world {
                coop::set_session_mode(coop::CoopSessionMode::SharedWorld);
                density(1.0);
            } else {
                coop::set_session_mode(coop::CoopSessionMode::EmptyWorld);
                density(0.0);
            }
            Done::Quiet
        }
        Row::Quick(i) => match coop::COOP_QUICK_CHAT_PRESETS.get(usize::from(i)) {
            Some(msg) if coop::send_quick_chat(msg) => note("online.done.said"),
            _ => note("online.done.not_in_session"),
        },
        Row::Chaos => {
            if coop::party_hud_snapshot().chaos_together_active {
                let _ = coop::stop_chaos_together();
                return Done::Quiet;
            }
            if let Some(d) = need_session() {
                return d;
            }
            coop::set_chaos_together_active(true);
            if !crate::online::send(MainThreadCmd::CoopStartChaosTogether) {
                let _ = coop::broadcast_chaos_event(0, 0xC4A0_5123, 20_000, 30_000);
            }
            Done::Quiet
        }
        Row::Race => {
            if coop::party_hud_snapshot().race_phase != darner_mp::RACE_PHASE_IDLE {
                let _ = coop::stop_street_race();
                return Done::Quiet;
            }
            if let Some(d) = need_session() {
                return d;
            }
            crate::online::send(MainThreadCmd::CoopStartStreetRace);
            note("online.done.race")
        }
        Row::Tag => {
            if coop::party_hud_snapshot().tag_active {
                let _ = coop::stop_infected_tag();
                Done::Quiet
            } else if coop::start_infected_tag(180, 0) {
                Done::Quiet
            } else {
                note("online.done.not_in_session")
            }
        }
        Row::Spooner => {
            if let Some(d) = need_session() {
                return d;
            }
            crate::online::send(MainThreadCmd::CoopSyncSpoonerMap);
            note("online.done.spooner")
        }
        Row::Region => {
            let next = coop::cycle_relay_region(if step == 0 { 1 } else { step });
            change(settings, |c| c.coop_relay_region = next.slug().to_owned());
            Done::Quiet
        }
        Row::Probe => {
            coop::probe_regions_async();
            note("online.done.probing")
        }
        Row::Recent(i) => match coop::select_recent_custom_relay(usize::from(i)) {
            Some(addr) => {
                change(settings, |c| {
                    c.coop_relay_addr = addr.clone();
                    c.coop_relay_region = "custom".to_owned();
                    c.coop_recent_relays = coop::recent_custom_relays();
                });
                let _ = coop::request_public_rooms_async(None);
                Done::Note(tf("online.done.set", &[&addr]))
            }
            None => Done::Quiet,
        },
        Row::ClearRecent => {
            coop::clear_recent_custom_relays();
            change(settings, |c| c.coop_recent_relays.clear());
            Done::Quiet
        }
        Row::FairPlay => {
            change(settings, |c| {
                c.coop_fair_play = !c.coop_fair_play;
                coop::set_fair_play_no_godmode(c.coop_fair_play);
            });
            Done::Quiet
        }
        Row::AutoTp => {
            change(settings, |c| {
                c.coop_auto_tp_host = !c.coop_auto_tp_host;
                coop::set_auto_tp_host(c.coop_auto_tp_host);
            });
            Done::Quiet
        }
        Row::VehCap | Row::NpcCap => {
            let veh = row == Row::VehCap;
            change(settings, |c| {
                let now = if veh { c.coop_veh_sync_cap } else { c.coop_npc_sync_cap };
                let next = cap_step(now, step);
                if veh {
                    c.coop_veh_sync_cap = next;
                    darner_coop::config::set_coop_veh_sync_cap(next);
                } else {
                    c.coop_npc_sync_cap = next;
                    darner_coop::config::set_coop_npc_sync_cap(next);
                }
            });
            Done::Quiet
        }
        Row::LocalRelay => {
            if coop::embedded_relay_port().is_some() {
                coop::stop_embedded_relay();
                return Done::Quiet;
            }
            match coop::start_embedded_relay(27019) {
                Ok(port) => {
                    let addr = format!("127.0.0.1:{port}");
                    coop::set_relay_addr(&addr);
                    change(settings, |c| c.coop_relay_addr = addr.clone());
                    Done::Note(tf("online.done.set", &[&addr]))
                }
                Err(e) => Done::Note(e),
            }
        }
        Row::LocalRoom => {
            if let Err(e) = crate::online::attach(settings) {
                return Done::Note(e);
            }
            match coop::start_local_relay_and_create_room(&me) {
                Ok((code, relay)) => {
                    change(settings, |c| c.coop_relay_addr = relay.clone());
                    Done::Note(copy(&format!("{relay} {code}")))
                }
                Err(e) => Done::Note(e),
            }
        }
        Row::DirectHost => {
            let port = with(settings, |c| c.coop_port);
            match crate::online::host(settings, port, &me) {
                Ok(at) => {
                    let lan = coop::status().lan_ipv4_display;
                    Done::Note(copy(if lan.is_empty() { &at } else { &lan }))
                }
                Err(e) => Done::Note(e),
            }
        }
        Row::PasteJoin => match clipboard() {
            Some(raw) => {
                let (relay, code) = coop::parse_coop_clipboard(&raw);
                let target = match (relay, code) {
                    (Some(relay), Some(code)) => {
                        change(settings, |c| {
                            c.coop_relay_addr = relay.clone();
                            apply(c);
                        });
                        format!("{relay} {code}")
                    }
                    (None, Some(code)) => code,
                    (Some(addr), None) => {
                        change(settings, |c| c.coop_last_peer = addr.clone());
                        addr
                    }
                    (None, None) => return note("online.done.clipboard_empty"),
                };
                match crate::online::join(settings, &target, &me) {
                    Ok(()) => Done::Note(tf("online.done.joining", &[&shorten(&target, 32)])),
                    Err(e) => Done::Note(e),
                }
            }
            None => note("online.done.clipboard_empty"),
        },
        Row::ScanLan => {
            let found = coop::poll_lan_hosts();
            let n = found.len();
            *lock(&LAN) = found;
            Done::Note(tf("online.done.lan_found", &[&n]))
        }
        Row::Lan(i) => {
            let Some(h) = lock(&LAN).get(usize::from(i)).cloned() else { return Done::Quiet };
            change(settings, |c| c.coop_last_peer = h.addr.clone());
            match crate::online::join(settings, &h.addr, &me) {
                Ok(()) => Done::Note(tf("online.done.joining", &[&h.host_name])),
                Err(e) => Done::Note(e),
            }
        }
        Row::Refresh => {
            if let Err(e) = crate::online::attach(settings) {
                return Done::Note(e);
            }
            *lock(&LAN) = coop::poll_lan_hosts();
            let _ = coop::request_public_rooms_async(None);
            note("online.done.scanning")
        }
        Row::Room(i) => {
            let Some(room) = coop::public_rooms_snapshot().into_iter().nth(usize::from(i)) else { return Done::Quiet };
            let code = String::from_utf8_lossy(&room.room_code.format_dashed()).into_owned();
            if room.flags & darner_mp::ROOM_FLAG_PASSWORD_PROTECTED != 0 {
                *lock(&PENDING_ROOM) = Some(code);
                return Done::Type(Field::JoinPassword);
            }
            match crate::online::join(settings, &code, &me) {
                Ok(()) => Done::Note(tf("online.done.joining", &[&shorten(&room.name, 20)])),
                Err(e) => Done::Note(e),
            }
        }
    }
}

/// Traffic and people on foot: 0 none (an empty world), 1 as the game has them.
fn density(m: f32) {
    crate::online::send(MainThreadCmd::SetPedDensity(m));
    crate::online::send(MainThreadCmd::SetVehDensity(m));
}

/// A sync cap's next value: Enter steps through presets, left and right by one.
fn cap_step(now: u8, step: i32) -> u8 {
    const PRESETS: [u8; 9] = [0, 4, 8, 12, 16, 24, 32, 48, 64];
    if step == 0 {
        PRESETS.iter().copied().find(|&v| v > now).unwrap_or(0)
    } else {
        (i32::from(now) + step).clamp(0, i32::from(darner_coop::config::COOP_SYNC_CAP_MAX)) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_file_gives_the_name_and_port_and_defaults_otherwise() {
        assert_eq!(parse(""), ("Player".to_owned(), darner_mp::DEFAULT_COOP_PORT));
        assert_eq!(parse("name = Dave\r\nport = 9000\r\n"), ("Dave".to_owned(), 9000));
        assert_eq!(parse("name =   \nport = x"), ("Player".to_owned(), darner_mp::DEFAULT_COOP_PORT));
        assert_eq!(parse("name = abcdefghijklmnopq").0, "abcdefghijkl");
    }

    fn settings() -> PathBuf {
        let d = std::env::temp_dir().join(format!("native-online-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d.join("settings.ini")
    }

    #[test]
    fn every_page_has_menyoos_rows_and_back_climbs_to_the_first() {
        let s = settings();
        crate::online::leave();
        set_page(Page::Root);
        assert_eq!(
            rows(&s),
            [Row::HostStory, Row::PartySize, Row::HostFreeRoam, Row::JoinCode, Row::JoinPassword, Row::Open(Page::Lobbies), Row::Open(Page::Players), Row::Open(Page::Session)]
        );
        set_page(Page::Session);
        let session = rows(&s);
        assert_eq!(session.len(), 15);
        assert!(session.ends_with(&[Row::Open(Page::Chat), Row::Open(Page::Party), Row::Open(Page::Net)]));
        set_page(Page::Players);
        assert_eq!(rows(&s), [Row::NoSession]);
        set_page(Page::Chat);
        assert_eq!(rows(&s).len(), 1 + coop::COOP_QUICK_CHAT_PRESETS.len());
        assert_eq!(parent(Page::Player(7)), Some(Page::Players));
        assert_eq!(parent(Page::Net), Some(Page::Session));
        assert_eq!(parent(Page::Session), Some(Page::Root));
        assert_eq!(parent(Page::Root), None);
        set_page(Page::Root);
    }

    #[test]
    fn rows_that_need_words_open_the_text_box() {
        let s = settings();
        for (row, field) in [(Row::JoinCode, Field::Code), (Row::JoinPassword, Field::JoinPassword), (Row::Name, Field::Name), (Row::Say, Field::Chat), (Row::Password, Field::RoomPassword), (Row::Relay, Field::Relay), (Row::JoinAddr, Field::Addr), (Row::LobbyName, Field::LobbyName)] {
            assert_eq!(run(&s, row, 0), Done::Type(field), "{row:?}");
            // Left and right on them do nothing.
            assert_eq!(run(&s, row, 1), Done::Quiet, "{row:?}");
        }
        assert_eq!(field(&s, Field::RoomPassword).2, true);
        assert_eq!(field(&s, Field::Chat).1, 120);
    }

    #[test]
    fn the_name_typed_is_kept_to_24_bytes_and_saved() {
        let s = settings();
        let note = commit(&s, Field::Name, "  ABCDEFGHIJKLMNOPQRSTUVWXYZ  ");
        assert!(note.contains("ABCDEFGHIJKLMNOPQRSTUVWX"), "{note}");
        assert_eq!(name(&s), "ABCDEFGHIJKLMNOPQRSTUVWX");
        let saved = std::fs::read_to_string(dir(&s).join("menyooConfig.ini")).unwrap_or_default();
        assert!(saved.contains("ABCDEFGHIJKLMNOPQRSTUVWX"));
    }

    #[test]
    fn max_players_and_caps_step_and_wrap() {
        let s = settings();
        change(&s, |c| c.coop_lobby_max_players = 16);
        run(&s, Row::MaxPlayers, 1);
        assert_eq!(with(&s, |c| c.coop_lobby_max_players), 2);
        run(&s, Row::MaxPlayers, -1);
        assert_eq!(with(&s, |c| c.coop_lobby_max_players), 16);
        assert_eq!(cap_step(12, 0), 16);
        assert_eq!(cap_step(64, 0), 0);
        assert_eq!(cap_step(0, -1), 0);
        assert_eq!(cap_step(5, 1), 6);
    }
}
