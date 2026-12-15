//! Start variables that F1 changes while the title runs.
//!
//! Many features read their `DARNER_*` variable once and kept the answer, so
//! a row of the settings menu that sets the variable took effect only at the
//! next start. A feature that can change at run time reads its variable
//! through a [`Live`] instead: the answer is kept until F1 sets a variable
//! ([`set`]), then read again, so the read stays cheap (one atomic load) on
//! hot paths and the change shows at once.
//!
//! The variable stays the one place the choice lives: `darner run` sets it
//! from the menu's file before the title starts, a variable the user set
//! goes first (the menu leaves such a row alone), and F1 sets it again when
//! the row changes.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Counts the variables F1 has set; a [`Live`] reads again when it moved.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// The current generation (see [`GENERATION`]).
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// Every [`Live`] reads its variable again at its next use.
pub fn changed() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
}

/// Sets the variable `var` to `value` (`None`: removes it) and makes every
/// [`Live`] read again.
pub fn set(var: &str, value: Option<&str>) {
    // SAFETY: Rust's environment functions hold one lock for reads and
    // writes; the variables set here are read only through `std::env`.
    unsafe {
        match value {
            Some(value) => std::env::set_var(var, value),
            None => std::env::remove_var(var),
        }
    }
    changed();
}

/// A value read from the environment by `read`, kept until a variable
/// changes ([`set`], [`changed`]).
pub struct Live<T: Copy> {
    read: fn() -> T,
    kept: Mutex<Option<(u64, T)>>,
}

impl<T: Copy> Live<T> {
    /// A value `read` gives, read at the first use.
    pub const fn new(read: fn() -> T) -> Self {
        Self { read, kept: Mutex::new(None) }
    }

    /// The value now: the kept one, or read again after a change.
    pub fn get(&self) -> T {
        let now = generation();
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        match *kept {
            Some((at, value)) if at == now => value,
            _ => {
                let value = (self.read)();
                *kept = Some((now, value));
                value
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_value_is_read_again_after_a_change_only() {
        static READS: AtomicU64 = AtomicU64::new(0);
        static VALUE: Live<bool> = Live::new(|| {
            READS.fetch_add(1, Ordering::Relaxed);
            std::env::var_os("DARNER_LIVE_TEST_SWITCH").is_some_and(|v| v == "1")
        });
        set("DARNER_LIVE_TEST_SWITCH", None);
        assert!(!VALUE.get());
        let reads = READS.load(Ordering::Relaxed);
        assert!(!VALUE.get());
        assert_eq!(READS.load(Ordering::Relaxed), reads, "kept between changes");
        set("DARNER_LIVE_TEST_SWITCH", Some("1"));
        assert!(VALUE.get());
        set("DARNER_LIVE_TEST_SWITCH", None);
        assert!(!VALUE.get());
    }
}
