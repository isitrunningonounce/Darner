//! How many players have each achievement, and the orders the achievements page can list them in.
//! The native program compiles this same file (`native/crates/darner-pc/src/achievements.rs`), so
//! the numbers are kept in one place.

/// The share of players who have each one (index = id - 1), in hundredths of a percent: the mean of
/// two public figures, for Xbox (TrueAchievements) and PS5 (PSNProfiles), read on 2026-12-18. They
/// were matched to the ids by gamerscore and by what each one asks for.
#[rustfmt::skip]
pub const SHARE: [u16; 54] = [
    9952, 8434, 7269, 3543, 1875, 1660, 7989, 3559, 2424, 2137,
    2106, 1823, 63, 107, 497, 565, 294, 650, 4967, 1132,
    3349, 2635, 2714, 597, 1292, 2219, 674, 778, 191, 178,
    110, 4121, 1167, 7175, 835, 860, 634, 1893, 688, 1187,
    570, 1531, 994, 2178, 5102, 2948, 965, 970, 3591, 682,
    2603, 4673, 2541, 2369,
];

/// Fewer than one player in ten: rare.
const RARE: u16 = 1_000;

pub fn rare(index: usize) -> bool {
    SHARE[index] < RARE
}

/// The share as it is shown: `35.4%`.
pub fn share(index: usize) -> String {
    let tenths = (SHARE[index] + 5) / 10;
    format!("{}.{}%", tenths / 10, tenths % 10)
}

/// What a tab's list goes by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    /// The title's own order.
    #[default]
    Title,
    Rarest,
    Common,
}

impl Order {
    pub fn next(self) -> Order {
        match self {
            Order::Title => Order::Rarest,
            Order::Rarest => Order::Common,
            Order::Common => Order::Title,
        }
    }

    /// The locale key of its name; none for the title's own.
    pub fn key(self) -> Option<&'static str> {
        match self {
            Order::Title => None,
            Order::Rarest => Some("achievements.hub.rarest"),
            Order::Common => Some("achievements.hub.common"),
        }
    }

    /// Puts `list` (indices in the title's order) into this order.
    pub fn sort(self, list: &mut [usize]) {
        match self {
            Order::Title => {}
            Order::Rarest => list.sort_by_key(|&i| SHARE[i]),
            Order::Common => list.sort_by_key(|&i| std::cmp::Reverse(SHARE[i])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_read_with_one_decimal() {
        assert_eq!([0, 12, 13, 14].map(share), ["99.5%", "0.6%", "1.1%", "5.0%"]);
        assert!(SHARE.iter().all(|&s| s > 0 && s < 10_000));
    }

    #[test]
    fn the_orders_go_round_and_run_both_ways() {
        let sorted = |order: Order| {
            let mut list = vec![0, 5, 12, 13];
            order.sort(&mut list);
            list
        };
        assert_eq!(sorted(Order::Title), [0, 5, 12, 13]);
        assert_eq!(sorted(Order::Rarest), [12, 13, 5, 0]);
        assert_eq!(sorted(Order::Common), [0, 5, 13, 12]);
        assert_eq!(Order::Title.next().next().next(), Order::Title);
    }
}
