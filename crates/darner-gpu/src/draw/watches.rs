//! The slots of the heap buffer pass's [`super::Picks`] by the range of
//! title memory each watches.
//!
//! A pass asks which watched ranges the copy changes since the last pass
//! meet. Without the index every range is asked in turn (some 70,000 to
//! 85,000 ranges for about twenty changes, several ms of every frame on the
//! thread that records the frame's first list with such a shader).
//!
//! With the index (the default; `DARNER_WATCH_INDEX=0` asks every range
//! again): ranges of up to [`Watches::LONG`] bytes are kept in order by
//! where they begin, so those that meet a change begin in a window before
//! its end; the few longer ones are still asked each. A range that meets
//! several changes is named once. A pass's first look, and one after more
//! changes or releases than their logs keep, still takes every slot.

use super::meets;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Watches {
    /// Whether the index is kept (`DARNER_WATCH_INDEX`); fixed when made.
    indexed: bool,
    /// Without the index: every range, asked each at a pass.
    flat: crate::host::FastMap<(u64, u64), BTreeSet<u32>>,
    /// With it: the ranges of up to [`Watches::LONG`] bytes, in order.
    short: BTreeMap<(u64, u64), BTreeSet<u32>>,
    /// With it: the longer ranges, asked each.
    long: crate::host::FastMap<(u64, u64), BTreeSet<u32>>,
}

impl Watches {
    const LONG: u64 = 1 << 20;

    /// Kept as `DARNER_WATCH_INDEX` says.
    pub(super) fn new() -> Self {
        Self::with_index(crate::perf_flags::watch_index())
    }

    fn with_index(indexed: bool) -> Self {
        Self { indexed, flat: Default::default(), short: BTreeMap::new(), long: Default::default() }
    }

    fn is_long((start, end): (u64, u64)) -> bool {
        end.saturating_sub(start) > Self::LONG
    }

    /// Whether no range is watched.
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.flat.is_empty() && self.short.is_empty() && self.long.is_empty()
    }

    fn map_of(&mut self, watch: (u64, u64)) -> MapOf<'_> {
        if !self.indexed {
            MapOf::Hashed(&mut self.flat)
        } else if Self::is_long(watch) {
            MapOf::Hashed(&mut self.long)
        } else {
            MapOf::Ordered(&mut self.short)
        }
    }

    pub(super) fn insert(&mut self, watch: (u64, u64), slot: u32) {
        match self.map_of(watch) {
            MapOf::Hashed(map) => {
                map.entry(watch).or_default().insert(slot);
            }
            MapOf::Ordered(map) => {
                map.entry(watch).or_default().insert(slot);
            }
        }
    }

    pub(super) fn remove(&mut self, watch: (u64, u64), slot: u32) {
        match self.map_of(watch) {
            MapOf::Hashed(map) => {
                if let Some(at) = map.get_mut(&watch) {
                    at.remove(&slot);
                    if at.is_empty() {
                        map.remove(&watch);
                    }
                }
            }
            MapOf::Ordered(map) => {
                if let Some(at) = map.get_mut(&watch) {
                    at.remove(&slot);
                    if at.is_empty() {
                        map.remove(&watch);
                    }
                }
            }
        }
    }

    /// Adds to `slots` the slots of each range that meets one of `changes`
    /// (in the order and form [`super::joined`] gives them), once per range.
    pub(super) fn meeting(&self, changes: &[(u64, u64)], slots: &mut Vec<u32>) {
        if !self.indexed {
            for (watch, at) in &self.flat {
                if meets(changes, *watch) {
                    slots.extend(at.iter().copied());
                }
            }
            return;
        }
        // The changes are apart and in order. A short range meets `[from,
        // to)` when it begins before `to` and ends after `from`, so it
        // begins less than `LONG` before `from`. Of the changes it meets it
        // is named at the first: a range that begins before the previous
        // change ends and meets this one met that one too.
        let mut previous_end = 0;
        for &(from, to) in changes {
            let window = (from.saturating_sub(Self::LONG), 0)..(to, 0);
            for (&(start, end), at) in self.short.range(window) {
                if start >= previous_end && end > from {
                    slots.extend(at.iter().copied());
                }
            }
            previous_end = to;
        }
        for (watch, at) in &self.long {
            if meets(changes, *watch) {
                slots.extend(at.iter().copied());
            }
        }
    }
}

impl Default for Watches {
    /// As [`Watches::new`]: [`super::Picks`] is made by `Default`.
    fn default() -> Self {
        Self::new()
    }
}

enum MapOf<'a> {
    Hashed(&'a mut crate::host::FastMap<(u64, u64), BTreeSet<u32>>),
    Ordered(&'a mut BTreeMap<(u64, u64), BTreeSet<u32>>),
}

#[cfg(test)]
mod tests {
    use super::Watches;
    use crate::draw::{joined, meets};

    #[test]
    fn one_watch_crossing_several_changes_is_counted_once() {
        for indexed in [false, true] {
            let mut watches = Watches::with_index(indexed);
            watches.insert((0, 10), 3);
            watches.insert((2, 4), 4);
            watches.insert((2, 4), 5);
            watches.remove((2, 4), 5);
            let mut found = Vec::new();
            watches.meeting(&[(0, 2), (4, 6), (8, 10)], &mut found);
            assert_eq!(found, [3], "indexed {indexed}");
            found.clear();
            watches.meeting(&[(2, 4)], &mut found);
            found.sort_unstable();
            assert_eq!(found, [3, 4], "indexed {indexed}");
        }
    }

    /// The slots found for a pass's changes are those the look at every
    /// range finds, with the index and without: ranges short and long,
    /// empty ones, ones that touch a change at one end only.
    #[test]
    fn the_ranges_a_change_meets_are_found_as_by_asking_each() {
        for indexed in [false, true] {
            // A small generator: the same ranges every run.
            let mut seed = 0x2545_f491_4f6c_dd1du64;
            let mut next = move |most: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed % most
            };
            let mut watches = Watches::with_index(indexed);
            let mut all: Vec<((u64, u64), u32)> = Vec::new();
            for slot in 0..4000u32 {
                let start = next(64 << 20);
                let len = match slot % 50 {
                    0 => next(48 << 20),
                    1 => 0,
                    2 => Watches::LONG + u64::from(slot) % 3 - 1,
                    _ => next(8192),
                };
                let watch = (start, start + len);
                watches.insert(watch, slot);
                all.push((watch, slot));
            }
            // Some leave again, as slots do between passes.
            for &(watch, slot) in all.iter().filter(|w| w.1 % 7 == 0) {
                watches.remove(watch, slot);
            }
            all.retain(|w| w.1 % 7 != 0);
            if indexed {
                assert!(!watches.long.is_empty() && !watches.short.is_empty() && watches.flat.is_empty());
            } else {
                assert!(watches.long.is_empty() && watches.short.is_empty() && !watches.flat.is_empty());
            }
            for round in 0..40 {
                let mut raw: Vec<(u64, u64)> = (0..1 + round % 30)
                    .map(|_| {
                        let start = next(64 << 20);
                        (start, start + next(if round % 4 == 0 { 4 << 20 } else { 4096 }))
                    })
                    .collect();
                // Changes that end exactly where a kept range begins or
                // begin where one ends: touching is not meeting.
                if let Some(&((start, end), _)) = all.get(round as usize * 13) {
                    raw.push((start.saturating_sub(64), start));
                    raw.push((end, end + 64));
                }
                let changes = joined(raw);
                let mut found = Vec::new();
                watches.meeting(&changes, &mut found);
                found.sort_unstable();
                let mut asked: Vec<u32> = all.iter().filter(|w| meets(&changes, w.0)).map(|w| w.1).collect();
                asked.sort_unstable();
                assert_eq!(found, asked, "indexed {indexed}, round {round}");
            }
        }
    }
}
