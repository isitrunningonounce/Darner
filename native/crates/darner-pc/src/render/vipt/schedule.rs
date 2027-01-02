//! "Path tracing: only at night": when the game's clock lets it light the picture.
//! The clock is kept as the minutes of its day plus one. Zero: not known (no world yet).
const DAY: u32 = 24 * 60;

pub(super) fn sample(hours: u32, minutes: u32) -> u32 {
    if hours >= 24 || minutes >= 60 {
        return 0;
    }
    hours * 60 + minutes + 1
}

pub(super) fn jumped(previous: u32, current: u32) -> bool {
    if previous == 0 || current == 0 {
        return false;
    }
    let distance = previous.abs_diff(current);
    distance.min(DAY - distance) > 20
}

/// Why it waits (the key of a text), or None: it is night. A clock that is not told anew stands, as it does while the game is paused.
pub(super) fn waiting(clock: u32) -> Option<&'static str> {
    if clock == 0 {
        return Some("look.vipt.wait_clock");
    }
    (6 * 60..18 * 60).contains(&(clock - 1)).then_some("look.vipt.wait_evening")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_minute_and_both_boundaries() {
        for h in 0..24 {
            for m in 0..60 {
                assert_eq!(waiting(sample(h, m)).is_none(), h >= 18 || h < 6, "{h}:{m}");
            }
        }
        assert!(!jumped(sample(23, 59), sample(0, 0)));
        assert!(!jumped(sample(0, 10), sample(23, 50)));
        assert!(jumped(sample(23, 50), sample(0, 11)));
        assert!(jumped(sample(21, 0), sample(4, 0)));
    }

    #[test]
    fn a_missing_or_invalid_clock_cannot_start_paths() {
        for bad in [0, sample(24, 0), sample(18, 60), sample(u32::MAX, u32::MAX)] {
            assert_eq!(waiting(bad), Some("look.vipt.wait_clock"));
            assert!(!jumped(bad, sample(4, 0)) && !jumped(sample(4, 0), bad));
        }
        assert_eq!(waiting(sample(12, 0)), Some("look.vipt.wait_evening"));
        assert_eq!(waiting(sample(0, 0)), None);
    }
}
