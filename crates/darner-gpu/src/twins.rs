//! What a list knows of the stencil planes of depth textures and their twins
//! (`crate::resource::Twin`): whether the two hold the same bytes, so that a copy of one into the
//! other would change nothing and is left out (`DARNER_TWIN_SAME`,
//! `crate::host::HostList::twin_copy`).
//!
//! The title takes a depth texture into unordered access and out of it, and the layer copies the
//! stencil plane into its twin at the first and back at the second. Behind either copy, plane and
//! twin are the same. They stay so in that list until a command of it
//! - binds an unordered view of the stencil plane ([`Planes::stored`]), or may reach one no bind
//!   sees ([`Planes::stored_unseen`]),
//! - writes the texture itself: a depth target that is not read-only, a clear, a copy or a resolve
//!   into it ([`Planes::used`]),
//! - or states a barrier after which the plane's bytes or its layout are not known
//!   ([`Planes::lost`]).
//!
//! Nothing is put off: a copy is recorded where it always was or not at all, so plane and twin
//! hold at every point of the list what they hold with every copy made. Nothing is taken over
//! from another list either: lists are recorded side by side and run in another order, so each
//! begins knowing nothing, and its first copy is always made.
//!
//! With `DARNER_CARD_TIMES` it also counts what the title did with such a texture between a way
//! out of unordered access and the next way in ([`report`]).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Legacy states of a use, as `crate::host::HostList::uses` is told them.
const DEPTH_READ: u32 = 0x20;
const SHADER_READ: u32 = 0x40 | 0x80;
const COPY_READ: u32 = 0x800 | 0x2000;
/// Those that write the texture itself: target, depth write, copy and resolve destination.
/// (Unordered access writes the twins.)
const WRITES: u32 = 0x4 | 0x10 | 0x400 | 0x1000;

/// What happened to a texture between its way out and the next way in, as bits.
const READ: u8 = 1;
const TESTED: u8 = 2;
const WRITTEN: u8 = 4;
const COPIED: u8 = 8;

/// One texture, by the address of its host copy (which the list holds until its reset).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plane {
    texture: usize,
    /// Its stencil plane and the plane's twin hold the same bytes.
    same: bool,
    /// Its last way was into unordered access (for [`Planes::enter`]'s `since` alone).
    inside: bool,
    /// What it was used for since its last way out ([`READ`] and the others).
    since: u8,
}

/// The stencil planes one list has copied, in the order it is recorded.
#[derive(Debug, Default)]
pub(crate) struct Planes(Vec<Plane>);

impl Planes {
    fn find(&mut self, texture: usize) -> Option<&mut Plane> {
        self.0.iter_mut().find(|p| p.texture == texture)
    }

    /// The whole of `texture` goes into unordered access: whether its twin must be given the
    /// plane, which the caller then does or not; and, where this list took it out before, what it
    /// was used for since.
    pub(crate) fn enter(&mut self, texture: usize) -> (bool, Option<u8>) {
        let Some(p) = self.find(texture) else {
            self.0.push(Plane { texture, same: true, inside: true, since: 0 });
            return (true, None);
        };
        let answer = (!p.same, (!p.inside).then_some(p.since));
        (p.same, p.inside, p.since) = (true, true, 0);
        answer
    }

    /// The whole of `texture` goes out of unordered access: whether the plane must be given what
    /// its twin holds, which the caller then does or not.
    pub(crate) fn leave(&mut self, texture: usize) -> bool {
        let Some(p) = self.find(texture) else {
            self.0.push(Plane { texture, same: true, inside: false, since: 0 });
            return true;
        };
        let copy = !p.same;
        (p.same, p.inside, p.since) = (true, false, 0);
        copy
    }

    /// A command may write the twin of the stencil plane of `texture`.
    pub(crate) fn stored(&mut self, texture: usize) {
        if let Some(p) = self.find(texture) {
            p.same = false;
        }
    }

    /// A command may write a twin through a view its bind does not name: that of any texture now
    /// `inside`. One in another layout that allows unordered access is lost at the barriers into
    /// and out of it (`crate::barriers`), so nothing is the same there.
    pub(crate) fn stored_unseen(&mut self) {
        for p in self.0.iter_mut().filter(|p| p.inside) {
            p.same = false;
        }
    }

    /// A command uses `texture` itself in a way that needs legacy state `wanted`.
    pub(crate) fn used(&mut self, texture: usize, wanted: u32) {
        let Some(p) = self.find(texture) else { return };
        if wanted & WRITES != 0 {
            p.same = false;
            p.since |= WRITTEN;
        }
        for (states, bit) in [(SHADER_READ, READ), (DEPTH_READ, TESTED), (COPY_READ, COPIED)] {
            if wanted & states != 0 {
                p.since |= bit;
            }
        }
    }

    /// Nothing is known of `texture` any more: its next copy is made.
    pub(crate) fn lost(&mut self, texture: usize) {
        self.0.retain(|p| p.texture != texture);
    }

    /// The list ends, or begins anew.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Whether bits `named` (words of 64) hold every bit of `slots`: whether a bind sees every table
/// entry a program takes as a view's slot.
pub(crate) fn all_named(slots: &[u64], named: &[u64]) -> bool {
    slots.iter().enumerate().all(|(at, &w)| w & !named.get(at).copied().unwrap_or(0) == 0)
}

/// Whether anything is kept at all: with every copy made (`DARNER_TWIN_SAME=0`) only for the
/// counts of the card's time.
pub(crate) fn kept() -> bool {
    crate::perf_flags::twin_same() || crate::cardzones::times()
}

const IN: usize = 0;
const IN_SAME: usize = 1;
const OUT: usize = 2;
const OUT_SAME: usize = 3;
const AGAIN: usize = 4;
const AGAIN_UNUSED: usize = 5;
/// From here one for each of [`READ`], [`TESTED`], [`WRITTEN`] and [`COPIED`].
const AGAIN_USED: usize = 6;
const COUNTS: usize = AGAIN_USED + 4;

/// Since the last report, only with `DARNER_CARD_TIMES`.
static COUNTED: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// A way in (`into`) or out whose copy was needed (`copy`) or would have changed nothing; `since`
/// as [`Planes::enter`] gives it.
pub(crate) fn count(into: bool, copy: bool, since: Option<u8>) {
    if !crate::cardzones::times() {
        return;
    }
    let at = match (into, copy) {
        (true, true) => IN,
        (true, false) => IN_SAME,
        (false, true) => OUT,
        (false, false) => OUT_SAME,
    };
    COUNTED[at].fetch_add(1, Relaxed);
    let Some(since) = since else { return };
    COUNTED[AGAIN].fetch_add(1, Relaxed);
    if since == 0 {
        COUNTED[AGAIN_UNUSED].fetch_add(1, Relaxed);
    }
    for bit in 0..4 {
        COUNTED[AGAIN_USED + bit].fetch_add(u64::from(since >> bit & 1), Relaxed);
    }
}

/// Behind the report of the card's time (`DARNER_CARD_TIMES`): the counts since the last one,
/// `frames` being the frames of that time.
pub(crate) fn report(frames: f64) {
    let n: [f64; COUNTS] = std::array::from_fn(|i| COUNTED[i].swap(0, Relaxed) as f64 / frames);
    tracing::info!(
        "stencil planes of depth textures and their twins (DARNER_CARD_TIMES), per frame over {frames:.0} frames: into \
         unordered access {:.2} that need the copy, {:.2} with plane and twin the same; out of it {:.2} that need it, {:.2} \
         the same; copies of the same are {}; in again in the list that took it out {:.2}, of them {:.2} not used between, \
         {:.2} read by a shader, {:.2} a read-only depth target, {:.2} written, {:.2} copied from",
        n[IN],
        n[IN_SAME],
        n[OUT],
        n[OUT_SAME],
        if crate::perf_flags::twin_same() { "left out" } else { "made (DARNER_TWIN_SAME=0)" },
        n[AGAIN],
        n[AGAIN_UNUSED],
        n[AGAIN_USED],
        n[AGAIN_USED + 1],
        n[AGAIN_USED + 2],
        n[AGAIN_USED + 3],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: usize = 0x1000;
    const B: usize = 0x2000;
    const UNORDERED_ACCESS: u32 = 0x8;

    #[test]
    fn a_lists_first_copy_is_always_made() {
        assert_eq!(Planes::default().enter(A), (true, None));
        assert!(Planes::default().leave(A));
    }

    /// The case this is for: out, in, a pass that writes only the depth plane, out.
    #[test]
    fn a_way_in_and_out_with_nothing_written_copies_nothing() {
        let mut p = Planes::default();
        assert!(p.leave(A));
        assert_eq!(p.enter(A), (false, Some(0)));
        // (A view of the depth plane is a use of the texture as unordered access.)
        p.used(A, UNORDERED_ACCESS);
        assert!(!p.leave(A));
    }

    #[test]
    fn a_store_makes_the_way_out_copy_once() {
        let mut p = Planes::default();
        assert!(p.enter(A).0);
        p.stored(A);
        assert!(p.leave(A));
        assert!(!p.leave(A));
        assert!(!p.enter(A).0);
        // The same store again, after the state it changed was copied.
        p.stored(A);
        assert!(p.leave(A));
    }

    #[test]
    fn each_way_to_write_the_texture_makes_the_way_in_copy() {
        for wanted in [0x4, 0x10, 0x400, 0x1000, 0x10 | 0x20] {
            let mut p = Planes::default();
            p.leave(A);
            p.used(A, wanted);
            let (copy, since) = p.enter(A);
            assert!(copy, "{wanted:#x}");
            assert_eq!(since.map(|s| s & WRITTEN), Some(WRITTEN), "{wanted:#x}");
            // Copied now: known again.
            assert!(!p.leave(A), "{wanted:#x}");
        }
    }

    #[test]
    fn reads_change_nothing_and_are_told_once() {
        let mut p = Planes::default();
        p.leave(A);
        p.used(A, 0x40);
        p.used(A, 0x20);
        p.used(A, 0x800);
        assert_eq!(p.enter(A), (false, Some(READ | TESTED | COPIED)));
        p.leave(A);
        assert_eq!(p.enter(A), (false, Some(0)));
    }

    /// In twice before an out: the second needs a copy only if the twin was written between, and
    /// it is no way in again after a way out.
    #[test]
    fn in_twice_before_an_out() {
        let mut p = Planes::default();
        assert_eq!(p.enter(A), (true, None));
        assert_eq!(p.enter(A), (false, None));
        p.stored(A);
        assert_eq!(p.enter(A), (true, None));
        assert!(!p.leave(A));
    }

    #[test]
    fn a_store_no_bind_sees_counts_for_every_texture_in_unordered_access() {
        let mut p = Planes::default();
        p.enter(A);
        p.leave(B);
        p.stored_unseen();
        assert!(p.leave(A));
        assert_eq!(p.enter(B), (false, Some(0)), "it was out");
    }

    /// A barrier of one plane or a range, a discard, UNDEFINED on either side.
    #[test]
    fn after_a_barrier_that_loses_it_the_next_copy_is_made() {
        let mut p = Planes::default();
        p.enter(A);
        p.enter(B);
        p.lost(A);
        assert!(p.leave(A));
        assert!(!p.leave(B));
        p.lost(A);
        assert_eq!(p.enter(A), (true, None));
    }

    #[test]
    fn textures_are_apart() {
        let mut p = Planes::default();
        p.enter(A);
        p.enter(B);
        p.stored(B);
        p.used(B, 0x10);
        assert!(!p.leave(A));
        assert!(p.leave(B));
    }

    /// The next list, or the next part of a list that was cut, knows nothing of this one.
    #[test]
    fn nothing_outlives_the_list() {
        let mut p = Planes::default();
        p.leave(A);
        p.enter(A);
        p.clear();
        assert!(p.is_empty());
        assert!(p.leave(A));
        p.clear();
        assert_eq!(p.enter(A), (true, None));
    }

    /// Uses of a texture the list has not copied are not kept.
    #[test]
    fn a_use_before_the_first_copy_is_nothing() {
        let mut p = Planes::default();
        p.stored(A);
        p.used(A, 0x10);
        p.stored_unseen();
        assert!(p.is_empty());
        assert!(p.enter(A).0);
    }

    #[test]
    fn slots_outside_the_named_entries_are_found() {
        assert!(all_named(&[], &[]));
        assert!(all_named(&[0b10], &[0b11]));
        assert!(!all_named(&[0b100], &[0b11]));
        assert!(!all_named(&[0, 1], &[u64::MAX]));
        assert!(all_named(&[1, 0], &[1]));
    }
}
