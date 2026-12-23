//! Environment-variable feature flags for GPU CPU-overhead optimizations.
//! Every optimization defaults to ON; set `<FLAG>=0` or `<FLAG>=off` to
//! disable it for A/B testing without rebuilding.

use std::sync::OnceLock;

#[inline]
pub(crate) fn env_bool(cell: &OnceLock<bool>, var: &str, label: &str) -> bool {
    *cell.get_or_init(|| {
        let on = flag_on(std::env::var_os(var).as_deref());
        tracing::info!(on, "perf: {label} ({var})");
        on
    })
}

/// Whether a flag's value leaves its optimization on: unset, or anything but
/// `0` / `off`. The value is trimmed first: `set DARNER_OPT_COPY_BATCH=0 ` in a
/// `.cmd` keeps the space, and the switch must still turn the path off.
fn flag_on(value: Option<&std::ffi::OsStr>) -> bool {
    value
        .and_then(|v| v.to_str())
        .map(str::trim)
        .is_none_or(|v| v != "0" && !v.eq_ignore_ascii_case("off"))
}

#[inline]
pub(crate) fn fast_heap_tables() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_FAST_HEAP_TABLES", "fast heap table cache")
}

/// `DARNER_TWIN_SAME` (`crate::twins`). Goes once measured.
#[inline]
pub(crate) fn twin_same() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_TWIN_SAME", "no copies between stencil planes and twins that hold the same")
}

#[inline]
pub(crate) fn opt_copy_batch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_OPT_COPY_BATCH", "copy-upload batching & coalescing")
}

#[inline]
pub(crate) fn opt_view_mirror() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_OPT_VIEW_MIRROR", "descriptor view mirror fast path")
}

#[inline]
pub(crate) fn opt_list_reuse() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_OPT_LIST_REUSE", "command-list reset/recycle fast path")
}

#[inline]
pub(crate) fn opt_release_held() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(
        &ON,
        "DARNER_OPT_RELEASE_HELD",
        "non-blocking release_held + bounded COM reaper",
    )
}

/// Whether to install the title's native fence wait detour on supported builds.
pub fn opt_fence_wait() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_OPT_FENCE_WAIT", "title fence wait")
}

#[inline]
pub(crate) fn opt_skip_untouched_lists() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(
        &ON,
        "DARNER_OPT_SKIP_UNTOUCHED_LISTS",
        "skip submitting untouched title command lists",
    )
}

/// The heap buffer pass finds the watched ranges a copy change meets in an
/// index ordered by where they begin, not by asking every range
/// (`draw::watches`). `DARNER_WATCH_INDEX=0` asks every range again.
#[inline]
pub(crate) fn watch_index() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_WATCH_INDEX", "watched ranges of the heap buffer pass looked up in an index")
}

/// The fed graphics heap in card memory the CPU maps, announcements written
/// there in place where no queued copy or submission in flight is in the way
/// (`crate::heapfeed`'s `direct`). Only where the host has `GPU_UPLOAD`
/// heaps; elsewhere the copy queue, whatever this says.
/// `DARNER_HEAP_DIRECT=0` feeds the heap through the copy queue as before.
#[inline]
pub(crate) fn heap_direct() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_HEAP_DIRECT", "the fed graphics heap written in place in card memory the CPU maps")
}

/// `DARNER_COPIES_AHEAD`: how many copies into the fed graphics heap wait
/// before the announcing thread records them ahead of the submission
/// (`crate::heapfeed`'s `ahead`); 0, the default, leaves them all to it. Only
/// with [`opt_copy_batch`], whose send takes them. Goes once measured.
#[inline]
pub(crate) fn copies_ahead() -> usize {
    static MOST: OnceLock<usize> = OnceLock::new();
    *MOST.get_or_init(|| {
        let asked = darner_core::switch::word("DARNER_COPIES_AHEAD", &["0", "64", "128", "256"]);
        let most = asked.and_then(|n| n.parse().ok()).filter(|_| opt_copy_batch()).unwrap_or(0);
        tracing::info!(most, "perf: heap copies recorded ahead of the submission (DARNER_COPIES_AHEAD)");
        most
    })
}

/// Buffer objects' copies in card memory the CPU maps, written there in
/// place at a write lock's close where no queued upload or submission in
/// flight is in the way (`crate::shadow`'s `objdirect`). Only where the host
/// has such memory; elsewhere the copy queue, whatever this says.
/// `DARNER_OBJECT_DIRECT=0` sends every close through the copy queue as before.
#[inline]
pub(crate) fn object_direct() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_OBJECT_DIRECT", "buffer objects written in place in card memory the CPU maps")
}

/// Buffer views' host copies made on a worker thread ahead of the draw, at
/// the title's write of the view's record (`crate::bufahead`).
/// `DARNER_BUFFER_AHEAD=0` makes every copy at its first fetch as before.
#[inline]
pub(crate) fn buffer_ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_BUFFER_AHEAD", "buffer view copies made ahead of the draw on a worker thread")
}

/// A mip handle's host texture made where its storage read lands and is
/// detiled (`crate::mips::landed`, on the storage worker), before its upload
/// is queued, instead of at the first submission that drains the upload
/// (`Host::mips_send`, under the submission's lock). `DARNER_TEX_AHEAD=0`
/// leaves the making to the drain (or the first slot) as before.
#[inline]
pub(crate) fn tex_ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_TEX_AHEAD", "mip handles' textures made on the storage worker ahead of the submission")
}

/// The next 128 MiB heap of placed buffers made on a worker before a take
/// runs short of room (`crate::heaps`, "Made ahead"). `DARNER_HEAP_AHEAD=0`
/// makes every heap on demand as before.
#[inline]
pub(crate) fn heap_ahead() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_HEAP_AHEAD", "heaps of placed buffers made ahead on a worker thread")
}

/// Empty card heaps of placed buffers given back near the card's budget
/// (`crate::heaps`, "Given back near the card's budget").
/// `DARNER_HEAPS_GIVE_BACK=0` keeps them as before.
#[inline]
pub(crate) fn heaps_give_back() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_HEAPS_GIVE_BACK", "empty card heaps given back near the card's budget")
}

/// Chunks of reserved buffers (ray tracing's and streamed geometry's) in
/// small heaps of their own, and unmapped sooner while the card is over its
/// budget (`crate::heaps`, "Heaps of their own for chunks"; `crate::sparse`).
/// `DARNER_TILE_HEAPS=0` cuts them from the 128 MiB heaps of placed buffers
/// as before. A switch for comparing the two: remove it once measured.
#[inline]
pub(crate) fn tile_heaps() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_TILE_HEAPS", "chunks of reserved buffers in small heaps of their own")
}

/// Textures moved out of nearly empty heaps while the card's use is past its
/// target or within the reserve of it (`crate::mips` `compact`). `DARNER_COMPACT_TEXTURES=0` leaves them.
#[inline]
pub(crate) fn compact_textures() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    env_bool(&ON, "DARNER_COMPACT_TEXTURES", "textures moved out of nearly empty heaps past the card's target")
}

#[cfg(test)]
mod tests {
    use super::flag_on;
    use std::ffi::OsStr;

    #[test]
    fn unset_or_other_values_leave_the_optimization_on() {
        assert!(flag_on(None));
        assert!(flag_on(Some(OsStr::new("1"))));
        assert!(flag_on(Some(OsStr::new("on"))));
        assert!(flag_on(Some(OsStr::new(""))));
    }

    #[test]
    fn zero_or_off_turn_it_off_even_with_spaces() {
        for v in ["0", "off", "OFF", "Off", "0 ", " 0", "off ", "\t0\r\n"] {
            assert!(
                !flag_on(Some(OsStr::new(v))),
                "{v:?} should turn the flag off"
            );
        }
    }
}
