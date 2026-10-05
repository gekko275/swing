use rust_decimal::Decimal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    pub open_time_ns: i64,
    pub close_time_ns: i64,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    pub quotes: u64,
}

impl Bar {
    fn new(open_time_ns: i64, duration_ns: i64, price: Decimal) -> Self {
        Self {
            open_time_ns,
            close_time_ns: open_time_ns + duration_ns,
            open: price,
            high: price,
            low: price,
            close: price,
            quotes: 1,
        }
    }

    fn update(&mut self, price: Decimal) {
        self.high = self.high.max(price);
        self.low = self.low.min(price);
        self.close = price;
        self.quotes += 1;
    }
}

pub struct BarBuilder {
    duration_ns: i64,
    current: Option<Bar>,
}

impl BarBuilder {
    pub fn new(duration_ns: i64) -> Self {
        assert!(duration_ns > 0);

        Self {
            duration_ns,
            current: None,
        }
    }

    pub fn update(&mut self, timestamp_ns: i64, price: Decimal) -> Option<Bar> {
        let bucket =
            timestamp_ns - timestamp_ns.rem_euclid(self.duration_ns);

        match self.current.as_mut() {
            Some(bar) if bar.open_time_ns == bucket => {
                bar.update(price);
                None
            }
            Some(_) => {
                let completed = self.current.take();

                self.current = Some(Bar::new(
                    bucket,
                    self.duration_ns,
                    price,
                ));

                completed
            }
            None => {
                self.current = Some(Bar::new(
                    bucket,
                    self.duration_ns,
                    price,
                ));

                None
            }
        }
    }

    pub fn finish(&mut self) -> Option<Bar> {
        self.current.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_quotes_into_one_second_bar() {
        let mut builder = BarBuilder::new(1_000_000_000);

        assert_eq!(
            builder.update(
                1_100_000_000,
                Decimal::new(11001, 4),
            ),
            None
        );

        assert_eq!(
            builder.update(
                1_500_000_000,
                Decimal::new(11003, 4),
            ),
            None
        );

        let completed = builder
            .update(
                2_100_000_000,
                Decimal::new(11002, 4),
            )
            .expect("first bar should complete");

        assert_eq!(completed.open_time_ns, 1_000_000_000);
        assert_eq!(completed.close_time_ns, 2_000_000_000);
        assert_eq!(completed.open, Decimal::new(11001, 4));
        assert_eq!(completed.high, Decimal::new(11003, 4));
        assert_eq!(completed.low, Decimal::new(11001, 4));
        assert_eq!(completed.close, Decimal::new(11003, 4));
        assert_eq!(completed.quotes, 2);
    }
}
pub struct MultiTimeframeBars {
    builders: Vec<(&'static str, BarBuilder)>,
}

impl MultiTimeframeBars {
    pub fn new() -> Self {
        Self {
            builders: vec![
                ("1s", BarBuilder::new(1_000_000_000)),
                ("1m", BarBuilder::new(60_000_000_000)),
                ("5m", BarBuilder::new(300_000_000_000)),
                ("15m", BarBuilder::new(900_000_000_000)),
                ("30m", BarBuilder::new(1_800_000_000_000)),
            ],
        }
    }

    pub fn update(
        &mut self,
        timestamp_ns: i64,
        price: Decimal,
    ) -> Vec<(&'static str, Bar)> {
        let mut completed = Vec::new();

        for (name, builder) in &mut self.builders {
            if let Some(bar) = builder.update(timestamp_ns, price) {
                completed.push((*name, bar));
            }
        }

        completed
    }

    pub fn finish(&mut self) -> Vec<(&'static str, Bar)> {
        let mut completed = Vec::new();

        for (name, builder) in &mut self.builders {
            if let Some(bar) = builder.finish() {
                completed.push((*name, bar));
            }
        }

        completed
    }
}

impl Default for MultiTimeframeBars {
    fn default() -> Self {
        Self::new()
    }
}
#[cfg(test)]
mod hierarchy_tests {
    use super::*;

    #[test]
    fn closes_each_timeframe_at_its_own_boundary() {
        let mut bars = MultiTimeframeBars::new();
        let price = Decimal::new(11001, 4);

        let first = bars.update(0, price);
        assert!(first.is_empty());

        let at_one_second =
            bars.update(1_000_000_000, price);

        assert_eq!(at_one_second.len(), 1);
        assert_eq!(at_one_second[0].0, "1s");

        let at_one_minute =
            bars.update(60_000_000_000, price);

        let names: Vec<_> = at_one_minute
            .iter()
            .map(|(name, _)| *name)
            .collect();

        assert!(names.contains(&"1s"));
        assert!(names.contains(&"1m"));
        assert!(!names.contains(&"5m"));

        let at_five_minutes =
            bars.update(300_000_000_000, price);

        let names: Vec<_> = at_five_minutes
            .iter()
            .map(|(name, _)| *name)
            .collect();

        assert!(names.contains(&"1s"));
        assert!(names.contains(&"1m"));
        assert!(names.contains(&"5m"));
        assert!(!names.contains(&"15m"));
    }
}
