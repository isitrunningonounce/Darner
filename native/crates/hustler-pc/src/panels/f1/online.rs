//! F1's Online tab: Menyoo DX12's Online menu, page for page. The pages and rows are Darner's; what plays together is not in this program yet, so
//! every row but the ones that open a page is dim and says so.
use std::path::Path;
use std::sync::Mutex;

use crate::panels::f1::base::core::i18n::text as t;
use crate::panels::f1::base::ready::LATER;

/// A page of the tab: the first, or one opened from it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Page {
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
pub(super) enum Row {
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
pub(super) enum Field {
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
pub(super) enum Done {
    /// A note for the menu's foot.
    Note(String),
    /// The text box is to open for this.
    Type(Field),
    /// A page opened or the row changed in place.
    Quiet,
}

/// What is said with one press.
const QUICK: &[&str] = &["Hop in! Let's roll!", "Follow me!", "Wait up!", "TP to me!", "Nice car!", "Watch out!"];

static PAGE: Mutex<Page> = Mutex::new(Page::Root);

pub(super) fn page() -> Page {
    *PAGE.lock().unwrap_or_else(|e| e.into_inner())
}

pub(super) fn set_page(p: Page) {
    *PAGE.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

/// The page Back goes to from `p` (none from the first).
pub(super) fn parent(p: Page) -> Option<Page> {
    match p {
        Page::Root => None,
        Page::Player(_) => Some(Page::Players),
        Page::Chat | Page::Party | Page::Net => Some(Page::Session),
        _ => Some(Page::Root),
    }
}

/// The page's heading (a locale key).
pub(super) fn section(p: Page) -> &'static str {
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

/// The page's rows, as they are while nobody plays together.
pub(super) fn rows(_: &Path) -> Vec<Row> {
    match page() {
        Page::Root => vec![
            Row::HostStory,
            Row::PartySize,
            Row::HostFreeRoam,
            Row::JoinCode,
            Row::JoinPassword,
            Row::Open(Page::Lobbies),
            Row::Open(Page::Players),
            Row::Open(Page::Session),
        ],
        Page::Players | Page::Player(_) => vec![Row::NoSession],
        Page::Session => vec![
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
        ],
        Page::Chat => std::iter::once(Row::Say).chain((0..QUICK.len() as u8).map(Row::Quick)).collect(),
        Page::Party => vec![Row::Chaos, Row::Race, Row::Tag, Row::Spooner],
        Page::Net => vec![
            Row::Transport,
            Row::Nat,
            Row::Upnp,
            Row::Ipv6,
            Row::Stun,
            Row::Region,
            Row::Probe,
            Row::Relay,
            Row::FairPlay,
            Row::AutoTp,
            Row::VehCap,
            Row::NpcCap,
            Row::LocalRelay,
            Row::LocalRoom,
            Row::DirectHost,
            Row::JoinAddr,
            Row::PasteJoin,
            Row::ScanLan,
        ],
        Page::Lobbies => vec![Row::Refresh, Row::Browser],
    }
}

/// Why a row does nothing. The ones that open a page do.
pub(super) fn not_ready(row: Row) -> Option<&'static str> {
    (!matches!(row, Row::Open(_) | Row::NoSession)).then_some(LATER)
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

/// The row's name as the list shows it.
pub(super) fn label(_: &Path, row: Row) -> String {
    match row {
        Row::Quick(i) => QUICK.get(usize::from(i)).copied().unwrap_or_default().to_owned(),
        _ => t(key(row)).to_owned(),
    }
}

/// An on / off row's state: there is none yet.
pub(super) fn switch(_: &Path, _: Row) -> Option<bool> {
    None
}

/// The row's value as shown.
pub(super) fn value(_: &Path, row: Row) -> String {
    if matches!(row, Row::Open(_)) { "›".to_owned() } else { String::new() }
}

/// The row's help, and the notes under it.
pub(super) fn about(row: Row) -> (String, Vec<String>) {
    let help = match row {
        Row::Open(p) => format!("{}.about", section(p)),
        r => format!("{}.about", key(r)),
    };
    (crate::panels::f1::base::core::i18n::lookup(&help).unwrap_or("").to_owned(), Vec::new())
}

/// What the box for a field starts with, the most letters it takes, and whether it shows dots.
pub(super) fn field(_: &Path, field: Field) -> (String, usize, bool) {
    match field {
        Field::Name | Field::LobbyName => (String::new(), 24, false),
        Field::RoomPassword | Field::JoinPassword => (String::new(), 32, true),
        Field::Chat => (String::new(), 120, false),
        Field::Code | Field::Addr | Field::Relay => (String::new(), 64, false),
    }
}

/// The text box's title (a locale key).
pub(super) fn field_title(field: Field) -> &'static str {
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

/// The words typed for a field: nothing takes them yet.
pub(super) fn commit(_: &Path, _: Field, _: &str) -> String {
    LATER.to_owned()
}

/// Enter, or left and right, on a row.
pub(super) fn run(_: &Path, row: Row, _: i32) -> Done {
    match row {
        Row::Open(p) => {
            set_page(p);
            Done::Quiet
        }
        _ => Done::Note(LATER.to_owned()),
    }
}

/// The text the clipboard has, one line.
pub(super) fn clipboard() -> Option<String> {
    crate::panels::f1::base::clipboard()
}
