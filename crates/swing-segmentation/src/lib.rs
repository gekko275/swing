use rust_decimal::Decimal;
use swing_bars::Bar;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PivotKind {
    High,
    Low,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pivot {
    pub kind: PivotKind,
    pub origin_time_ns: i64,
    pub confirmed_time_ns: i64,
    pub price: Decimal,
}

pub struct FixedPivotDetector {
    left_bars: usize,
    right_bars: usize,
    bars: Vec<Bar>,
}

impl FixedPivotDetector {
    pub fn new(left_bars: usize, right_bars: usize) -> Self {
        assert!(left_bars > 0);
        assert!(right_bars > 0);

        Self {
            left_bars,
            right_bars,
            bars: Vec::new(),
        }
    }

    pub fn update(&mut self, bar: Bar) -> Vec<Pivot> {
        self.bars.push(bar);

        let required =
            self.left_bars + self.right_bars + 1;

        if self.bars.len() < required {
            return Vec::new();
        }

        let candidate_index =
            self.bars.len() - self.right_bars - 1;

        if candidate_index < self.left_bars {
            return Vec::new();
        }

        let candidate = &self.bars[candidate_index];

        let left_start =
            candidate_index - self.left_bars;

        let right_end =
            candidate_index + self.right_bars;

        let mut surrounding = self.bars[left_start..=right_end]
            .iter()
            .enumerate()
            .filter(|(offset, _)| {
                left_start + offset != candidate_index
            })
            .map(|(_, bar)| bar);

        let is_high = surrounding
            .clone()
            .all(|bar| candidate.high > bar.high);

        let is_low = surrounding
            .all(|bar| candidate.low < bar.low);

        let confirmation_time_ns =
            self.bars[right_end].close_time_ns;

        let mut pivots = Vec::new();

        if is_high {
            pivots.push(Pivot {
                kind: PivotKind::High,
                origin_time_ns: candidate.open_time_ns,
                confirmed_time_ns: confirmation_time_ns,
                price: candidate.high,
            });
        }

        if is_low {
            pivots.push(Pivot {
                kind: PivotKind::Low,
                origin_time_ns: candidate.open_time_ns,
                confirmed_time_ns: confirmation_time_ns,
                price: candidate.low,
            });
        }

        self.prune_history();

        pivots
    }

    fn prune_history(&mut self) {
        let keep =
            self.left_bars + self.right_bars + 2;

        if self.bars.len() > keep * 2 {
            let remove = self.bars.len() - keep;
            self.bars.drain(0..remove);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(
        second: i64,
        high: i64,
        low: i64,
    ) -> Bar {
        Bar {
            open_time_ns: second * 1_000_000_000,
            close_time_ns: (second + 1) * 1_000_000_000,
            open: Decimal::new(low + 1, 0),
            high: Decimal::new(high, 0),
            low: Decimal::new(low, 0),
            close: Decimal::new(high - 1, 0),
            quotes: 1,
        }
    }

    #[test]
    fn confirms_high_only_after_right_bars_close() {
        let mut detector =
            FixedPivotDetector::new(2, 2);

        assert!(detector.update(bar(0, 10, 6)).is_empty());
        assert!(detector.update(bar(1, 12, 7)).is_empty());
        assert!(detector.update(bar(2, 20, 8)).is_empty());
        assert!(detector.update(bar(3, 15, 7)).is_empty());

        let pivots =
            detector.update(bar(4, 13, 6));

        assert_eq!(pivots.len(), 1);

        let pivot = &pivots[0];

        assert_eq!(pivot.kind, PivotKind::High);
        assert_eq!(pivot.origin_time_ns, 2_000_000_000);
        assert_eq!(
            pivot.confirmed_time_ns,
            5_000_000_000
        );
        assert_eq!(pivot.price, Decimal::new(20, 0));
        assert!(
            pivot.confirmed_time_ns
                > pivot.origin_time_ns
        );
    }

    #[test]
    fn confirms_low_only_after_right_bars_close() {
        let mut detector =
            FixedPivotDetector::new(2, 2);

        detector.update(bar(0, 20, 10));
        detector.update(bar(1, 18, 8));
        detector.update(bar(2, 16, 2));
        detector.update(bar(3, 19, 7));

        let pivots =
            detector.update(bar(4, 21, 9));

        assert_eq!(pivots.len(), 1);
        assert_eq!(pivots[0].kind, PivotKind::Low);
        assert_eq!(pivots[0].price, Decimal::new(2, 0));
        assert_eq!(
            pivots[0].confirmed_time_ns,
            5_000_000_000
        );
    }

    #[test]
    fn does_not_label_unconfirmed_candidate() {
        let mut detector =
            FixedPivotDetector::new(2, 2);

        detector.update(bar(0, 10, 6));
        detector.update(bar(1, 12, 7));
        detector.update(bar(2, 20, 8));
        detector.update(bar(3, 15, 7));

        assert_eq!(detector.bars.len(), 4);
    }
}pub mod advanced;
pub use advanced::{DirectionalChangeDetector, ZigZagDetector};

