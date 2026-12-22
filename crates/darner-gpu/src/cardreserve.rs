//! `DARNER_CARD_RESERVE=1` (off by default): a modest part of the card's
//! memory reserved for this process with Windows
//! (`IDXGIAdapter3::SetVideoMemoryReservation`). An experiment: the switch
//! goes once it is measured, for on or for removal.
//!
//! What Microsoft documents: the reservation is the least physical memory
//! the application cannot go without, a hint that "helps the OS quickly
//! minimize the impact of large memory pressure situations". It never gives
//! a larger budget, and is not guaranteed while another application is in
//! front. It is an amount: it names no heap, so it cannot say which of ours
//! stay on the card (`crate::residency` does), and is no help where our own
//! use passes our own budget. It could only help where other programs press.
//! Microsoft gives no figure for how much is offered
//! (`AvailableForReservation`), so what is asked follows the offer
//! ([`share`]) and both are logged.
//!
//! The card's budget (`crate::cardmem`) is read as before. Whether Windows
//! gives another budget once memory is reserved is not documented either:
//! the line has the budget before and after.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Dxgi::{
    DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3,
};

/// A change of the offer, or of what would be asked, under this is left.
const STEP: u64 = 128 << 20;
/// The least time between two requests.
const APART: Duration = Duration::from_secs(5);

fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("DARNER_CARD_RESERVE").is_ok_and(|v| v.trim() == "1"))
}

/// What is asked of a budget of `budget` bytes with `offer` in all to be
/// had: a quarter of the budget, at most half the offer, in whole MB. Far
/// under what the title uses, as the reservation is what one can trim to.
fn share(budget: u64, offer: u64) -> u64 {
    (budget / 4).min(offer / 2) >> 20 << 20
}

/// Whether the system takes what is reserved off what it still offers (not
/// documented): by the offer `before` and `after` the first `asked` bytes.
fn taken_off(before: u64, after: u64, asked: u64) -> bool {
    asked > 0 && before.saturating_sub(after) >= asked / 2
}

struct State {
    at: Option<Instant>,
    /// What we reserved last.
    held: u64,
    /// The offer right after that: small changes add up against it.
    offer: u64,
    /// [`taken_off`], once something was reserved.
    off: Option<bool>,
    refused: bool,
}

impl State {
    /// What to reserve now that the system gives `budget` and offers
    /// `available`; `None`: leave it as it is.
    fn wants(&self, budget: u64, available: u64) -> Option<u64> {
        if self.at.is_some() && self.offer.abs_diff(available) < STEP {
            return None;
        }
        let offer = if self.off == Some(true) { available.saturating_add(self.held) } else { available };
        let share = share(budget, offer);
        (share.abs_diff(self.held) >= STEP).then_some(share)
    }
}

static STATE: Mutex<State> = Mutex::new(State { at: None, held: 0, offer: 0, off: None, refused: false });

/// The system's figures of the card's own memory at a look
/// (`Host::video_memory`): reserves at the first, and again where the offer
/// changed.
pub(crate) fn look(adapter: &IDXGIAdapter3, own: &DXGI_QUERY_VIDEO_MEMORY_INFO) {
    if !on() {
        return;
    }
    let Ok(mut state) = STATE.try_lock() else { return };
    if state.refused || state.at.is_some_and(|at| at.elapsed() < APART) {
        return;
    }
    let wants = state.wants(own.Budget, own.AvailableForReservation);
    state.at = Some(Instant::now());
    let Some(share) = wants else { return };
    // SAFETY: a plain call on a live adapter.
    if let Err(e) = unsafe { adapter.SetVideoMemoryReservation(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, share) } {
        state.refused = true;
        tracing::warn!(error = %e, "card memory: the system refused to reserve {} MB (DARNER_CARD_RESERVE); not asked again", share >> 20);
        return;
    }
    let mut after = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    // SAFETY: a plain query that fills our structure.
    if unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut after) }.is_err() {
        after = *own;
    }
    if state.off.is_none() && share > 0 {
        state.off = Some(taken_off(own.AvailableForReservation, after.AvailableForReservation, share));
    }
    state.held = share;
    state.offer = after.AvailableForReservation;
    tracing::info!(
        "card memory: {} MB asked to be reserved (DARNER_CARD_RESERVE), {} MB reserved by the system's count; offered {} MB \
         before and {} MB after, budget {} MB before and {} MB after",
        share >> 20,
        after.CurrentReservation >> 20,
        own.AvailableForReservation >> 20,
        after.AvailableForReservation >> 20,
        own.Budget >> 20,
        after.Budget >> 20
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn held(held: u64, offer: u64, off: Option<bool>) -> State {
        State { at: Some(Instant::now()), held, offer, off, refused: false }
    }

    #[test]
    fn a_quarter_of_the_budget_and_half_the_offer_at_most() {
        assert_eq!(share(8_000 * MB, 6_000 * MB), 2_000 * MB);
        assert_eq!(share(8_000 * MB, 1_000 * MB), 500 * MB);
        assert_eq!(share(8_000 * MB, 0), 0);
        assert_eq!(share(4 * (MB + 1), 100 * MB), MB);
    }

    #[test]
    fn the_first_look_asks_and_an_offer_that_stays_does_not() {
        let first = State { at: None, held: 0, offer: 0, off: None, refused: false };
        assert_eq!(first.wants(8_000 * MB, 4_000 * MB), Some(2_000 * MB));
        assert_eq!(first.wants(8_000 * MB, 0), None);
        assert_eq!(held(2_000 * MB, 4_000 * MB, Some(false)).wants(8_000 * MB, 4_000 * MB + STEP - 1), None);
    }

    #[test]
    fn a_changed_offer_asks_again_where_the_share_changes() {
        let state = held(2_000 * MB, 4_000 * MB, Some(false));
        assert_eq!(state.wants(4_000 * MB, 2_000 * MB), Some(1_000 * MB));
        assert_eq!(state.wants(8_000 * MB, 5_000 * MB), None);
    }

    /// Where the system takes what is reserved off its offer, our own
    /// request is not taken for a smaller offer.
    #[test]
    fn what_is_reserved_already_counts_as_offered() {
        assert!(taken_off(4_000 * MB, 2_000 * MB, 2_000 * MB));
        assert!(!taken_off(4_000 * MB, 4_000 * MB, 2_000 * MB));
        assert!(!taken_off(4_000 * MB, 4_000 * MB, 0));
        let state = held(2_000 * MB, 2_000 * MB, Some(true));
        assert_eq!(state.wants(8_000 * MB, 2_000 * MB), None);
        assert_eq!(state.wants(8_000 * MB, 2_500 * MB), None);
        assert_eq!(state.wants(8_000 * MB, 1_000 * MB), Some(1_500 * MB));
    }
}
