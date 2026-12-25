//! What the engine aims to have of each kind of thing on a card with little memory ("Streamed resources" in docs/PC_SYSTEM.md).
//!
//! The engine shows less of a kind that is over its budget: of textures, up to half of their size in both directions. For a card with less than
//! 10 GiB the budgets begin at a part of the console's. From there on they follow the room the card really has: while some is left, a kind the game
//! wants more of gets it, a little each second, up to what the console gives it; when the card comes near its limit, all of them give some back.
use super::memory::PAGE;

pub(super) const KINDS: usize = 10;
/// Textures. The engine takes 200 MiB off their budget before it compares, and makes them no larger while less than 50 are left.
pub(super) const TEXTURES: usize = 0;
const TEXTURES_LEFT: u64 = 250 << 20;
/// From this kind's budget the engine also works out the size of something else: it stays what it was at the start.
const FIXED: usize = 2;
/// So many steps lead from the least to the most.
const STEPS: u64 = 16;
/// Bytes the card has to have left for another step: what the last ones asked for is still on its way.
const ROOM: i64 = 128 << 20;

/// A budget of the engine's for one kind, when it is to aim for `target` instead of the `pool` it has.
pub(super) fn lowered(share: u64, target: u64, pool: u64) -> u64 {
    ((u128::from(share) * u128::from(target) / u128::from(pool)) as u64) & !(PAGE as u64 - 1)
}

/// The budgets of all kinds.
#[derive(Clone, Debug)]
pub(super) struct Aim {
    least: [u64; KINDS],
    most: [u64; KINDS],
    pub(super) now: [u64; KINDS],
}

impl Aim {
    /// `most`: the engine's own.
    pub(super) fn new(most: [u64; KINDS], target: u64, pool: u64) -> Aim {
        let least = most.map(|share| lowered(share, target.min(pool), pool));
        Aim { least, most, now: least }
    }

    /// A second has passed. `used`: bytes there are of each kind; `left`: what the card has left before it is near its limit (below nought: what is
    /// over), nothing if nobody knows; `spare`: whether the PC has memory left for more. Whether a budget is another one now.
    pub(super) fn step(&mut self, used: [u64; KINDS], left: Option<i64>, spare: bool) -> bool {
        let before = self.now;
        for (i, now) in self.now.iter_mut().enumerate().filter(|&(i, _)| i != FIXED) {
            let (least, most) = (self.least[i], self.most[i]);
            let step = ((most - least) / STEPS).next_multiple_of(PAGE as u64);
            let near = if i == TEXTURES { TEXTURES_LEFT } else { *now / 8 };
            match left {
                Some(left) if left < 0 => *now = now.saturating_sub(2 * step).max(least),
                Some(left) if left >= ROOM && spare && used[i] + near >= *now => *now = (*now + step).min(most),
                _ => {}
            }
        }
        self.now != before
    }

    /// Whether everything is at its most or at its least; neither: nothing.
    pub(super) fn end(&self) -> Option<bool> {
        let at = |of: &[u64; KINDS]| (0..KINDS).filter(|&i| i != FIXED).all(|i| self.now[i] == of[i]);
        if at(&self.least) { Some(false) } else { at(&self.most).then_some(true) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;
    /// The smaller console's.
    const OWN: [u64; KINDS] = [1029 * MIB, 96 * MIB, 100 * MIB, 80 * MIB, 100 * MIB, 16 * MIB, 8 * MIB, 16 * MIB, MIB, 0];
    const POOL: u64 = 3977 * MIB;

    fn small() -> Aim {
        Aim::new(OWN, 2672 * MIB, POOL)
    }

    #[test]
    fn budgets_begin_lower_by_the_same_ratio() {
        assert_eq!(lowered(1000 * MIB, 2500 * MIB, 5000 * MIB), 500 * MIB);
        assert_eq!(lowered(MIB, MIB, 3 * MIB), 0x5_0000);
        assert_eq!(small().now[TEXTURES] / MIB, 691);
        assert_eq!(small().end(), Some(false));
        assert_eq!(Aim::new(OWN, 5000 * MIB, POOL).now, OWN, "never more than the engine's own");
    }

    #[test]
    fn a_kind_the_game_wants_more_of_gets_it_while_the_card_has_room() {
        let mut aim = small();
        let begin = aim.now;
        let mut used = [0; KINDS];
        used[TEXTURES] = 500 * MIB;
        assert!(aim.step(used, Some(ROOM), true));
        assert!(aim.now[TEXTURES] > begin[TEXTURES] && aim.now[TEXTURES] < begin[TEXTURES] + 25 * MIB);
        assert_eq!(aim.now[1..9], begin[1..9], "nobody wants more of the others");
        // The game takes what it gets.
        for _ in 0..STEPS {
            used = aim.now;
            used[TEXTURES] -= 200 * MIB;
            aim.step(used, Some(ROOM), true);
        }
        let mut most = OWN;
        most[FIXED] = begin[FIXED];
        assert_eq!(aim.now, most);
        assert_eq!(aim.end(), Some(true));
        assert!(!aim.step(used, Some(10 * ROOM), true), "the console's are the most");
    }

    #[test]
    fn nothing_grows_without_room_or_want() {
        let mut aim = small();
        let full = OWN;
        assert!(!aim.step(full, Some(ROOM - 1), true), "the card is nearly full");
        assert!(!aim.step(full, Some(ROOM), false), "the PC has no memory left");
        assert!(!aim.step(full, None, true), "nobody knows");
        assert!(!aim.step([0; KINDS], Some(10 * ROOM), true), "nobody wants more");
    }

    #[test]
    fn a_card_that_fills_up_gets_them_back_and_never_more_than_was_given() {
        let mut aim = small();
        let begin = aim.now;
        while aim.step(OWN, Some(ROOM), true) {}
        assert!(aim.step(OWN, Some(-1), true));
        assert_eq!(aim.end(), None);
        assert!(!aim.step(OWN, Some(0), true), "it stays there until there is room");
        for _ in 0..STEPS {
            aim.step(OWN, Some(-1), true);
        }
        assert_eq!(aim.now, begin);
        assert!(!aim.step(OWN, Some(i64::MIN), true));
    }
}
