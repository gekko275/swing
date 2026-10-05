use rust_decimal::Decimal;
use swing_bars::Bar;

use crate::{Pivot, PivotKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZigZagTrend {
    Unknown,
    Rising,
    Falling,
}

/// Causal price-magnitude segmentation. A pivot is confirmed only after price
/// reverses by `threshold`; origin and confirmation times remain distinct.
pub struct ZigZagDetector {
    threshold: Decimal,
    trend: ZigZagTrend,
    extreme_price: Option<Decimal>,
    extreme_origin_ns: i64,
}

impl ZigZagDetector {
    pub fn new(threshold: Decimal) -> Self {
        assert!(threshold > Decimal::ZERO);
        Self {
            threshold,
            trend: ZigZagTrend::Unknown,
            extreme_price: None,
            extreme_origin_ns: 0,
        }
    }

    pub fn update(&mut self, bar: &Bar) -> Vec<Pivot> {
        let Some(extreme) = self.extreme_price else {
            self.extreme_price = Some(bar.close);
            self.extreme_origin_ns = bar.close_time_ns;
            return Vec::new();
        };

        match self.trend {
            ZigZagTrend::Unknown => {
                if bar.high - extreme >= self.threshold {
                    self.trend = ZigZagTrend::Rising;
                    self.extreme_price = Some(bar.high);
                    self.extreme_origin_ns = bar.open_time_ns;
                } else if extreme - bar.low >= self.threshold {
                    self.trend = ZigZagTrend::Falling;
                    self.extreme_price = Some(bar.low);
                    self.extreme_origin_ns = bar.open_time_ns;
                }
                Vec::new()
            }
            ZigZagTrend::Rising => {
                if bar.high > extreme {
                    self.extreme_price = Some(bar.high);
                    self.extreme_origin_ns = bar.open_time_ns;
                    return Vec::new();
                }
                if extreme - bar.low >= self.threshold {
                    let pivot = Pivot {
                        kind: PivotKind::High,
                        origin_time_ns: self.extreme_origin_ns,
                        confirmed_time_ns: bar.close_time_ns,
                        price: extreme,
                    };
                    self.trend = ZigZagTrend::Falling;
                    self.extreme_price = Some(bar.low);
                    self.extreme_origin_ns = bar.open_time_ns;
                    return vec![pivot];
                }
                Vec::new()
            }
            ZigZagTrend::Falling => {
                if bar.low < extreme {
                    self.extreme_price = Some(bar.low);
                    self.extreme_origin_ns = bar.open_time_ns;
                    return Vec::new();
                }
                if bar.high - extreme >= self.threshold {
                    let pivot = Pivot {
                        kind: PivotKind::Low,
                        origin_time_ns: self.extreme_origin_ns,
                        confirmed_time_ns: bar.close_time_ns,
                        price: extreme,
                    };
                    self.trend = ZigZagTrend::Rising;
                    self.extreme_price = Some(bar.high);
                    self.extreme_origin_ns = bar.open_time_ns;
                    return vec![pivot];
                }
                Vec::new()
            }
        }
    }
}

/// Directional-change segmentation on closing prices.
pub struct DirectionalChangeDetector {
    threshold: Decimal,
    reference: Option<Decimal>,
    reference_origin_ns: i64,
    rising: Option<bool>,
}

impl DirectionalChangeDetector {
    pub fn new(threshold: Decimal) -> Self {
        assert!(threshold > Decimal::ZERO);
        Self {
            threshold,
            reference: None,
            reference_origin_ns: 0,
            rising: None,
        }
    }

    pub fn update(&mut self, bar: &Bar) -> Vec<Pivot> {
        let Some(reference) = self.reference else {
            self.reference = Some(bar.close);
            self.reference_origin_ns = bar.close_time_ns;
            return Vec::new();
        };

        match self.rising {
            None => {
                if bar.close - reference >= self.threshold {
                    self.rising = Some(true);
                    self.reference = Some(bar.close);
                    self.reference_origin_ns = bar.close_time_ns;
                } else if reference - bar.close >= self.threshold {
                    self.rising = Some(false);
                    self.reference = Some(bar.close);
                    self.reference_origin_ns = bar.close_time_ns;
                }
                Vec::new()
            }
            Some(true) if bar.close > reference => {
                self.reference = Some(bar.close);
                self.reference_origin_ns = bar.close_time_ns;
                Vec::new()
            }
            Some(true) if reference - bar.close >= self.threshold => {
                let pivot = Pivot {
                    kind: PivotKind::High,
                    origin_time_ns: self.reference_origin_ns,
                    confirmed_time_ns: bar.close_time_ns,
                    price: reference,
                };
                self.rising = Some(false);
                self.reference = Some(bar.close);
                self.reference_origin_ns = bar.close_time_ns;
                vec![pivot]
            }
            Some(false) if bar.close < reference => {
                self.reference = Some(bar.close);
                self.reference_origin_ns = bar.close_time_ns;
                Vec::new()
            }
            Some(false) if bar.close - reference >= self.threshold => {
                let pivot = Pivot {
                    kind: PivotKind::Low,
                    origin_time_ns: self.reference_origin_ns,
                    confirmed_time_ns: bar.close_time_ns,
                    price: reference,
                };
                self.rising = Some(true);
                self.reference = Some(bar.close);
                self.reference_origin_ns = bar.close_time_ns;
                vec![pivot]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(second: i64, price: i64) -> Bar {
        let price = Decimal::new(price, 0);
        Bar {
            open_time_ns: second,
            close_time_ns: second + 1,
            open: price,
            high: price,
            low: price,
            close: price,
            quotes: 1,
        }
    }

    #[test]
    fn zigzag_confirms_only_after_reversal() {
        let mut detector = ZigZagDetector::new(Decimal::new(3, 0));
        assert!(detector.update(&bar(0, 10)).is_empty());
        assert!(detector.update(&bar(1, 14)).is_empty());
        assert!(detector.update(&bar(2, 17)).is_empty());
        let pivots = detector.update(&bar(3, 13));
        assert_eq!(pivots[0].kind, PivotKind::High);
        assert_eq!(pivots[0].price, Decimal::new(17, 0));
        assert!(pivots[0].confirmed_time_ns > pivots[0].origin_time_ns);
    }

    #[test]
    fn directional_change_confirms_turn() {
        let mut detector = DirectionalChangeDetector::new(Decimal::new(2, 0));
        detector.update(&bar(0, 10));
        detector.update(&bar(1, 13));
        detector.update(&bar(2, 16));
        let pivots = detector.update(&bar(3, 13));
        assert_eq!(pivots.len(), 1);
        assert_eq!(pivots[0].kind, PivotKind::High);
    }
}
