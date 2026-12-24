//! What is known of a card that stopped answering: why, and with `DARNER_D3D12_DRED=1` the address it could not read, what lies there, and what
//! it was at. (`DARNER_D3D12_DRED=faults`: the address alone, which costs next to nothing. `0`: nothing of it.) Without that variable the record is
//! on in the few starts after the card was lost (`settings::watch_next_starts`): a card that stops often stops again, and the log then says where.
//!
//! The runtime then keeps the kinds of the commands of each list and how many of them the card has finished, but not whose they are. So each
//! piece of our work has a marker in front of it, and what the markers stand for is kept here: the n-th marker in what the runtime kept of a
//! list is the n-th name of ours.
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::{Interface, PCSTR, PCWSTR};

use super::recorder::Open;

/// So many names are told of a list that stopped, from the last one before the commands the card was at.
const NAMES: usize = 40;

/// The names of the markers of each list, by the list's address, from when it was recorded last.
static LISTS: Mutex<BTreeMap<usize, Vec<String>>> = Mutex::new(BTreeMap::new());

fn lists() -> MutexGuard<'static, BTreeMap<usize, Vec<String>>> {
    LISTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the runtime keeps the commands. (`super::card` switches it on, before there is a device.)
pub(crate) fn on() -> bool {
    kept()[1]
}

/// Whether it keeps what it can say of an address the card could not read.
pub(crate) fn watched() -> bool {
    kept()[0]
}

/// Whether somebody asked for the record: what is slow is only done then.
pub(crate) fn asked() -> bool {
    on() && !AFTER_LOSS.load(Relaxed)
}

/// The card was lost lately. (Before there is a device; what the variable says counts for more.)
pub(crate) fn after_loss() {
    AFTER_LOSS.store(std::env::var_os("DARNER_D3D12_DRED").is_none(), Relaxed);
}

static AFTER_LOSS: AtomicBool = AtomicBool::new(false);

fn kept() -> [bool; 2] {
    static KEPT: OnceLock<[bool; 2]> = OnceLock::new();
    *KEPT.get_or_init(|| wanted(std::env::var_os("DARNER_D3D12_DRED").as_deref().and_then(|v| v.to_str()), AFTER_LOSS.load(Relaxed)))
}

/// Whether the addresses and the commands are kept.
fn wanted(said: Option<&str>, after_loss: bool) -> [bool; 2] {
    match said {
        None => [after_loss; 2],
        Some("0") => [false; 2],
        Some(what) => [true, what != "faults"],
    }
}

/// What follows in the list is this.
pub(super) fn mark(open: &mut Open, name: String) {
    // (A text nobody reads, as the runtime wants one: two letters of 16 bits, the second its end.)
    const TEXT: [u16; 2] = [b'.' as u16, 0];
    // SAFETY: a list that is being recorded; the text is copied.
    unsafe { open.list.SetMarker(0, Some(TEXT.as_ptr().cast()), 4) };
    open.crumbs.push(name);
}

/// The list is about to run.
pub(super) fn sent(open: &mut Open) {
    if on() {
        lists().insert(open.list.as_raw() as usize, std::mem::take(&mut open.crumbs));
    }
}

/// Who can say what lies at one of the card's addresses.
type Where = Box<dyn Fn(u64) -> Option<String> + Send + Sync>;
static WHERE: OnceLock<Where> = OnceLock::new();

/// `says` is asked what lies at the address a card could not read.
pub(crate) fn ask(says: Where) {
    let _ = WHERE.set(says);
}

/// All that is known of a device that is gone, for the end of a message.
pub(crate) fn told(device: &ID3D12Device) -> String {
    let mut text = String::new();
    // SAFETY: a plain query.
    if let Err(why) = unsafe { device.GetDeviceRemovedReason() } {
        let _ = write!(text, "; the card's device is gone: {why}");
        crate::settings::watch_next_starts();
    }
    if watched() {
        text += &fault(device);
    }
    if on() {
        text += &lists_of(device);
    }
    text
}

/// The address the card could not read, what is there now, and what was there and went lately.
fn fault(device: &ID3D12Device) -> String {
    let Ok(kept) = device.cast::<ID3D12DeviceRemovedExtendedData>() else { return "; the runtime keeps nothing".into() };
    // SAFETY: what the runtime kept is there as long as the device; the nodes are walked as they are linked, their names end with a nought.
    unsafe {
        let found = match kept.GetPageFaultAllocationOutput() {
            Ok(found) if found.PageFaultVA != 0 => found,
            Ok(_) => return "; no address it could not read".into(),
            Err(e) => return format!("; nothing of an address it could not read ({e})"),
        };
        let mut text = format!("; it could not read {:#x}", found.PageFaultVA);
        if let Some(what) = WHERE.get().and_then(|says| says(found.PageFaultVA)) {
            let _ = write!(text, ": {what}");
        }
        for (what, mut node) in [("there now", found.pHeadExistingAllocationNode), ("gone lately", found.pHeadRecentFreedAllocationNode)] {
            let mut all = Vec::new();
            while let Some(n) = node.as_ref()
                && all.len() < 12
            {
                let name = if n.ObjectNameW.is_null() { "without a name".into() } else { n.ObjectNameW.to_string().unwrap_or_default() };
                all.push(format!("{name} (kind {})", n.AllocationType.0));
                node = n.pNext;
            }
            let _ = write!(text, "; {what}: {}", if all.is_empty() { "nothing".into() } else { all.join(", ") });
        }
        text
    }
}

/// What the runtime kept of the lists the card did not finish: of ours by our names, of any other (the window's, Streamline's, a library's) what it is called.
fn lists_of(device: &ID3D12Device) -> String {
    let mut text = String::new();
    let Ok(kept) = device.cast::<ID3D12DeviceRemovedExtendedData>() else { return text };
    // SAFETY: what the runtime kept is there as long as the device; the nodes are walked as they are linked, each record has its count.
    unsafe {
        let Ok(crumbs) = kept.GetAutoBreadcrumbsOutput() else { return text };
        let lists = lists();
        let mut node = crumbs.pHeadAutoBreadcrumbNode;
        while let Some(n) = node.as_ref() {
            node = n.pNext;
            let done = n.pLastBreadcrumbValue.as_ref().map_or(0, |&d| d as usize);
            if done == 0 || done >= n.BreadcrumbCount as usize || n.pCommandHistory.is_null() {
                continue;
            }
            let history = std::slice::from_raw_parts(n.pCommandHistory, n.BreadcrumbCount as usize);
            let names = n.pCommandList.as_ref().and_then(|l| lists.get(&(l.as_raw() as usize)));
            let called = |wide: PCWSTR, narrow: *const u8| match () {
                () if !wide.is_null() => wide.to_string().unwrap_or_default(),
                () if !narrow.is_null() => PCSTR(narrow).to_string().unwrap_or_default(),
                () => String::new(),
            };
            let _ = match names {
                Some(names) => write!(text, "; a list of the PC renderer stopped at command {done} of {}: {}", history.len(), at(history, names, done)),
                None => {
                    let [list, queue] = [called(n.pCommandListDebugNameW, n.pCommandListDebugNameA), called(n.pCommandQueueDebugNameW, n.pCommandQueueDebugNameA)];
                    write!(text, "; {}", other(&list, &queue, history, done))
                }
            };
        }
    }
    text
}

/// A list without names of ours that stopped at command `done`: whose it is, and the kinds of the commands around that one.
fn other(list: &str, queue: &str, history: &[D3D12_AUTO_BREADCRUMB_OP], done: usize) -> String {
    let called = |name: &str| if name.is_empty() { "without a name".to_owned() } else { format!("\"{name}\"") };
    let (from, to) = (done.saturating_sub(4), (done + 4).min(history.len()));
    let around: Vec<_> = (from..to).map(|i| format!("{}{}", history[i].0, if i == done { " HERE" } else { "" })).collect();
    format!("another list ({}, on the queue {}) stopped at command {done} of {}; the ops there: {}", called(list), called(queue), history.len(), around.join(", "))
}

/// The work between the barriers around command `done`, which may all have been under way: nothing there waits for another.
fn at(history: &[D3D12_AUTO_BREADCRUMB_OP], names: &[String], done: usize) -> String {
    let barrier = |op: &D3D12_AUTO_BREADCRUMB_OP| *op == D3D12_AUTO_BREADCRUMB_OP_RESOURCEBARRIER || *op == D3D12_AUTO_BREADCRUMB_OP_BARRIER;
    let marker = |op: &&D3D12_AUTO_BREADCRUMB_OP| **op == D3D12_AUTO_BREADCRUMB_OP_SETMARKER;
    let from = history[..done].iter().rposition(barrier).map_or(0, |b| b + 1);
    let to = history[done..].iter().position(barrier).map_or(history.len(), |b| (done + b).max(done + 1));
    // The marker in front of the first of them stands for it, wherever it is.
    let first = history[..from].iter().filter(marker).count().saturating_sub(1);
    let here = history[..=done].iter().filter(marker).count().saturating_sub(1);
    let last = history[..to].iter().filter(marker).count();
    let mut text = format!("commands {from} to {to} between barriers, it was at op {} of \"{}\"; there:", history[done].0, names.get(here).map_or("?", |n| n));
    for (i, name) in names.iter().enumerate().take(last).skip(first.max(here.saturating_sub(NAMES / 2))).take(NAMES) {
        let _ = write!(text, " [{i}{} {name}]", if i == here { " HERE" } else { "" });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_is_on_when_asked_for_and_after_a_loss() {
        assert_eq!([wanted(None, false), wanted(None, true)], [[false; 2], [true; 2]]);
        assert_eq!([wanted(Some("0"), true), wanted(Some("faults"), true), wanted(Some("1"), false)], [[false; 2], [true, false], [true; 2]]);
    }

    #[test]
    fn a_list_that_is_not_the_renderers_is_told_too() {
        const D: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_DISPATCH;
        const B: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_BARRIER;
        let says = other("theirs", "", &[B, D, B], 1);
        assert!(says.contains("(\"theirs\", on the queue without a name) stopped at command 1 of 3"), "{says}");
        assert!(says.ends_with(&format!("{}, {} HERE, {}", B.0, D.0, B.0)), "{says}");
    }

    #[test]
    fn the_name_of_the_command_the_card_was_at_is_found() {
        const M: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_SETMARKER;
        const D: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_DISPATCH;
        const B: D3D12_AUTO_BREADCRUMB_OP = D3D12_AUTO_BREADCRUMB_OP_BARRIER;
        let names: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        let history = [M, D, B, M, D, M, D, D, B, M, D];
        // At the second dispatch of "c", which "b" may still run beside; the markers' own places count as what they stand for.
        for done in [6, 7] {
            let says = at(&history, &names, done);
            assert!(says.contains("commands 3 to 8") && says.contains("of \"c\"") && says.contains("[1 b] [2 HERE c]") && !says.contains(" d]"), "{says}");
        }
        assert!(at(&history, &names, 10).contains("[3 HERE d]"));
        // A barrier between a marker and its command: the name is still told.
        assert!(at(&[M, B, D, D], &names, 2).contains("[0 HERE a]"));
    }
}
