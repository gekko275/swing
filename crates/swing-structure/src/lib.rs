use rust_decimal::Decimal;
use swing_bars::Bar;
use swing_segmentation::{Pivot, PivotKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Bullish,
    Bearish,
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakKind {
    Bos,
    Choch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakRule {
    CloseBeyond,
    WickBeyond,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructureBreak {
    pub kind: BreakKind,
    pub direction: Direction,
    pub event_time_ns: i64,
    pub reference_origin_time_ns: i64,
    pub reference_confirmed_time_ns: i64,
    pub reference_price: Decimal,
    pub break_price: Decimal,
    pub rule: BreakRule,
}

pub struct StructureEngine {
    direction: Direction,
    rule: BreakRule,
    latest_high: Option<Pivot>,
    latest_low: Option<Pivot>,
    broken_high_origin: Option<i64>,
    broken_low_origin: Option<i64>,
}

impl StructureEngine {
    pub fn new(rule: BreakRule) -> Self {
        Self {
            direction: Direction::Neutral,
            rule,
            latest_high: None,
            latest_low: None,
            broken_high_origin: None,
            broken_low_origin: None,
        }
    }

    pub fn direction(&self) -> Direction {
        self.direction
    }

    pub fn ingest_pivot(&mut self, pivot: Pivot) {
        match pivot.kind {
            PivotKind::High => {
                self.broken_high_origin = None;
                self.latest_high = Some(pivot);
            }
            PivotKind::Low => {
                self.broken_low_origin = None;
                self.latest_low = Some(pivot);
            }
        }
    }

    pub fn update_bar(&mut self, bar: &Bar) -> Vec<StructureBreak> {
        let mut events = Vec::new();
        let up_price = match self.rule {
            BreakRule::CloseBeyond => bar.close,
            BreakRule::WickBeyond => bar.high,
        };
        let down_price = match self.rule {
            BreakRule::CloseBeyond => bar.close,
            BreakRule::WickBeyond => bar.low,
        };

        if let Some(reference) = self.latest_high.clone() {
            let unbroken = self.broken_high_origin
                != Some(reference.origin_time_ns);
            if unbroken && up_price > reference.price {
                let kind = self.classify(Direction::Bullish);
                self.direction = Direction::Bullish;
                self.broken_high_origin = Some(reference.origin_time_ns);
                events.push(Self::event(
                    kind,
                    Direction::Bullish,
                    bar.close_time_ns,
                    &reference,
                    up_price,
                    self.rule,
                ));
            }
        }

        if let Some(reference) = self.latest_low.clone() {
            let unbroken = self.broken_low_origin
                != Some(reference.origin_time_ns);
            if unbroken && down_price < reference.price {
                let kind = self.classify(Direction::Bearish);
                self.direction = Direction::Bearish;
                self.broken_low_origin = Some(reference.origin_time_ns);
                events.push(Self::event(
                    kind,
                    Direction::Bearish,
                    bar.close_time_ns,
                    &reference,
                    down_price,
                    self.rule,
                ));
            }
        }

        events
    }

    fn classify(&self, break_direction: Direction) -> BreakKind {
        match self.direction {
            Direction::Neutral => BreakKind::Bos,
            current if current == break_direction => BreakKind::Bos,
            _ => BreakKind::Choch,
        }
    }

    fn event(
        kind: BreakKind,
        direction: Direction,
        event_time_ns: i64,
        reference: &Pivot,
        break_price: Decimal,
        rule: BreakRule,
    ) -> StructureBreak {
        StructureBreak {
            kind,
            direction,
            event_time_ns,
            reference_origin_time_ns: reference.origin_time_ns,
            reference_confirmed_time_ns: reference.confirmed_time_ns,
            reference_price: reference.price,
            break_price,
            rule,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pivot(kind: PivotKind, price: i64, origin: i64) -> Pivot {
        Pivot {
            kind,
            origin_time_ns: origin,
            confirmed_time_ns: origin + 2,
            price: Decimal::new(price, 0),
        }
    }

    fn bar(close_time: i64, high: i64, low: i64, close: i64) -> Bar {
        Bar {
            open_time_ns: close_time - 1,
            close_time_ns: close_time,
            open: Decimal::new(close, 0),
            high: Decimal::new(high, 0),
            low: Decimal::new(low, 0),
            close: Decimal::new(close, 0),
            quotes: 1,
        }
    }

    #[test]
    fn first_upward_break_is_bullish_bos() {
        let mut engine = StructureEngine::new(BreakRule::CloseBeyond);
        engine.ingest_pivot(pivot(PivotKind::High, 10, 1));

        let events = engine.update_bar(&bar(10, 12, 9, 11));

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, BreakKind::Bos);
        assert_eq!(events[0].direction, Direction::Bullish);
        assert_eq!(engine.direction(), Direction::Bullish);
    }

    #[test]
    fn opposite_break_after_bullish_state_is_bearish_choch() {
        let mut engine = StructureEngine::new(BreakRule::CloseBeyond);
        engine.ingest_pivot(pivot(PivotKind::High, 10, 1));
        engine.ingest_pivot(pivot(PivotKind::Low, 5, 2));
        engine.update_bar(&bar(10, 12, 8, 11));

        let events = engine.update_bar(&bar(11, 7, 3, 4));

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, BreakKind::Choch);
        assert_eq!(events[0].direction, Direction::Bearish);
        assert_eq!(engine.direction(), Direction::Bearish);
    }

    #[test]
    fn wick_does_not_break_under_close_rule() {
        let mut engine = StructureEngine::new(BreakRule::CloseBeyond);
        engine.ingest_pivot(pivot(PivotKind::High, 10, 1));

        let events = engine.update_bar(&bar(10, 12, 8, 9));

        assert!(events.is_empty());
        assert_eq!(engine.direction(), Direction::Neutral);
    }

    #[test]
    fn one_reference_emits_only_one_break() {
        let mut engine = StructureEngine::new(BreakRule::CloseBeyond);
        engine.ingest_pivot(pivot(PivotKind::High, 10, 1));

        assert_eq!(engine.update_bar(&bar(10, 12, 9, 11)).len(), 1);
        assert!(engine.update_bar(&bar(11, 13, 10, 12)).is_empty());
    }

    #[test]
    fn event_cannot_precede_pivot_confirmation() {
        let mut engine = StructureEngine::new(BreakRule::CloseBeyond);
        engine.ingest_pivot(pivot(PivotKind::High, 10, 5));

        let events = engine.update_bar(&bar(10, 12, 9, 11));

        assert!(events[0].event_time_ns >= events[0].reference_confirmed_time_ns);
    }
}
pub mod order_block;
pub use order_block::OrderBlock;

