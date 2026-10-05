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
