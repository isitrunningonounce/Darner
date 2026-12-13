//! Offline XStore: the title licence is active; durable ownership combines
//! DARNER_DLC_OWNED with the title/user's purchase ledger. Local Store Unlock
//! actions persist records; external Store services remain offline.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{c_char, c_void};

use super::xasync::{self, AsyncBlock, E_ILLEGAL_METHOD_CALL};
use super::xgameruntime::{
    Guid, HRESULT, Interface, Methods, Object, S_OK, add_ref, missing, put, put_string, text, token,
};
use super::xpackage;
use crate::runtime;

pub const PROVIDER: Guid = Guid::new(
    0x0dd1_12ac,
    0x7c24,
    0x448c,
    [0xb9, 0x2b, 0x39, 0x60, 0xfb, 0x5b, 0xd3, 0x0c],
);
/// As the title (2026) asks for it; every slot it calls takes
/// the public API's arguments in the 2020 order.
pub const IID_2026: Guid = Guid::new(
    0xb09d_803c,
    0x2414,
    0x4a05,
    [0x82, 0xc6, 0x66, 0xdf, 0xdc, 0x9e, 0x9a, 0x44],
);
/// The same table extended by durables licensing (0x238, 0x240).
pub const DURABLES_IID: Guid = Guid::new(
    0x2d42_fea5,
    0xe71d,
    0x4b76,
    [0x97, 0xcd, 0xc5, 0x0a, 0xfb, 0xb3, 0xae, 0x5d],
);

pub static OBJECT: Object = Object::new("store", &VTABLE);
pub const INTERFACES: &[Interface] = &[
    (PROVIDER, IID_2026, &OBJECT),
    (PROVIDER, DURABLES_IID, &OBJECT),
];

/// The documented "failed to communicate with the store network".
pub const NETWORK_ERROR: HRESULT = 0x8924_5301_u32 as i32;

type This = *const Object;
type Handle = *const c_void;

/// Contexts and product queries hold nothing (queries are always empty),
/// so their handles are fixed addresses. A licence handle says whether it
/// is valid by which address it is.
static CONTEXT: u8 = 0;
static QUERY: u8 = 0;
static VALID: u8 = 0;
static INVALID: u8 = 0;
fn handle(of: &'static u8) -> Handle {
    (of as *const u8).cast()
}

/// Identifies our calls on a block: one per result shape.
static FAILED: u8 = 0;
static QUERY_CALL: u8 = 0;
static LICENSE_CALL: u8 = 0;
static GAME_LICENSE: u8 = 0;

fn offline(block: *mut AsyncBlock, what: &str) -> HRESULT {
    tracing::debug!(what, "store call: offline");
    xasync::finished(block, (&raw const FAILED).cast(), NETWORK_ERROR)
}
/// The result functions of calls that failed: their status.
extern "system" fn status(_: This, block: *mut AsyncBlock) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}

extern "system" fn create_context(_: This, _user: *const c_void, out: *mut Handle) -> HRESULT {
    put(out, handle(&CONTEXT))
}
extern "system" fn close(_: This, _: Handle) {}

extern "system" fn associated_products_async(
    _: This,
    _: Handle,
    _kinds: u32,
    _per_page: u32,
    block: *mut AsyncBlock,
) -> HRESULT {
    if super::offline_store::active() {
        return super::offline_store::begin(
            block,
            _kinds,
            _per_page,
            (&raw const QUERY_CALL).cast(),
        );
    }
    offline(block, "associated products")
}

/// The user owns no add-ons: an empty query.
extern "system" fn entitled_products_async(
    _: This,
    _: Handle,
    _kinds: u32,
    _per_page: u32,
    block: *mut AsyncBlock,
) -> HRESULT {
    if super::offline_store::active() {
        return super::offline_store::begin_owned(
            block,
            _kinds,
            _per_page,
            (&raw const QUERY_CALL).cast(),
        );
    }
    xasync::finished_with(
        block,
        (&raw const QUERY_CALL).cast(),
        Ok(xasync::bytes(handle(&QUERY))),
    )
}
extern "system" fn query_result(_: This, block: *mut AsyncBlock, out: *mut Handle) -> HRESULT {
    xasync::result(block, (&raw const QUERY_CALL).cast(), out)
}
/// Empty by default; the active local catalogue has its own query handles.
extern "system" fn enumerate_products(
    _: This,
    query: Handle,
    context: *mut c_void,
    callback: *const c_void,
) -> HRESULT {
    if let Some(result) = super::offline_store::enumerate(query, context, callback) {
        return result;
    }
    S_OK
}
extern "system" fn has_more_pages(_: This, _: Handle) -> bool {
    false
}
/// There is no next page to ask for.
extern "system" fn next_page_async(_: This, _: Handle, block: *mut AsyncBlock) -> HRESULT {
    xasync::finished(block, (&raw const QUERY_CALL).cast(), E_ILLEGAL_METHOD_CALL)
}

fn license_for(owned: bool, block: *mut AsyncBlock) -> HRESULT {
    let license = handle(if owned { &VALID } else { &INVALID });
    xasync::finished_with(
        block,
        (&raw const LICENSE_CALL).cast(),
        Ok(xasync::bytes(license)),
    )
}
/// Only the game's own package is installed, so only its licence is valid.
extern "system" fn license_for_package_async(
    _: This,
    _: Handle,
    package: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    let package = text(package).unwrap_or_default();
    let ours = package == xpackage::identifier();
    if !ours {
        tracing::info!(package, "store: the title asked for another package's licence");
    }
    license_for(ours || *owned_dlc() == OwnedDlc::All, block)
}
/// A title/user-scoped ledger beside saves, shared by all builds using this
/// data directory. Startup reads records without creating any ownership.
pub fn configure_ownership(title: &crate::runtime::Title) {
    let path = title
        .storage
        .with_file_name("darner-store")
        .join(format!("{:016X}", super::xuser::XUID))
        .join("purchases.json");
    let result = local_ownership::Ledger::open(path, title.id, super::xuser::XUID);
    match &result {
        Ok(ledger) => {
            tracing::info!(path = %ledger.path.display(), owned = ledger.records.len(), "store: local ownership loaded")
        }
        Err(error) => {
            tracing::error!(%error, "store: local ownership unavailable; purchase writes disabled")
        }
    }
    *LOCAL_OWNERSHIP.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
}

static LOCAL_OWNERSHIP: std::sync::Mutex<Option<Result<local_ownership::Ledger, String>>> =
    std::sync::Mutex::new(None);

pub(super) fn owns(id: &str) -> bool {
    owns_with_policy(id, owned_dlc(), |id| {
        LOCAL_OWNERSHIP
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .is_some_and(|l| l.records.contains_key(&id.to_ascii_uppercase()))
    })
}

fn owns_with_policy(id: &str, policy: &OwnedDlc, saved: impl FnOnce(&str) -> bool) -> bool {
    policy.contains(id) || saved(id)
}

pub(super) fn local_purchase(id: &str) -> Result<(), String> {
    // This entry is for our local catalogue's durable products only. Ordinary
    // XStore purchase APIs remain offline and never call this function.
    if !super::offline_store::active()
        || !super::offline_store::products()
            .iter()
            .any(|p| p.store_id.to_string_lossy().eq_ignore_ascii_case(id))
    {
        return Err("Product is not in the active local catalogue".into());
    }
    let mut guard = LOCAL_OWNERSHIP.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_mut() {
        Some(Ok(ledger)) => ledger.buy(id),
        Some(Err(error)) => Err(error.clone()),
        None => Err("Local ownership is not initialized".into()),
    }
}

mod local_ownership {
    use serde_json::{Value, json};
    use std::{
        collections::BTreeMap,
        fs::{self, File, OpenOptions},
        io::Write,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };
    const LIMIT: u64 = 1 << 20;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    pub(super) struct Ledger {
        pub path: PathBuf,
        title: u32,
        user: u64,
        pub records: BTreeMap<String, Value>,
    }
    fn id(s: &str) -> Result<String, String> {
        if s.is_empty()
            || s.len() > 64
            || !s
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.:".contains(&c))
        {
            return Err("Invalid product ID".into());
        }
        Ok(s.to_ascii_uppercase())
    }
    impl Ledger {
        pub fn open(path: PathBuf, title: u32, user: u64) -> Result<Self, String> {
            let mut ledger = Self {
                path,
                title,
                user,
                records: BTreeMap::new(),
            };
            ledger.records = ledger.read()?;
            Ok(ledger)
        }
        fn read(&self) -> Result<BTreeMap<String, Value>, String> {
            let file = match File::open(&self.path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
                Err(e) => return Err(e.to_string()),
            };
            if file.metadata().map_err(|e| e.to_string())?.len() > LIMIT {
                return Err("Purchase file exceeds size limit".into());
            }
            let value: Value =
                serde_json::from_reader(file).map_err(|e| format!("Invalid purchase JSON: {e}"))?;
            if value["version"].as_u64() != Some(1)
                || value["title_id"] != format!("{:08X}", self.title)
                || value["user_id"] != format!("{:016X}", self.user)
            {
                return Err("Purchase file version, title or user does not match".into());
            }
            let rows = value["purchases"]
                .as_array()
                .ok_or("Missing purchases array")?;
            if rows.len() > 4096 {
                return Err("Too many purchase records".into());
            }
            let mut records = BTreeMap::new();
            for row in rows {
                let key = id(row["store_id"].as_str().ok_or("Missing product ID")?)?;
                if row["kind"] != "durable"
                    || row["recorded_at_unix"].as_u64().is_none()
                    || !matches!(
                        row["source"].as_str(),
                        Some("local_purchase" | "legacy_LARP_OWNED")
                    )
                    || records.insert(key, row.clone()).is_some()
                {
                    return Err("Invalid or duplicate purchase record".into());
                }
            }
            Ok(records)
        }
        pub fn buy(&mut self, product: &str) -> Result<(), String> {
            let key = id(product)?;
            if self.records.contains_key(&key) {
                return Ok(());
            }
            darner_core::policy::ensure_outside_repo(&self.path).map_err(|e| e.to_string())?;
            let parent = self.path.parent().ok_or("Missing purchase directory")?;
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            let mut options = OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(0);
            }
            // An exclusive Windows handle releases on crash; the empty lock
            // file may remain, but cannot become a stale create_new lock.
            let _lock = options
                .open(self.path.with_extension("lock"))
                .map_err(|e| format!("Purchase file is busy or unavailable: {e}"))?;
            let mut records = self.read()?; // Merge another process's committed purchases.
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|e| e.to_string())?
                .as_secs();
            records.entry(key.clone()).or_insert_with(|| json!({"store_id":key,"name":super::super::offline_store::products().iter().find(|p| p.store_id.to_string_lossy() == key).map(|p|p.title.to_string_lossy().into_owned()).unwrap_or_else(||key.clone()),"kind":"durable","source":"local_purchase","recorded_at_unix":now}));
            if records.len() > 4096 {
                return Err("Too many purchase records".into());
            }
            let value = json!({"version":1,"title_id":format!("{:08X}",self.title),"user_id":format!("{:016X}",self.user),"purchases":records.values().collect::<Vec<_>>()});
            let mut bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
            bytes.push(b'\n');
            if bytes.len() as u64 > LIMIT {
                return Err("Purchase file exceeds size limit".into());
            }
            let temp = parent.join(format!(
                "purchases.{}.{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let save = (|| {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temp)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
                drop(file);
                replace(&temp, &self.path)
            })();
            if let Err(error) = save {
                let _ = fs::remove_file(&temp);
                return Err(format!("Purchase was not saved: {error}"));
            }
            self.records = records; // Ownership changes only after durable replacement.
            Ok(())
        }
    }
    fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows_sys::Win32::Storage::FileSystem::{
                MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
            };
            let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
            let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: both paths are live, NUL-terminated native strings.
            if unsafe {
                MoveFileExW(
                    from.as_ptr(),
                    to.as_ptr(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
            } == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }
        #[cfg(not(windows))]
        {
            fs::rename(from, to)
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use super::super::super::offline_store::{ULTIMATE_STORE_ID, VINTAGE_STORE_ID};

        fn first_id() -> &'static str {
            ULTIMATE_STORE_ID.to_str().unwrap()
        }
        fn second_id() -> &'static str {
            VINTAGE_STORE_ID.to_str().unwrap()
        }
        struct Temp(PathBuf);
        impl Temp {
            fn new() -> Self {
                let path = std::env::temp_dir().join(format!(
                    "darner-purchases-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                fs::create_dir(&path).unwrap();
                Self(path)
            }
            fn path(&self) -> PathBuf {
                self.0.join("purchases.json")
            }
        }
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        fn open(t: &Temp) -> Ledger {
            Ledger::open(t.path(), 0x12345678, 9).unwrap()
        }
        #[test]
        fn both_catalogue_purchases_survive_reopening() {
            let t = Temp::new();
            let mut ledger = open(&t);
            ledger.buy(&first_id().to_ascii_lowercase()).unwrap();
            ledger.buy(&second_id().to_ascii_lowercase()).unwrap();
            drop(ledger);
            let restored = open(&t);
            assert_eq!(restored.records.len(), 2);
            for id in [first_id(), second_id()] {
                assert_eq!(restored.records[id]["source"], "local_purchase");
            }
        }

        #[test]
        fn compatible_record_sources_remain_readable_without_importing_ids() {
            let t = Temp::new();
            open(&t).buy(first_id()).unwrap();
            let mut value: Value = serde_json::from_slice(&fs::read(t.path()).unwrap()).unwrap();
            value["purchases"][0]["source"] = json!("legacy_LARP_OWNED");
            let bytes = serde_json::to_vec_pretty(&value).unwrap();
            fs::write(t.path(), &bytes).unwrap();
            let mut ledger = open(&t);
            assert_eq!(fs::read(t.path()).unwrap(), bytes);
            assert_eq!(ledger.records.len(), 1);
            ledger.buy(second_id()).unwrap();
            let restored = open(&t);
            assert_eq!(restored.records.len(), 2);
            assert_eq!(
                restored.records[first_id()]["source"],
                "legacy_LARP_OWNED"
            );
            assert_eq!(restored.records[second_id()]["source"], "local_purchase");
        }

        #[test]
        fn catalogue_id_can_be_bought_persisted_and_not_unlocked_twice() {
            let t = Temp::new();
            let mut l = open(&t);
            l.buy(first_id()).unwrap();
            let bytes = fs::read(t.path()).unwrap();
            l.buy(&first_id().to_ascii_lowercase()).unwrap();
            assert_eq!(fs::read(t.path()).unwrap(), bytes);
            assert!(open(&t).records.contains_key(first_id()));
        }
        #[test]
        fn independent_writers_merge_existing_purchases_without_lost_updates() {
            let t = Temp::new();
            let mut a = open(&t);
            let mut b = open(&t);
            a.buy(first_id()).unwrap();
            b.buy(second_id()).unwrap();
            assert_eq!(open(&t).records.len(), 2);
        }
        #[test]
        fn corrupt_future_foreign_and_duplicate_ledgers_are_never_overwritten() {
            let t = Temp::new();
            let mut l = open(&t);
            l.buy(first_id()).unwrap();
            let good: Value = serde_json::from_slice(&fs::read(t.path()).unwrap()).unwrap();
            let mut cases = vec![b"{broken".to_vec()];
            for key in ["version", "title_id", "user_id"] {
                let mut v = good.clone();
                v[key] = json!("unsupported");
                cases.push(serde_json::to_vec(&v).unwrap());
            }
            let mut duplicate = good.clone();
            duplicate["purchases"]
                .as_array_mut()
                .unwrap()
                .push(good["purchases"][0].clone());
            cases.push(serde_json::to_vec(&duplicate).unwrap());
            for bytes in cases {
                fs::write(t.path(), &bytes).unwrap();
                assert!(Ledger::open(t.path(), 0x12345678, 9).is_err());
                assert!(l.buy(second_id()).is_err());
                assert!(!l.records.contains_key(second_id()));
                assert_eq!(fs::read(t.path()).unwrap(), bytes);
            }
        }
        #[test]
        fn invalid_ids_and_oversize_ledgers_are_rejected() {
            let t = Temp::new();
            let mut l = open(&t);
            for bad in ["", "../elsewhere", "with space", "\\server", "id/child"] {
                assert!(l.buy(bad).is_err());
            }
            assert!(!t.path().exists());
            fs::write(t.path(), vec![b' '; LIMIT as usize + 1]).unwrap();
            assert!(Ledger::open(t.path(), 0x12345678, 9).is_err());
        }
        #[cfg(windows)]
        #[test]
        fn failed_atomic_replace_preserves_old_disk_and_memory_and_removes_temp_file() {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
            let t = Temp::new();
            let mut l = open(&t);
            l.buy(first_id()).unwrap();
            let before = fs::read(t.path()).unwrap();
            let held = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(t.path())
                .unwrap();
            assert!(l.buy(second_id()).is_err());
            assert_eq!(fs::read(t.path()).unwrap(), before);
            assert!(!l.records.contains_key(second_id()));
            assert!(
                !fs::read_dir(&t.0).unwrap().any(|e| e
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "tmp"))
            );
            drop(held);
            l.buy(second_id()).unwrap();
            assert_eq!(open(&t).records.len(), 2);
        }
        #[cfg(windows)]
        #[test]
        fn concurrent_writer_handle_returns_error_without_granting_ownership() {
            use std::os::windows::fs::OpenOptionsExt;
            let t = Temp::new();
            let mut l = open(&t);
            let held = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .share_mode(0)
                .open(t.path().with_extension("lock"))
                .unwrap();
            assert!(l.buy(first_id()).is_err());
            assert!(l.records.is_empty());
            assert!(!t.path().exists());
            drop(held);
            l.buy(first_id()).unwrap();
        }
        #[test]
        fn persisted_purchase_drives_the_existing_sdk_license_result_after_reload() {
            let t = Temp::new();
            open(&t).buy(first_id()).unwrap();
            let l = open(&t);
            let mut block = super::super::AsyncBlock {
                queue: std::ptr::null(),
                context: std::ptr::null_mut(),
                callback: None,
                internal: [0; 4],
            };
            for id in [first_id(), "UNKNOWN"] {
                let owned = l.records.contains_key(id);
                assert_eq!(super::super::license_for(owned, &mut block), 0);
                let mut license = std::ptr::null();
                assert_eq!(
                    super::super::license_result(&super::super::OBJECT, &mut block, &mut license),
                    0
                );
                assert_eq!(
                    super::super::is_license_valid(&super::super::OBJECT, license),
                    owned
                );
            }
        }
    }
}

/// `DARNER_DLC_OWNED`: the add-ons the player owns on their console, which an offline
/// PC cannot ask the store about. `1`/`all` for every add-on the title asks after, or
/// store ids separated by commas or spaces; unset or `0`, none (the default).
#[derive(Debug, PartialEq, Eq)]
enum OwnedDlc {
    None,
    All,
    Ids(Vec<String>),
}

fn parse_owned_dlc(raw: Option<&str>) -> OwnedDlc {
    let Some(raw) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return OwnedDlc::None;
    };
    match raw.to_ascii_lowercase().as_str() {
        "0" | "off" | "false" | "no" => OwnedDlc::None,
        "1" | "on" | "true" | "yes" | "all" => OwnedDlc::All,
        _ => OwnedDlc::Ids(
            raw.split(|c: char| c == ',' || c.is_whitespace())
                .filter(|id| !id.is_empty())
                .map(str::to_ascii_uppercase)
                .collect(),
        ),
    }
}

fn owned_dlc() -> &'static OwnedDlc {
    static OWNED: std::sync::OnceLock<OwnedDlc> = std::sync::OnceLock::new();
    OWNED.get_or_init(|| {
        let owned = parse_owned_dlc(std::env::var("DARNER_DLC_OWNED").ok().as_deref());
        if owned != OwnedDlc::None {
            tracing::info!(?owned, "store: add-ons owned on the player's console count as owned (DARNER_DLC_OWNED)");
        }
        owned
    })
}

impl OwnedDlc {
    fn contains(&self, store_id: &str) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Ids(ids) => ids.iter().any(|id| id.eq_ignore_ascii_case(store_id)),
        }
    }
}

/// Each store id the title asks after, once in the log: the ids `DARNER_DLC_OWNED` takes.
fn note_store_id(store_id: &str, owned: bool) {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !seen.iter().any(|s| s == store_id) {
        seen.push(store_id.to_owned());
        tracing::info!(store_id, owned, "store: the title asked for an add-on's licence");
    }
}

/// Durable licences use the same saved purchases and configured ownership as the catalogue.
extern "system" fn license_for_durables_async(
    _: This,
    _: Handle,
    store_id: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    let id = text(store_id).unwrap_or_default();
    let owned = owns(&id);
    note_store_id(&id, owned);
    license_for(owned, block)
}
extern "system" fn license_result(_: This, block: *mut AsyncBlock, out: *mut Handle) -> HRESULT {
    xasync::result(block, (&raw const LICENSE_CALL).cast(), out)
}
extern "system" fn is_license_valid(_: This, license: Handle) -> bool {
    license == handle(&VALID)
}

/// The game licence, as the public API lays it out.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct GameLicense {
    pub sku_store_id: [u8; 18],
    pub is_active: bool,
    pub is_trial_owned_by_this_user: bool,
    pub is_disc_license: bool,
    pub is_trial: bool,
    pub trial_seconds_remaining: u32,
    pub trial_unique_id: [u8; 64],
    pub expiration: i64,
}

/// A full, active licence for the game's SKU (`<store id>/0010`, the
/// store's first SKU), not a trial, without expiry.
fn game_license() -> GameLicense {
    let mut sku = [0u8; 18];
    let id = format!("{}/0010", runtime::title().store_id);
    let len = id.len().min(sku.len() - 1);
    sku[..len].copy_from_slice(&id.as_bytes()[..len]);
    GameLicense {
        sku_store_id: sku,
        is_active: true,
        is_trial_owned_by_this_user: false,
        is_disc_license: false,
        is_trial: false,
        trial_seconds_remaining: 0,
        trial_unique_id: [0; 64],
        expiration: 0,
    }
}

extern "system" fn game_license_async(_: This, _: Handle, block: *mut AsyncBlock) -> HRESULT {
    let license = xasync::bytes(game_license());
    xasync::finished_with(block, (&raw const GAME_LICENSE).cast(), Ok(license))
}
extern "system" fn game_license_result(
    _: This,
    block: *mut AsyncBlock,
    out: *mut GameLicense,
) -> HRESULT {
    xasync::result(block, (&raw const GAME_LICENSE).cast(), out)
}

extern "system" fn consumable_balance_async(
    _: This,
    _: Handle,
    _store_id: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "consumable balance")
}
extern "system" fn report_fulfillment_async(
    _: This,
    _: Handle,
    _store_id: *const c_char,
    _quantity: u32,
    _tracking_id: *const c_void,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "consumable fulfillment")
}
/// Collections and purchase ids alike.
extern "system" fn user_id_async(
    _: This,
    _: Handle,
    _ticket: *const c_char,
    _publisher_user_id: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "user store id")
}
extern "system" fn size_status(_: This, block: *mut AsyncBlock, _out: *mut usize) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}
extern "system" fn string_status(
    _: This,
    block: *mut AsyncBlock,
    _: usize,
    _: *mut c_char,
) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}
extern "system" fn count_status(_: This, block: *mut AsyncBlock, _out: *mut u32) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}
extern "system" fn array_status(
    _: This,
    block: *mut AsyncBlock,
    _: u32,
    _: *mut c_void,
) -> HRESULT {
    xasync::XAsyncGetStatus(block, false)
}

extern "system" fn purchase_ui_async(
    _: This,
    _: Handle,
    _store_id: *const c_char,
    _name: *const c_char,
    _json: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "purchase page")
}
extern "system" fn product_page_ui_async(
    _: This,
    _: Handle,
    _store_id: *const c_char,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "product page")
}
extern "system" fn redeem_ui_async(
    _: This,
    _: Handle,
    _token: *const c_char,
    _allowed: *const *const c_char,
    _allowed_count: usize,
    _disallow_csv: bool,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "redeem page")
}
extern "system" fn updates_async(_: This, _: Handle, block: *mut AsyncBlock) -> HRESULT {
    offline(block, "update check")
}
/// Installing updates or packages by id alike.
extern "system" fn install_async(
    _: This,
    _: Handle,
    _ids: *const *const c_char,
    _count: usize,
    block: *mut AsyncBlock,
) -> HRESULT {
    offline(block, "package download")
}

/// The game's own store id maps to its installation; nothing else is
/// installed.
extern "system" fn package_identifier(
    _: This,
    store_id: *const c_char,
    size: usize,
    buffer: *mut u8,
) -> HRESULT {
    let title = runtime::title();
    match text(store_id) {
        Some(id) if !title.store_id.is_empty() && id == title.store_id => {
            put_string(&xpackage::identifier(), size, buffer, std::ptr::null_mut())
        }
        _ => xpackage::NO_PACKAGE,
    }
}

/// Licences never change offline, so these callbacks never run.
extern "system" fn register(
    _: This,
    _: Handle,
    _queue: *const c_void,
    _context: *mut c_void,
    _callback: *const c_void,
    out: *mut u64,
) -> HRESULT {
    put(out, token())
}
extern "system" fn unregister(_: This, _: Handle, _token: u64, _wait: bool) -> bool {
    true
}

static VTABLE: Methods<76> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    create_context as *const (),             // 0x18
    close as *const (),                      // 0x20
    associated_products_async as *const (),  // 0x28
    query_result as *const (),               // 0x30
    missing::<7> as *const (),               // 0x38 products by id
    missing::<8> as *const (),               // 0x40
    entitled_products_async as *const (),    // 0x48
    query_result as *const (),               // 0x50
    missing::<11> as *const (),              // 0x58 product for the game
    missing::<12> as *const (),              // 0x60
    missing::<13> as *const (),              // 0x68 product for a package
    missing::<14> as *const (),              // 0x70
    enumerate_products as *const (),         // 0x78
    has_more_pages as *const (),             // 0x80
    next_page_async as *const (),            // 0x88
    query_result as *const (),               // 0x90
    close as *const (),                      // 0x98 a product query
    license_for_package_async as *const (),  // 0xa0
    license_result as *const (),             // 0xa8
    is_license_valid as *const (),           // 0xb0
    close as *const (),                      // 0xb8 a licence
    missing::<24> as *const (),              // 0xc0 can acquire for store id
    missing::<25> as *const (),              // 0xc8
    missing::<26> as *const (),              // 0xd0 can acquire for package
    missing::<27> as *const (),              // 0xd8
    game_license_async as *const (),         // 0xe0
    game_license_result as *const (),        // 0xe8
    missing::<30> as *const (),              // 0xf0 add-on licences
    missing::<31> as *const (),              // 0xf8
    missing::<32> as *const (),              // 0x100
    consumable_balance_async as *const (),   // 0x108
    status as *const (),                     // 0x110
    report_fulfillment_async as *const (),   // 0x118
    missing::<36> as *const (),              // 0x120
    user_id_async as *const (),              // 0x128 collections id
    size_status as *const (),                // 0x130
    string_status as *const (),              // 0x138
    user_id_async as *const (),              // 0x140 purchase id
    size_status as *const (),                // 0x148
    string_status as *const (),              // 0x150
    missing::<43> as *const (),              // 0x158 licence token
    missing::<44> as *const (),              // 0x160
    missing::<45> as *const (),              // 0x168
    missing::<46> as *const (),              // 0x170
    missing::<47> as *const (),              // 0x178
    missing::<48> as *const (),              // 0x180
    purchase_ui_async as *const (),          // 0x188
    missing::<50> as *const (),              // 0x190
    missing::<51> as *const (),              // 0x198 rate and review
    missing::<52> as *const (),              // 0x1a0
    redeem_ui_async as *const (),            // 0x1a8
    missing::<54> as *const (),              // 0x1b0
    updates_async as *const (),              // 0x1b8
    count_status as *const (),               // 0x1c0
    array_status as *const (),               // 0x1c8
    missing::<58> as *const (),              // 0x1d0 download updates
    missing::<59> as *const (),              // 0x1d8
    install_async as *const (),              // 0x1e0 updates
    status as *const (),                     // 0x1e8
    install_async as *const (),              // 0x1f0 packages by store id
    count_status as *const (),               // 0x1f8
    array_status as *const (),               // 0x200
    package_identifier as *const (),         // 0x208
    register as *const (),                   // 0x210 game licence changed
    unregister as *const (),                 // 0x218
    register as *const (),                   // 0x220 package licence lost
    unregister as *const (),                 // 0x228
    missing::<70> as *const (),              // 0x230
    license_for_durables_async as *const (), // 0x238
    license_result as *const (),             // 0x240
    missing::<73> as *const (),              // 0x248 associated products page
    missing::<74> as *const (),              // 0x250
    product_page_ui_async as *const (),      // 0x258
]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_policy_and_saved_unlocks_share_one_effective_view() {
        use super::super::offline_store::{ULTIMATE_STORE_ID, VINTAGE_STORE_ID};
        let first = ULTIMATE_STORE_ID.to_str().unwrap();
        let second = VINTAGE_STORE_ID.to_str().unwrap();
        let policy = parse_owned_dlc(Some(&first.to_ascii_lowercase()));
        let saved = |id: &str| id.eq_ignore_ascii_case(second);
        assert!(owns_with_policy(first, &policy, saved));
        assert!(owns_with_policy(second, &policy, saved));
        assert!(owns_with_policy(&second.to_ascii_lowercase(), &OwnedDlc::None, saved));
        assert!(!owns_with_policy(first, &OwnedDlc::None, saved));
        assert!(!owns_with_policy("UNKNOWN_PRODUCT", &policy, saved));
        assert!(owns_with_policy(first, &OwnedDlc::All, |_| panic!("all bypasses the ledger")));
        assert!(owns_with_policy(first, &policy, |_| panic!("configured IDs bypass the ledger")));
        assert!(!owns_with_policy(second, &OwnedDlc::None, |_| false));
    }

    #[test]
    fn owned_dlc_setting_reads_off_all_and_store_ids() {
        assert_eq!(parse_owned_dlc(None), OwnedDlc::None);
        assert_eq!(parse_owned_dlc(Some(" 0 ")), OwnedDlc::None);
        assert_eq!(parse_owned_dlc(Some("")), OwnedDlc::None);
        assert_eq!(parse_owned_dlc(Some("1")), OwnedDlc::All);
        assert_eq!(parse_owned_dlc(Some("All")), OwnedDlc::All);
        assert_eq!(
            parse_owned_dlc(Some("9abc12345678, 9XYZ00000000  9q")),
            OwnedDlc::Ids(vec!["9ABC12345678".into(), "9XYZ00000000".into(), "9Q".into()])
        );
    }
    #[test]
    fn store_unlocks_persist_without_owned_overrides() {
        let first = super::super::offline_store::ULTIMATE_STORE_ID;
        let second = super::super::offline_store::VINTAGE_STORE_ID;
        // Each child owns the process-wide Store state; parallel tests cannot
        // inherit its activated catalogue or purchase ledger.
        if std::env::var_os("STORE_OWNERSHIP_TEST_CHILD").is_none() {
            let marker = std::env::temp_dir().join(format!("darner-store-child-{}.ok", std::process::id()));
            let _ = std::fs::remove_file(&marker);
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "modules::xstore::tests::store_unlocks_persist_without_owned_overrides", "--nocapture"])
                .env("STORE_OWNERSHIP_TEST_CHILD", "1")
                .env_remove("DARNER_DLC_OWNED")
                .env("STORE_OWNERSHIP_MARKER", &marker)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(std::fs::read(&marker).unwrap(), b"ownership verified");
            std::fs::remove_file(marker).unwrap();
            return;
        }
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = Temp(
            std::env::temp_dir().join(format!("darner-store-only-{}-{unique}", std::process::id())),
        );
        std::fs::create_dir(&root.0).unwrap();
        let mut title = crate::runtime::Title::from_manifest("");
        title.id = 0x12345678;
        title.storage = root.0.join("storage");
        let path = title
            .storage
            .with_file_name("darner-store")
            .join(format!("{:016X}", super::super::xuser::XUID))
            .join("purchases.json");
        fn licensed(id: &std::ffi::CStr) -> bool {
            let mut block = AsyncBlock {
                queue: std::ptr::null(),
                context: std::ptr::null_mut(),
                callback: None,
                internal: [0; 4],
            };
            assert_eq!(
                license_for_durables_async(&OBJECT, handle(&CONTEXT), id.as_ptr(), &mut block),
                S_OK
            );
            let mut license = std::ptr::null();
            assert_eq!(license_result(&OBJECT, &mut block, &mut license), S_OK);
            is_license_valid(&OBJECT, license)
        }
        configure_ownership(&title);
        assert!(!path.exists());
        assert!(!licensed(first) && !licensed(second));
        assert!(local_purchase(first.to_str().unwrap()).is_err());
        super::super::offline_store::installed();
        super::super::offline_store::arm();
        assert!(local_purchase("UNKNOWN_PRODUCT").is_err());
        local_purchase(&first.to_str().unwrap().to_ascii_lowercase()).unwrap();
        assert!(licensed(first) && !licensed(second));
        configure_ownership(&title);
        assert!(licensed(first) && !licensed(second));
        local_purchase(second.to_str().unwrap()).unwrap();
        configure_ownership(&title);
        assert!(licensed(first) && licensed(second));
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let purchases = value["purchases"].as_array().unwrap();
        assert_eq!(purchases.len(), 2);
        assert!(
            purchases
                .iter()
                .all(|row| row["source"] == "local_purchase")
        );
        std::fs::remove_file(&path).unwrap();
        configure_ownership(&title);
        assert!(!licensed(first) && !licensed(second));
        assert!(!path.exists());
        std::fs::write(std::env::var_os("STORE_OWNERSHIP_MARKER").unwrap(), b"ownership verified").unwrap();
    }

    #[test]
    fn local_query_does_not_replace_existing_licence_or_entitlement_results() {
        let mut block = AsyncBlock {
            queue: std::ptr::null(),
            context: std::ptr::null_mut(),
            callback: None,
            internal: [0; 4],
        };
        assert_eq!(
            super::super::offline_store::begin(&mut block, 2, 25, (&raw const QUERY_CALL).cast()),
            S_OK
        );
        let mut query = std::ptr::null();
        assert_eq!(query_result(&OBJECT, &mut block, &mut query), S_OK);
        assert_ne!(query, handle(&QUERY));
        for owned in [false, true, false] {
            assert_eq!(license_for(owned, &mut block), S_OK);
            let mut licence = std::ptr::null();
            assert_eq!(license_result(&OBJECT, &mut block, &mut licence), S_OK);
            assert_eq!(is_license_valid(&OBJECT, licence), owned);
        }
        assert_eq!(
            entitled_products_async(&OBJECT, handle(&CONTEXT), 2, 25, &mut block),
            S_OK
        );
        assert_eq!(query_result(&OBJECT, &mut block, &mut query), S_OK);
        assert_eq!(query, handle(&QUERY));
    }
    #[test]
    fn failed_catalogue_and_empty_entitlements_remain_unchanged() {
        let mut block = AsyncBlock {
            queue: std::ptr::null(),
            context: std::ptr::null_mut(),
            callback: None,
            internal: [0; 4],
        };
        assert_eq!(
            associated_products_async(&OBJECT, handle(&CONTEXT), 7, 25, &mut block),
            S_OK
        );
        assert_eq!(status(&OBJECT, &mut block), NETWORK_ERROR);
        assert_eq!(
            query_result(&OBJECT, &mut block, std::ptr::null_mut()),
            NETWORK_ERROR
        );
        // The same block can still be reused, after a failed query.
        assert_eq!(
            entitled_products_async(&OBJECT, handle(&CONTEXT), 7, 25, &mut block),
            S_OK
        );
        let mut query = std::ptr::null();
        assert_eq!(query_result(&OBJECT, &mut block, &mut query), S_OK);
        assert_eq!(query, handle(&QUERY));
        assert!(!has_more_pages(&OBJECT, query));
        assert_eq!(
            enumerate_products(&OBJECT, query, std::ptr::null_mut(), std::ptr::null()),
            S_OK
        );
    }
    #[test]
    fn invalid_output_still_returns_invalid_argument() {
        assert_eq!(
            create_context(&OBJECT, std::ptr::null(), std::ptr::null_mut()),
            xasync::E_INVALIDARG
        );
        assert_eq!(
            associated_products_async(&OBJECT, handle(&CONTEXT), 7, 25, std::ptr::null_mut()),
            xasync::E_INVALIDARG
        );
    }
}
