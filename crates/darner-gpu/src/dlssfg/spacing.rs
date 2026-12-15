//! Opt-in 4x NGX scheduling and swap-chain return intervals.
//! The deadline fit fits each generated frame to the time left before
//! the next real one; the stability report uses a five-second window. Present returning S_OK is
//! observable here, scanout at the monitor is not.
use super::{Duration, Generator, Instant, OnceLock, Shown, VecDeque};

const PERIOD: Duration = Duration::from_secs(5);

fn flags() -> (bool, bool) {
    static FLAGS: OnceLock<(bool, bool)> = OnceLock::new();
    *FLAGS.get_or_init(|| {
        let fit = std::env::var("DARNER_FG_DEADLINE").is_ok_and(|s| s.trim() == "1");
        let report = std::env::var("DARNER_FG_STABILITY").is_ok_and(|s| s.trim() == "report");
        (fit, report)
    })
}

pub(super) fn enabled(generator: Generator, each: u32, anchored: bool) -> (bool, bool) {
    if generator != Generator::Dlss || each != 3 {
        return (false, false);
    }
    let (fit, report) = flags();
    (fit && anchored, report)
}

/// Keep the original end of a 4x batch even when the first generated
/// picture took a while. Only the two intermediate deadlines can move.
/// Other shapes use the original uniform-shift rule.
pub(super) fn adjust(
    q: &mut VecDeque<(Instant, Shown)>,
    start: Instant,
    shift: Duration,
    fit: bool,
) {
    if fit
        && q.len() == 3
        && q[0].1 == Shown::Generated(1)
        && q[1].1 == Shown::Generated(2)
        && q[2].1 == Shown::Kept
    {
        let end = q[2].0;
        let first = (start + shift).min(end);
        let span = end.duration_since(first);
        q[0].0 = first + span / 3;
        q[1].0 = first + span * 2 / 3;
    } else {
        for (at, _) in q {
            *at += shift;
        }
    }
}

/// Already serialized by PRESENTING. Track only fully generated NGX 4x
/// batches. A failed Present or plain frame breaks the interval chain.
pub(super) struct Window {
    start: Instant,
    last: Option<Instant>,
    gaps: Vec<u64>,
    batches: u32,
    kept: u32,
    generated: u32,
    late: u32,
    dropped: u32,
    other: u32,
    failed: u32,
}

impl Window {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            start: now,
            last: None,
            gaps: Vec::with_capacity(2048),
            batches: 0,
            kept: 0,
            generated: 0,
            late: 0,
            dropped: 0,
            other: 0,
            failed: 0,
        }
    }

    pub(super) fn returned(&mut self, shown: Shown, status: i32, now: Instant) {
        if status != 0 {
            self.last = None;
            if status < 0 {
                self.failed += 1;
            } else {
                self.other += 1;
            }
            return;
        }
        match shown {
            Shown::Kept => self.kept += 1,
            Shown::Generated(_) => self.generated += 1,
        }
        if let Some(previous) = self.last.replace(now) {
            self.gaps
                .push(now.saturating_duration_since(previous).as_micros() as u64);
        }
    }

    pub(super) fn skipped(&mut self, count: u64) {
        self.dropped += count as u32;
    }

    pub(super) fn caught_up(&mut self) {
        self.late += 1;
    }

    // Finish the previous batch before counting the first picture of a new one.
    pub(super) fn begin(&mut self, now: Instant, fit: bool) {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= PERIOD && self.batches != 0 {
            self.gaps.sort_unstable();
            let (p50, p95, p99) = quantiles(&self.gaps);
            tracing::info!(
                deadline = fit,
                batches = self.batches,
                kept = self.kept,
                generated = self.generated,
                late_kept = self.late,
                skipped = self.dropped,
                failed = self.failed,
                other_status = self.other,
                seconds = elapsed.as_secs_f64(),
                intervals = self.gaps.len(),
                p50_us = p50,
                p95_us = p95,
                p99_us = p99,
                "NGX 4x swap-chain Present returns (DARNER_FG_STABILITY)"
            );
            let last = self.last;
            let mut gaps = std::mem::take(&mut self.gaps);
            gaps.clear();
            *self = Self {
                start: now,
                last,
                gaps,
                batches: 0,
                kept: 0,
                generated: 0,
                late: 0,
                dropped: 0,
                other: 0,
                failed: 0,
            };
        }
        self.batches += 1;
    }
}

fn quantiles(sorted: &[u64]) -> (u64, u64, u64) {
    if sorted.is_empty() {
        return (0, 0, 0);
    }
    let at = |p: usize| sorted[(sorted.len() * p).div_ceil(100) - 1];
    (at(50), at(95), at(99))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dlssfg::{anchor_wait_cap, take_due};

    fn ms(t: u64) -> Duration {
        Duration::from_millis(t)
    }

    fn batch(t: Instant, n: u32) -> VecDeque<(Instant, Shown)> {
        (1..=n)
            .map(|i| {
                (
                    t + ms(8) * i,
                    if i == n {
                        Shown::Kept
                    } else {
                        Shown::Generated(i as usize)
                    },
                )
            })
            .collect()
    }

    #[test]
    fn only_ngx_four_x_can_opt_in() {
        for g in [Generator::Fsr, Generator::Mvfg, Generator::Ditto] {
            assert_eq!(enabled(g, 3, true), (false, false));
        }
        for n in [0, 1, 2, 4, 5] {
            assert_eq!(enabled(Generator::Dlss, n, true), (false, false));
        }
        assert!(!enabled(Generator::Dlss, 3, false).0);
    }

    #[test]
    fn original_schedule_when_disabled_or_not_four_x() {
        let t = Instant::now();
        for n in 0..=5 {
            let mut q = batch(t, n);
            adjust(&mut q, t, ms(6), n != 3);
            assert!(q == batch(t + ms(6), n));
        }
    }

    #[test]
    fn four_x_keeps_title_deadline_and_order() {
        let t = Instant::now();
        let mut q = batch(t, 3);
        adjust(&mut q, t, ms(6), true);
        for (i, m) in [12, 18, 24].into_iter().enumerate() {
            assert_eq!(q[i].0, t + ms(m));
        }
        assert!(take_due(&mut q, t + ms(19)) == Some((Shown::Generated(2), 1)));
        assert!(take_due(&mut q, t + ms(24)) == Some((Shown::Kept, 0)));
        assert!(q.is_empty());
    }

    #[test]
    fn late_anchor_still_shows_kept_exactly_once() {
        let t = Instant::now();
        let mut q = batch(t, 3);
        adjust(&mut q, t, ms(36), true);
        assert!(take_due(&mut q, t + ms(36)) == Some((Shown::Kept, 2)));
        assert!(q.is_empty());
    }

    #[test]
    fn bounded_shifts_do_not_reorder_pictures() {
        let t = Instant::now();
        for us in [4000, 16667, 33333, 41123, 160000] {
            let interval = Duration::from_micros(us);
            let step = interval / 4;
            let cap = anchor_wait_cap(interval, 3);
            for shift in [Duration::ZERO, cap / 2, cap] {
                let mut q = batch(t, 3);
                for (i, (at, _)) in q.iter_mut().enumerate() {
                    *at = t + step * (i as u32 + 1);
                }
                adjust(&mut q, t, shift, true);
                assert!(t + shift < q[0].0 && q[0].0 < q[1].0 && q[1].0 < q[2].0);
                assert_eq!(q[2].0, t + step * 3);
            }
        }
    }

    #[test]
    fn count_only_plain_success_and_break_failed_intervals() {
        let t = Instant::now();
        let mut w = Window::new(t);
        w.begin(t, true);
        for (i, status) in [0, 0, 1, 0, -1, 0].into_iter().enumerate() {
            w.returned(Shown::Generated(0), status, t + ms(10 * i as u64));
        }
        w.caught_up();
        w.skipped(2);
        w.returned(Shown::Kept, 0, t + ms(62));
        assert_eq!(
            (w.generated, w.kept, w.other, w.failed, w.late, w.dropped),
            (4, 1, 1, 1, 1, 2)
        );
        assert_eq!(w.gaps, vec![10000, 12000]);
        w.begin(t + PERIOD, true);
        assert_eq!(
            (w.batches, w.generated, w.kept, w.late, w.dropped),
            (1, 0, 0, 0, 0)
        );
        assert!(w.gaps.is_empty());
        assert_eq!(quantiles(&[]), (0, 0, 0));
        assert_eq!(quantiles(&(1..=100).collect::<Vec<_>>()), (50, 95, 99));
    }
}
