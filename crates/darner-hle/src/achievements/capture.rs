//! Binds the title's two body-setting imports of its HTTP library
//! (`libHttpClient.GDK.dll` `HCHttpCallRequestSetRequestBodyBytes` and
//! `...BodyString`) to wrappers that read an achievement update out of the
//! body and then call the library's own function with the same arguments.
//! Any other body, or a body over 64 KiB, is passed on without being read.

use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

use darner_loader::{ImportResolver, Provenance, Resolution};
use darner_pe::ImportSymbol;

const LIBRARY: &str = "libhttpclient.gdk.dll";
const BYTES: &str = "HCHttpCallRequestSetRequestBodyBytes";
const STRING: &str = "HCHttpCallRequestSetRequestBodyString";

/// The library's own functions, once an import of them was bound.
static ORIGINAL_BYTES: AtomicUsize = AtomicUsize::new(0);
static ORIGINAL_STRING: AtomicUsize = AtomicUsize::new(0);

/// Hands an achievement update in `body` to [`super::record`].
fn read_body(body: &[u8]) {
    if body.len() > super::parse::MAX_BODY || !body.windows(14).any(|w| w == b"progressUpdate") {
        return;
    }
    let events = std::str::from_utf8(body).map(|t| super::parse::parse_update(t, super::COUNT)).unwrap_or_default();
    if events.is_empty() {
        tracing::debug!(bytes = body.len(), "achievements: an update body not understood");
        return;
    }
    super::record(&events);
}

type BytesFn = unsafe extern "system" fn(*mut c_void, *const u8, u32) -> i32;
type StringFn = unsafe extern "system" fn(*mut c_void, *const c_char) -> i32;

unsafe extern "system" fn set_body_bytes(call: *mut c_void, body: *const u8, size: u32) -> i32 {
    if !body.is_null() && size as usize <= super::parse::MAX_BODY {
        // SAFETY: the title passes `size` readable bytes at `body`, as the library expects.
        read_body(unsafe { std::slice::from_raw_parts(body, size as usize) });
    }
    // SAFETY: bound only once the original was stored (`wrap`).
    let f: BytesFn = unsafe { std::mem::transmute(ORIGINAL_BYTES.load(Ordering::Acquire)) };
    // SAFETY: the library's own function, with the title's arguments.
    unsafe { f(call, body, size) }
}

unsafe extern "system" fn set_body_string(call: *mut c_void, body: *const c_char) -> i32 {
    if !body.is_null() {
        // SAFETY: the title passes a NUL-terminated string, as the library expects.
        read_body(unsafe { CStr::from_ptr(body) }.to_bytes());
    }
    // SAFETY: bound only once the original was stored (`wrap`).
    let f: StringFn = unsafe { std::mem::transmute(ORIGINAL_STRING.load(Ordering::Acquire)) };
    // SAFETY: the library's own function, with the title's arguments.
    unsafe { f(call, body) }
}

/// The wrapper for `dll!name` at `address`, or `address` for any other import.
/// A second, different address for the same function keeps the import as it was.
fn wrap(dll: &str, name: &str, address: usize) -> usize {
    if !dll.eq_ignore_ascii_case(LIBRARY) || address == 0 || !super::enabled() {
        return address;
    }
    let (slot, hook) = match name {
        BYTES => (&ORIGINAL_BYTES, set_body_bytes as BytesFn as usize),
        STRING => (&ORIGINAL_STRING, set_body_string as StringFn as usize),
        _ => return address,
    };
    match slot.compare_exchange(0, address, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {
            tracing::info!(import = name, "achievements: reading the title's updates");
            hook
        }
        Err(same) if same == address => hook,
        Err(_) => address,
    }
}

/// Resolves through `inner`, binding the library's two body functions to the
/// wrappers above.
pub struct ReadUpdates<'a> {
    pub inner: &'a dyn ImportResolver,
}

impl ImportResolver for ReadUpdates<'_> {
    fn resolve(&self, dll: &str, symbol: &ImportSymbol) -> Resolution {
        match (self.inner.resolve(dll, symbol), symbol) {
            (Resolution::Found { address, provenance: Provenance::Title }, ImportSymbol::Name { name, .. }) => {
                Resolution::Found { address: wrap(dll, name, address), provenance: Provenance::Title }
            }
            (found, _) => found,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_body_functions_of_the_library_are_wrapped() {
        assert_eq!(wrap("other.dll", BYTES, 0x1000), 0x1000);
        assert_eq!(wrap(LIBRARY, "HCHttpCallCreate", 0x2000), 0x2000);
        assert_eq!(wrap("libHttpClient.GDK.dll", BYTES, 0x3000), set_body_bytes as BytesFn as usize);
        // The same function again (a DLL the title loads later) is wrapped too;
        // another address for it is left alone.
        assert_eq!(wrap(LIBRARY, BYTES, 0x3000), set_body_bytes as BytesFn as usize);
        assert_eq!(wrap(LIBRARY, BYTES, 0x4000), 0x4000);
    }
}
