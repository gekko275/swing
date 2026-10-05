use rust_decimal::Decimal;
use swing_bars::Bar;

use crate::{Direction, StructureBreak};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderBlock {
    pub id: u64,
    pub direction: Direction,
    pub originating_break_time_ns: i64,
    pub source_candle_open_ns: i64,
    pub known_at_ns: i64,
    pub lower: Decimal,
    pub upper: Decimal,
    pub mitigated_at_ns: Option<i64>,
    pub invalidated_at_ns: Option<i64>,
    pub touch_count: u32,
}

impl OrderBlock {
    pub fn from_origin_candle(id: u64, event: &StructureBreak, origin: &Bar) -> Self {
        assert!(origin.open_time_ns < event.event_time_ns);
        Self {
            id,
            direction: event.direction,
            originating_break_time_ns: event.event_time_ns,
            source_candle_open_ns: origin.open_time_ns,
            known_at_ns: event.event_time_ns,
            lower: origin.low,
            upper: origin.high,
            mitigated_at_ns: None,
            invalidated_at_ns: None,
            touch_count: 0,
        }
    }

    pub fn active(&self) -> bool {
        self.invalidated_at_ns.is_none()
    }

    pub fn observe(&mut self, bar: &Bar) {
        if !self.active() || bar.close_time_ns < self.known_at_ns {
            return;
        }
        let overlaps = bar.high >= self.lower && bar.low <= self.upper;
        if overlaps {
            self.touch_count += 1;
            self.mitigated_at_ns.get_or_insert(bar.close_time_ns);
        }
        let invalid = match self.direction {
            Direction::Bullish => bar.close < self.lower,
            Direction::Bearish => bar.close > self.upper,
            Direction::Neutral => true,
        };
        if invalid {
            self.invalidated_at_ns = Some(bar.close_time_ns);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BreakKind, BreakRule};

    fn bar(open: i64, low: i64, high: i64, close: i64) -> Bar {
        Bar {
            open_time_ns: open,
            close_time_ns: open + 1,
            open: Decimal::new(close, 0),
            high: Decimal::new(high, 0),
            low: Decimal::new(low, 0),
            close: Decimal::new(close, 0),
            quotes: 1,
        }
    }

    fn event(direction: Direction) -> StructureBreak {
        StructureBreak {
            kind: BreakKind::Bos,
            direction,
            event_time_ns: 10,
            reference_origin_time_ns: 1,
            reference_confirmed_time_ns: 3,
            reference_price: Decimal::new(10, 0),
            break_price: Decimal::new(11, 0),
            rule: BreakRule::CloseBeyond,
        }
    }

    #[test]
    fn block_is_not_known_before_break() {
        let block = OrderBlock::from_origin_candle(1, &event(Direction::Bullish), &bar(5, 7, 9, 8));
        assert_eq!(block.known_at_ns, 10);
        assert!(block.known_at_ns > block.source_candle_open_ns);
    }

    #[test]
    fn touch_and_invalidation_are_recorded() {
        let mut block =
            OrderBlock::from_origin_candle(1, &event(Direction::Bullish), &bar(5, 7, 9, 8));
        block.observe(&bar(10, 8, 10, 9));
        assert_eq!(block.touch_count, 1);
        assert_eq!(block.mitigated_at_ns, Some(11));
        block.observe(&bar(11, 5, 8, 6));
        assert_eq!(block.invalidated_at_ns, Some(12));
    }
}
