//! Local Store catalogue, product details and durable ownership.
//! Local durable purchases use xstore ownership; external services stay offline.

use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use super::xasync::{self, AsyncBlock, E_INVALIDARG};
use super::xgameruntime::{HRESULT, S_OK};

const XML_TEMPLATE: &str = include_str!("offline_store.xml");

/// Render once so the native parser and SDK records use the same Store IDs.
pub fn xml() -> &'static str {
    static XML: OnceLock<String> = OnceLock::new();
    XML.get_or_init(|| {
        render_xml(XML_TEMPLATE, ULTIMATE_STORE_ID, VINTAGE_STORE_ID)
            .expect("invalid embedded Store catalogue template or IDs")
    })
}

fn render_xml(template: &str, ultimate: &CStr, vintage: &CStr) -> Result<String, &'static str> {
    if ultimate == vintage {
        return Err("Store IDs must be distinct");
    }
    let mut xml = template.to_owned();
    for (token, id) in [
        ("{{ULTIMATE_STORE_ID}}", ultimate),
        ("{{VINTAGE_STORE_ID}}", vintage),
    ] {
        let id = id.to_str().map_err(|_| "Store ID must be UTF-8")?;
        if id.len() != 12 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("Store ID must contain 12 ASCII letters or digits");
        }
        if xml.matches(token).count() != 1 {
            return Err("Expected exactly one XML token per Store ID");
        }
        xml = xml.replace(token, id);
    }
    if xml.contains("{{") || xml.contains("}}") {
        return Err("Unresolved XML template token");
    }
    Ok(xml)
}
static INSTALLED: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);
// Immutable process-lifetime query handles: no allocation, resources, or mutable
// query state to release. The existing close operation can remain a no-op.
static DURABLE_QUERY: u8 = 1;
static EMPTY_QUERY: u8 = 2;
static OWNED_QUERY: u8 = 3;

pub fn requested() -> bool {
    static REQUESTED: OnceLock<bool> = OnceLock::new();
    *REQUESTED.get_or_init(|| darner_core::switch::on("DARNER_OFFLINE_STORE"))
}

/// Called only after all exact-build hooks have been checked and installed.
pub fn installed() {
    INSTALLED.store(true, Ordering::Release);
}

/// The verified Store script entry activates the catalogue, not general online polling.
pub fn arm() {
    if INSTALLED.load(Ordering::Acquire) {
        ARMED.store(true, Ordering::Release);
    }
}

pub fn active() -> bool {
    ARMED.load(Ordering::Acquire)
}

pub struct ProductSpec {
    pub store_id: &'static std::ffi::CStr,
    pub title: &'static std::ffi::CStr,
    pub description: &'static std::ffi::CStr,
    pub logical_id: &'static str,
    pub uri: &'static std::ffi::CStr,
    pub guid: [u8; 16],
    pub column: &'static std::ffi::CStr,
}

pub const HEADER_ID: [u8; 16] = *b"LOCALSTORE000000";
pub const ITEM_ID: [u8; 16] = *b"LOCALSTORE000002";
pub const PRODUCT_COUNT: usize = 2;
/// Platform product IDs shared by the catalogue, commerce XML and ownership ledger.
pub const ULTIMATE_STORE_ID: &CStr = c"9PN4LLBR8RCH";
pub const VINTAGE_STORE_ID: &CStr = c"9PLVSSH8849X";
static PRODUCTS: [ProductSpec; PRODUCT_COUNT] = [
    ProductSpec {
        store_id: ULTIMATE_STORE_ID,
        title: c"Ultimate Edition Upgrade",
        description: c"Expand your collection with premium vehicles, personalized weapons and fresh styles for Jason and Lucia.",
        logical_id: "local_ultimate_upgrade",
        uri: c"americas://Current/showCommerce?buyCommerce=local_ultimate_upgrade&commerceMode=platformCheckout#Code",
        guid: ITEM_ID,
        column: c"0",
    },
    ProductSpec {
        store_id: VINTAGE_STORE_ID,
        title: c"Vintage Vice City Pack",
        description: c"Bring back the neon with a classic sedan and beachside garage, retro outfits, hairstyles and a tropical weapon pattern.",
        logical_id: "local_vintage_pack",
        uri: c"americas://Current/showCommerce?buyCommerce=local_vintage_pack&commerceMode=platformCheckout#Code",
        guid: *b"LOCALSTORE000003",
        column: c"1",
    },
];
pub fn products() -> &'static [ProductSpec] {
    &PRODUCTS
}
pub fn product_owned(index: usize) -> bool {
    PRODUCTS
        .get(index)
        .is_some_and(|p| super::xstore::owns(&p.store_id.to_string_lossy()))
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
struct CatalogueState {
    visible: bool,
    selected: Option<usize>,
}
impl CatalogueState {
    fn update(&mut self, visible: bool, selected: Option<usize>) -> bool {
        let next = Self {
            visible,
            selected: selected.filter(|i| *i < PRODUCT_COUNT),
        };
        if *self == next {
            return false;
        }
        *self = next;
        true
    }
}
static CATALOGUE: Mutex<CatalogueState> = Mutex::new(CatalogueState {
    visible: false,
    selected: None,
});
static CATALOGUE_DIRTY: AtomicBool = AtomicBool::new(false);

/// Native script callbacks only publish values; never draw under its UI lock.
pub fn catalogue_update(visible: bool, selected: Option<usize>) {
    if CATALOGUE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .update(visible, selected)
    {
        CATALOGUE_DIRTY.store(true, Ordering::Release);
    }
}

fn flush_catalogue() {
    if !CATALOGUE_DIRTY.swap(false, Ordering::AcqRel) {
        return;
    }
    let snapshot = *CATALOGUE.lock().unwrap_or_else(|e| e.into_inner());
    if snapshot.visible
        && let Some(index) = snapshot.selected
    {
        let spec = &PRODUCTS[index];
        let view = Details::from_spec(spec, product_owned(index)).presentation();
        darner_gpu::overlay::show_catalogue(
            darner_gpu::overlay::store::Catalogue {
                title: view.title,
                description: view.description,
                edition: view.edition,
                owned: view.owned,
            }
            .painter(),
        );
    } else {
        darner_gpu::overlay::hide_catalogue();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalRecord {
    Header,
    Item(usize),
}
pub fn local_record(id: &[u8; 16]) -> Option<LocalRecord> {
    if *id == HEADER_ID {
        Some(LocalRecord::Header)
    } else {
        PRODUCTS
            .iter()
            .position(|p| p.guid == *id)
            .map(LocalRecord::Item)
    }
}
impl LocalRecord {
    pub fn product(self) -> Option<&'static ProductSpec> {
        match self {
            Self::Item(i) => PRODUCTS.get(i),
            Self::Header => None,
        }
    }
    pub fn actionable(self) -> bool {
        self.product().is_some()
    }
    pub fn status(self) -> u8 {
        if self.actionable() { 0 } else { 3 }
    }
}

/// Notifications and user-selected actions are different native operations.
/// A notification's flag is not an instruction to open its item's UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailsEvent {
    Notification { flag: u8, parameter: u32 },
    View,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DetailsAction {
    Notification,
    Header,
    Opened,
    AlreadyOpen,
}

/// All displayed values are owned. Nothing from a native callback, converter,
/// or title heap is retained across polls.
#[derive(Debug)]
struct Details {
    title: String,
    description: String,
    store_id: String,
    owned: bool,
    phase: PurchasePhase,
    note: Option<String>,
}

impl Details {
    #[cfg(test)]
    fn local() -> Self {
        Self::from_spec(&PRODUCTS[0], false)
    }
    fn from_spec(spec: &ProductSpec, owned: bool) -> Self {
        Self {
            title: spec.title.to_string_lossy().into_owned(),
            description: spec.description.to_string_lossy().into_owned(),
            store_id: spec.store_id.to_string_lossy().into_owned(),
            owned,
            phase: PurchasePhase::View,
            note: None,
        }
    }

    fn presentation(&self) -> darner_gpu::overlay::store::Details {
        use darner_gpu::overlay::store::{Details, Edition, Phase};
        Details {
            title: self.title.clone(),
            description: self.description.clone(),
            edition: if self.store_id.as_bytes() == VINTAGE_STORE_ID.to_bytes() {
                Edition::Vintage
            } else {
                Edition::Ultimate
            },
            owned: self.owned,
            phase: match self.phase {
                PurchasePhase::View => Phase::View,
                PurchasePhase::Confirm => Phase::Confirm,
                PurchasePhase::Saving => Phase::Saving,
            },
            note: self.note.clone(),
        }
    }

    fn show(&self) {
        darner_gpu::overlay::show_modal_painted(self.presentation().painter());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PurchasePhase {
    View,
    Confirm,
    Saving,
}

#[derive(Default)]
struct DetailsState {
    view: Option<Details>,
    pending: bool,
    held: u32,
    swallow: Option<crate::settings::Swallow>,
    purchase: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
}

#[derive(Debug, PartialEq, Eq)]
enum DetailsEffect {
    Show,
    Hide,
    Purchase,
    None,
}

impl DetailsState {
    fn request(&mut self, record: LocalRecord, event: DetailsEvent) -> DetailsAction {
        // Both false/5000 and true/10000 occur automatically on Store entry.
        // Only the separate native View operation may queue a details panel.
        if !record.actionable() {
            return DetailsAction::Header;
        }
        if matches!(event, DetailsEvent::Notification { .. }) {
            return DetailsAction::Notification;
        }
        if self.view.is_some() || self.swallow.is_some() {
            return DetailsAction::AlreadyOpen;
        }
        let spec = record.product().expect("actionable product");
        self.view = Some(Details::from_spec(
            spec,
            super::xstore::owns(&spec.store_id.to_string_lossy()),
        ));
        self.pending = true;
        DetailsAction::Opened
    }

    fn purchase_finished(&mut self, result: Result<(), String>) {
        if let Some(view) = &mut self.view {
            view.phase = PurchasePhase::View;
            match result {
                Ok(()) => {
                    view.owned = true;
                    view.note = Some("Unlock saved. Available on next launch too.".into());
                }
                Err(error) => {
                    view.note = Some(format!(
                        "Unlock not saved: {}",
                        error.chars().take(43).collect::<String>()
                    ));
                }
            }
        }
    }

    fn capturing(&self) -> bool {
        self.view.is_some() || self.swallow.is_some()
    }

    fn input(
        &mut self,
        held: u32,
        pad_buttons: u32,
        raw_vks: &[u8],
        now: Instant,
    ) -> (bool, DetailsEffect) {
        use crate::settings::{BACK, CONFIRM, Swallow};
        let pressed = held & !self.held;
        self.held = held;
        if let Some(receiver) = &self.purchase {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Unlock worker stopped".into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.purchase = None;
                self.purchase_finished(result);
                return (true, DetailsEffect::Show);
            }
        }
        if self.pending {
            // Queueing happens under the title's native UI lock. Display and
            // input ownership change here, never by blocking that callback.
            self.pending = false;
            return (true, DetailsEffect::Show);
        }
        if let Some(view) = &mut self.view {
            if view.phase == PurchasePhase::Saving {
                return (true, DetailsEffect::None);
            }
            if pressed & BACK != 0 {
                if view.phase == PurchasePhase::Confirm {
                    view.phase = PurchasePhase::View;
                    view.note = None;
                    return (true, DetailsEffect::Show);
                }
                self.view = None;
                self.swallow = Some(Swallow::start(held, pad_buttons, raw_vks, now));
                return (true, DetailsEffect::Hide);
            }
            if pressed & CONFIRM != 0 {
                if view.owned {
                    self.view = None;
                    self.swallow = Some(Swallow::start(held, pad_buttons, raw_vks, now));
                    return (true, DetailsEffect::Hide);
                }
                view.note = None;
                if view.phase == PurchasePhase::Confirm {
                    view.phase = PurchasePhase::Saving;
                    return (true, DetailsEffect::Purchase);
                }
                view.phase = PurchasePhase::Confirm;
                return (true, DetailsEffect::Show);
            }
            return (true, DetailsEffect::None);
        }
        if let Some(swallow) = &self.swallow {
            if swallow.active(held, pad_buttons, raw_vks, now) {
                return (true, DetailsEffect::None);
            }
            self.swallow = None;
        }
        (false, DetailsEffect::None)
    }
}

static DETAILS: Mutex<DetailsState> = Mutex::new(DetailsState {
    view: None,
    pending: false,
    held: 0,
    swallow: None,
    purchase: None,
});
static DETAILS_CAPTURING: AtomicBool = AtomicBool::new(false);

/// Called only for the verified local ID with a complete catalogue. It queues
/// one details view and does not execute showCommerce or touch XStore ownership.
pub fn request_details(record: LocalRecord, event: DetailsEvent) -> DetailsAction {
    let mut state = DETAILS.lock().unwrap_or_else(|e| e.into_inner());
    let action = state.request(record, event);
    DETAILS_CAPTURING.store(state.capturing(), Ordering::Release);
    action
}

/// Includes the bounded post-close release interval, to suppress title mouse
/// routing as well as pad/keyboard input during the same modal lifecycle.
pub fn details_capturing() -> bool {
    DETAILS_CAPTURING.load(Ordering::Acquire)
}

pub fn details_input(held: u32, pad_buttons: u32, raw_vks: &[u8]) -> bool {
    flush_catalogue();
    if !details_capturing() {
        return false;
    }
    let mut state = DETAILS.lock().unwrap_or_else(|e| e.into_inner());
    let (blocked, effect) = state.input(held, pad_buttons, raw_vks, Instant::now());
    match effect {
        DetailsEffect::Show => {
            CATALOGUE_DIRTY.store(true, Ordering::Release);
            if let Some(view) = &state.view {
                view.show();
            }
        }
        DetailsEffect::Purchase => {
            let id = state.view.as_ref().expect("purchase view").store_id.clone();
            let (sender, receiver) = std::sync::mpsc::channel();
            let job = std::thread::Builder::new()
                .name("store purchase".into())
                .spawn(move || {
                    let result = super::xstore::local_purchase(&id);
                    match &result {
                        Ok(()) => tracing::info!(store_id = %id, "local Store purchase saved"),
                        Err(error) => {
                            tracing::error!(store_id = %id, %error, "local Store purchase failed")
                        }
                    }
                    let _ = sender.send(result);
                });
            if let Err(error) = job {
                state.purchase_finished(Err(error.to_string()));
            } else {
                state.purchase = Some(receiver);
            }
            if let Some(view) = &state.view {
                view.show();
            }
        }
        DetailsEffect::Hide => {
            darner_gpu::overlay::hide_modal();
        }
        DetailsEffect::None => {}
    }
    DETAILS_CAPTURING.store(state.capturing(), Ordering::Release);
    blocked
}

#[repr(C)]
pub(crate) struct Price {
    base_price: f32,
    price: f32,
    recurrence_price: f32,
    currency_code: *const c_char,
    formatted_base_price: [u8; 16],
    formatted_price: [u8; 16],
    formatted_recurrence_price: [u8; 16],
    on_sale: bool,
    sale_end: i64,
}

#[repr(C)]
pub(crate) struct Product {
    store_id: *const c_char,
    title: *const c_char,
    description: *const c_char,
    language: *const c_char,
    offer_token: *const c_char,
    link_uri: *const c_char,
    kind: u32,
    price: Price,
    digital_download: bool,
    in_collection: bool,
    keywords_count: u32,
    keywords: *const c_void,
    skus_count: u32,
    skus: *const c_void,
    images_count: u32,
    images: *const c_void,
    videos_count: u32,
    videos: *const c_void,
}

fn product(spec: &ProductSpec) -> Product {
    let mut formatted = [0; 16];
    formatted[..5].copy_from_slice(b"$0.00");
    Product {
        store_id: spec.store_id.as_ptr(),
        title: spec.title.as_ptr(),
        description: spec.description.as_ptr(),
        language: c"en-US".as_ptr(),
        offer_token: c"".as_ptr(),
        link_uri: c"".as_ptr(),
        kind: 2, // XStoreProductKind::Durable; ownership comes from the ledger/explicit IDs.
        price: Price {
            base_price: 0.0,
            price: 0.0,
            recurrence_price: 0.0,
            currency_code: c"USD".as_ptr(),
            formatted_base_price: formatted,
            formatted_price: formatted,
            formatted_recurrence_price: [0; 16],
            on_sale: false,
            sale_end: 0,
        },
        digital_download: false,
        in_collection: super::xstore::owns(&spec.store_id.to_string_lossy()),
        keywords_count: 0,
        keywords: std::ptr::null(),
        skus_count: 0,
        skus: std::ptr::null(),
        images_count: 0,
        images: std::ptr::null(),
        videos_count: 0,
        videos: std::ptr::null(),
    }
}

fn query(kinds: u32) -> *const c_void {
    if kinds & 2 != 0 {
        (&raw const DURABLE_QUERY).cast()
    } else {
        (&raw const EMPTY_QUERY).cast()
    }
}

pub(super) fn begin(
    block: *mut AsyncBlock,
    kinds: u32,
    per_page: u32,
    identity: *const c_void,
) -> HRESULT {
    if per_page == 0 {
        return E_INVALIDARG;
    }
    xasync::finished_with(block, identity, Ok(xasync::bytes(query(kinds))))
}

pub(super) fn begin_owned(
    block: *mut AsyncBlock,
    kinds: u32,
    per_page: u32,
    identity: *const c_void,
) -> HRESULT {
    if per_page == 0 {
        return E_INVALIDARG;
    }
    let query: *const c_void = if kinds & 2 != 0 {
        (&raw const OWNED_QUERY).cast()
    } else {
        (&raw const EMPTY_QUERY).cast()
    };
    xasync::finished_with(block, identity, Ok(xasync::bytes(query)))
}

/// None means an existing unrelated query: preserve its original implementation.
pub(super) fn enumerate(
    handle: *const c_void,
    context: *mut c_void,
    callback: *const c_void,
) -> Option<HRESULT> {
    let owned_only = handle == (&raw const OWNED_QUERY).cast();
    let nonempty = handle == (&raw const DURABLE_QUERY).cast() || owned_only;
    if !nonempty && handle != (&raw const EMPTY_QUERY).cast() {
        return None;
    }
    if callback.is_null() {
        return Some(E_INVALIDARG);
    }
    if nonempty {
        type Callback = extern "system" fn(*const Product, *mut c_void) -> bool;
        // SAFETY: SDK enumeration ABI; all product strings live statically and
        // each product record is live until its synchronous callback returns.
        let callback: Callback = unsafe { std::mem::transmute(callback) };
        for spec in products() {
            let value = product(spec);
            if owned_only && !value.in_collection {
                continue;
            }
            if !callback(&value, context) {
                break;
            }
        }
    }
    Some(S_OK)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn catalogue_only_repaints_for_native_visibility_or_selection_changes() {
        let mut state = CatalogueState::default();
        assert!(!state.update(false, None));
        assert!(state.update(true, Some(0)));
        assert!(!state.update(true, Some(0)));
        assert!(state.update(true, Some(1)));
        assert!(state.update(true, Some(usize::MAX)));
        assert_eq!(state.selected, None);
        assert!(state.update(false, None));
        assert!(!state.visible);
    }

    #[test]
    fn catalogue_ids_match_xml_and_have_distinct_native_bindings() {
        assert_eq!(ULTIMATE_STORE_ID, c"9PN4LLBR8RCH");
        assert_eq!(VINTAGE_STORE_ID, c"9PLVSSH8849X");
        assert_eq!(products().len(), 2);
        assert_eq!(products()[0].store_id, ULTIMATE_STORE_ID);
        assert_eq!(products()[0].title, c"Ultimate Edition Upgrade");
        assert_eq!(products()[1].store_id, VINTAGE_STORE_ID);
        assert_eq!(products()[1].title, c"Vintage Vice City Pack");
        for (i, p) in products().iter().enumerate() {
            assert_eq!(local_record(&p.guid), Some(LocalRecord::Item(i)));
            assert!(xml().contains(&format!(
                "platformProductId=\"{}\"",
                p.store_id.to_str().unwrap()
            )));
            assert!(xml().contains(p.logical_id));
            for other in &products()[i + 1..] {
                assert_ne!(p.guid, other.guid);
                assert_ne!(p.logical_id, other.logical_id);
                assert_ne!(p.store_id, other.store_id);
            }
        }
        assert!(!LocalRecord::Item(usize::MAX).actionable());
    }

    #[test]
    fn purchase_requires_separate_confirmation_and_successful_save_before_owned() {
        use crate::settings::CONFIRM;
        let mut s = DetailsState::default();
        let now = Instant::now();
        s.view = Some(Details::local());
        s.pending = true;
        assert_eq!(s.input(CONFIRM, 1, &[], now).1, DetailsEffect::Show);
        assert_eq!(s.input(CONFIRM, 1, &[], now).1, DetailsEffect::None);
        s.input(0, 0, &[], now);
        assert_eq!(s.input(CONFIRM, 1, &[], now).1, DetailsEffect::Show);
        assert_eq!(s.view.as_ref().unwrap().phase, PurchasePhase::Confirm);
        assert!(!s.view.as_ref().unwrap().owned);
        s.input(0, 0, &[], now);
        assert_eq!(s.input(CONFIRM, 1, &[], now).1, DetailsEffect::Purchase);
        assert!(!s.view.as_ref().unwrap().owned);
        assert_eq!(s.input(CONFIRM, 1, &[], now).1, DetailsEffect::None);
        s.purchase_finished(Ok(()));
        assert!(s.view.as_ref().unwrap().owned);
        assert_eq!(s.view.as_ref().unwrap().phase, PurchasePhase::View);
        assert_eq!(
            s.view.as_ref().unwrap().presentation().note.as_deref(),
            Some("Unlock saved. Available on next launch too.")
        );
    }

    #[test]
    fn purchase_cancel_and_failed_write_leave_the_item_unowned() {
        use crate::settings::{BACK, CONFIRM};
        let mut s = DetailsState::default();
        let now = Instant::now();
        s.view = Some(Details::local());
        s.input(CONFIRM, 1, &[], now);
        s.input(0, 0, &[], now);
        assert_eq!(s.input(BACK, 2, &[], now).1, DetailsEffect::Show);
        assert_eq!(s.view.as_ref().unwrap().phase, PurchasePhase::View);
        assert!(!s.view.as_ref().unwrap().owned);
        s.purchase_finished(Err("disk full".into()));
        assert!(!s.view.as_ref().unwrap().owned);
        assert!(
            s.view
                .as_ref()
                .unwrap()
                .note
                .as_ref()
                .unwrap()
                .contains("disk full")
        );
    }

    #[test]
    fn local_registry_distinguishes_catalogue_cards_and_a_noninteractive_header() {
        assert_eq!(local_record(&HEADER_ID), Some(LocalRecord::Header));
        assert_eq!(local_record(&ITEM_ID), Some(LocalRecord::Item(0)));
        assert!(!LocalRecord::Header.actionable());
        assert_eq!(LocalRecord::Header.status(), 3);
        assert!(LocalRecord::Item(0).actionable());
        assert_eq!(LocalRecord::Item(0).status(), 0);
        for id in [[0; 16], *b"OFFLINE_PRODUCT1", *b"LOCALSTORE000009"] {
            assert_eq!(local_record(&id), None);
        }
    }

    #[test]
    fn availability_queries_and_tracking_do_not_open_details() {
        let mut state = DetailsState::default();
        for _ in 0..10 {
            assert!(LocalRecord::Item(0).actionable());
            assert_eq!(LocalRecord::Item(0).status(), 0);
            for (flag, parameter) in [(0, 5000), (1, 10000), (1, 0), (255, u32::MAX)] {
                assert_eq!(
                    state.request(
                        LocalRecord::Item(0),
                        DetailsEvent::Notification { flag, parameter }
                    ),
                    DetailsAction::Notification,
                );
                assert!(!state.capturing());
            }
            assert_eq!(
                state.request(LocalRecord::Header, DetailsEvent::View),
                DetailsAction::Header
            );
            assert!(!state.capturing());
        }
    }

    #[test]
    fn automatic_true_10000_notification_never_opens_or_reopens_details() {
        let mut state = DetailsState::default();
        let now = Instant::now();
        let notification = DetailsEvent::Notification {
            flag: 1,
            parameter: 10000,
        };
        assert_eq!(
            state.request(LocalRecord::Item(0), notification),
            DetailsAction::Notification
        );
        assert_eq!(state.input(0, 0, &[], now), (false, DetailsEffect::None));
        assert!(state.view.is_none());
        assert_eq!(
            state.request(LocalRecord::Item(0), DetailsEvent::View),
            DetailsAction::Opened
        );
        assert_eq!(state.input(0, 0, &[], now), (true, DetailsEffect::Show));
        assert_eq!(
            state.request(LocalRecord::Item(0), notification),
            DetailsAction::Notification
        );
        assert_eq!(
            state.input(crate::settings::BACK, 0, &[27], now),
            (true, DetailsEffect::Hide)
        );
        assert_eq!(state.input(0, 0, &[], now), (false, DetailsEffect::None));
        assert_eq!(
            state.request(LocalRecord::Item(0), notification),
            DetailsAction::Notification
        );
        assert_eq!(state.input(0, 0, &[], now), (false, DetailsEffect::None));
        assert_eq!(
            state.request(LocalRecord::Item(0), DetailsEvent::View),
            DetailsAction::Opened
        );
    }

    #[test]
    fn modal_queues_once_ignores_opening_confirm_and_restores_input_after_back_release() {
        use crate::settings::{BACK, CONFIRM};
        let mut state = DetailsState::default();
        let now = Instant::now();
        assert_eq!(
            state.request(LocalRecord::Item(0), DetailsEvent::View),
            DetailsAction::Opened
        );
        assert_eq!(
            state.request(LocalRecord::Item(0), DetailsEvent::View),
            DetailsAction::AlreadyOpen
        );
        assert_eq!(
            state.input(CONFIRM, 1, &[13], now),
            (true, DetailsEffect::Show)
        );
        assert_eq!(
            state.input(CONFIRM, 1, &[13], now),
            (true, DetailsEffect::None)
        );
        assert!(state.view.is_some());
        assert_eq!(state.input(0, 0, &[], now), (true, DetailsEffect::None));
        assert_eq!(state.input(BACK, 2, &[], now), (true, DetailsEffect::Hide));
        assert!(!state.pending);
        assert!(state.view.is_none());
        assert_eq!(state.input(BACK, 2, &[], now), (true, DetailsEffect::None));
        assert_eq!(
            state.request(LocalRecord::Item(0), DetailsEvent::View),
            DetailsAction::AlreadyOpen
        );
        assert_eq!(state.input(0, 0, &[], now), (false, DetailsEffect::None));
        assert!(!state.capturing());
        assert_eq!(
            state.request(LocalRecord::Item(0), DetailsEvent::View),
            DetailsAction::Opened
        );
    }

    #[test]
    fn escape_and_confirm_close_without_leaking_keys_and_stuck_release_is_bounded() {
        use crate::settings::{BACK, CONFIRM, SWALLOW_MAX};
        for (held, key) in [(BACK, 27), (CONFIRM, 13)] {
            let mut state = DetailsState::default();
            let now = Instant::now();
            state.request(LocalRecord::Item(0), DetailsEvent::View);
            assert_eq!(state.input(0, 0, &[], now).1, DetailsEffect::Show);
            state.view.as_mut().unwrap().owned = true;
            assert_eq!(state.input(held, 0, &[key], now).1, DetailsEffect::Hide);
            assert!(state.input(held, 0, &[key], now).0);
            assert!(!state.input(held, 0, &[key], now + SWALLOW_MAX).0);
            assert!(!state.capturing());
        }
    }

    #[test]
    fn analog_drift_and_unrelated_keys_do_not_keep_the_details_modal_captured() {
        use crate::settings::{BACK, LEFT, UP};
        let mut state = DetailsState::default();
        let now = Instant::now();
        state.request(LocalRecord::Item(0), DetailsEvent::View);
        state.input(0, 0, &[], now);
        state.input(BACK | LEFT, 0, &[27], now);
        assert!(!state.input(UP, 0, &[65], now).0);
        assert!(!state.capturing());
    }

    #[test]
    fn details_presentation_tracks_catalogue_product_ownership_and_purchase_phase() {
        use darner_gpu::overlay::store::{Edition, Phase};
        for (i, edition) in [Edition::Ultimate, Edition::Vintage]
            .into_iter()
            .enumerate()
        {
            let mut details = Details::from_spec(&PRODUCTS[i], false);
            let view = details.presentation();
            assert_eq!(view.edition, edition);
            assert_eq!(view.title, PRODUCTS[i].title.to_str().unwrap());
            assert_eq!(view.description, PRODUCTS[i].description.to_str().unwrap());
            assert!(!view.owned);
            assert_eq!(view.phase, Phase::View);
            details.phase = PurchasePhase::Confirm;
            assert_eq!(details.presentation().phase, Phase::Confirm);
            details.phase = PurchasePhase::Saving;
            assert_eq!(details.presentation().phase, Phase::Saving);
            details.owned = true;
            details.note = Some("Unlock saved".into());
            assert!(details.presentation().owned);
            assert_eq!(
                details.presentation().note.as_deref(),
                Some("Unlock saved")
            );
        }
    }

    #[test]
    fn console_product_layout_matches_observed_consumer() {
        assert_eq!(size_of::<Price>(), 0x58);
        assert_eq!(std::mem::offset_of!(Price, formatted_price), 0x28);
        assert_eq!(std::mem::offset_of!(Price, on_sale), 0x48);
        assert_eq!(size_of::<Product>(), 0xd0);
        assert_eq!(std::mem::offset_of!(Product, price), 0x38);
        assert_eq!(std::mem::offset_of!(Product, in_collection), 0x91);
        assert_eq!(std::mem::offset_of!(Product, skus_count), 0xa0);
        assert_eq!(std::mem::offset_of!(Product, skus), 0xa8);
    }

    extern "system" fn inspect(value: *const Product, context: *mut c_void) -> bool {
        // SAFETY: tests pass a live count and enumeration supplies a live record.
        unsafe {
            *context.cast::<u32>() += 1;
            let value = &*value;
            assert_eq!(CStr::from_ptr(value.store_id), products()[0].store_id);
            assert_eq!(CStr::from_ptr(value.price.currency_code), c"USD");
            assert_eq!(&value.price.formatted_price[..6], b"$0.00\0");
            assert!(!value.in_collection);
            assert_eq!(value.skus_count, 0);
            assert!(value.skus.is_null());
        }
        false
    }

    #[test]
    fn durable_filter_enumerates_once_and_consumables_stay_empty() {
        let mut count = 0u32;
        let callback = inspect as *const () as *const c_void;
        for kinds in [2, 0x0e, u32::MAX] {
            assert_eq!(
                enumerate(query(kinds), (&raw mut count).cast(), callback),
                Some(S_OK)
            );
        }
        assert_eq!(count, 3);
        for kinds in [0, 1, 4, 8] {
            assert_eq!(
                enumerate(query(kinds), (&raw mut count).cast(), callback),
                Some(S_OK)
            );
        }
        assert_eq!(count, 3);
        assert_eq!(
            enumerate(query(2), std::ptr::null_mut(), std::ptr::null()),
            Some(E_INVALIDARG)
        );
        assert_eq!(
            enumerate(std::ptr::null(), std::ptr::null_mut(), std::ptr::null()),
            None
        );
    }

    #[test]
    fn sdk_callback_receives_product_first_and_optional_context_second() {
        use std::sync::atomic::AtomicUsize;
        static EXPECTED_CONTEXT: AtomicUsize = AtomicUsize::new(0);
        static OBSERVED: AtomicUsize = AtomicUsize::new(0);
        // Independent raw-argument consumer: SDK callback order and the title's
        // native product offsets, without depending on the Rust Product type.
        // Check context identity before any dereference, so reversed arguments
        // fail without dereferencing a context as a product.
        extern "system" fn raw_callback(value: *const c_void, context: *mut c_void) -> bool {
            if context as usize != EXPECTED_CONTEXT.load(Ordering::Acquire)
                || value.is_null()
                || value as usize == context as usize
            {
                return false;
            }
            // SAFETY: a matched context is either the live count supplied below
            // or null; enumeration supplies a callback-lifetime product record.
            unsafe {
                let kind = value.cast::<u8>().add(0x30).cast::<u32>().read_unaligned();
                let owned = value.cast::<u8>().add(0x91).read();
                if kind != 2 || owned != 0 {
                    return false;
                }
                if !context.is_null() {
                    *context.cast::<u32>() += 1;
                }
            }
            OBSERVED.fetch_add(1, Ordering::Release);
            true
        }
        let mut count = 0u32;
        let callback = raw_callback as *const () as *const c_void;
        for context in [(&raw mut count).cast(), std::ptr::null_mut()] {
            EXPECTED_CONTEXT.store(context as usize, Ordering::Release);
            let before = OBSERVED.load(Ordering::Acquire);
            assert_eq!(enumerate(query(2), context, callback), Some(S_OK));
            assert_eq!(OBSERVED.load(Ordering::Acquire), before + PRODUCT_COUNT);
        }
        assert_eq!(count, PRODUCT_COUNT as u32);
    }

    #[test]
    fn associated_query_round_trips_and_reuses_async_block() {
        let identity = &0u8 as *const u8 as *const c_void;
        let mut block = AsyncBlock {
            queue: std::ptr::null(),
            context: std::ptr::null_mut(),
            callback: None,
            internal: [0; 4],
        };
        for kinds in [0x0e, 1, 2] {
            assert_eq!(begin(&mut block, kinds, 25, identity), S_OK);
            let mut out: *const c_void = std::ptr::null();
            assert_eq!(xasync::result(&mut block, identity, &mut out), S_OK);
            assert_eq!(out, query(kinds));
        }
        assert_eq!(begin(&mut block, 2, 0, identity), E_INVALIDARG);
        assert_eq!(begin(std::ptr::null_mut(), 2, 25, identity), E_INVALIDARG);
    }

    #[test]
    fn xml_and_product_identifiers_agree() {
        let xml = xml();
        assert!(!xml.contains("OFFLINE_TEST_PRODUCT"));
        assert_eq!(local_record(b"LOCALSTORE000001"), None);
        assert_eq!(xml.matches("<Product id=").count(), PRODUCT_COUNT);
        assert!(xml.contains("displayVirtual=\"true\""));
        assert!(xml.contains("<CatMembership id=\"offline_addons\"/>"));
        assert!(xml.contains("<Category id=\"offline_addons\">"));
        assert!(!xml.contains("{{"));
        assert!(std::ptr::eq(xml.as_ptr(), super::xml().as_ptr()));
    }

    #[test]
    fn xml_uses_supplied_ids_without_literal_catalogue_values() {
        let xml = render_xml(XML_TEMPLATE, c"1234567890AB", c"9876543210ZY").unwrap();
        for id in ["1234567890AB", "9876543210ZY"] {
            assert_eq!(xml.matches(&format!("platformProductId=\"{id}\"")).count(), 1);
        }
        assert!(!xml.contains("{{"));
        for p in products() {
            assert!(!XML_TEMPLATE.contains(p.store_id.to_str().unwrap()));
        }
    }

    #[test]
    fn xml_rejects_missing_duplicate_unknown_tokens_and_unsafe_ids() {
        let token = "{{ULTIMATE_STORE_ID}}";
        for template in [
            XML_TEMPLATE.replace(token, ""),
            XML_TEMPLATE.replace(token, &format!("{token}{token}")),
            XML_TEMPLATE.replace("</RageCommerceData>", "{{UNKNOWN}}</RageCommerceData>"),
        ] {
            assert!(render_xml(&template, ULTIMATE_STORE_ID, VINTAGE_STORE_ID).is_err());
        }
        for id in [c"SHORT", c"12345\"789012", c"12345&789012", c"1234567890123"] {
            assert!(render_xml(XML_TEMPLATE, id, VINTAGE_STORE_ID).is_err());
        }
        assert!(render_xml(XML_TEMPLATE, ULTIMATE_STORE_ID, ULTIMATE_STORE_ID).is_err());
    }
}
