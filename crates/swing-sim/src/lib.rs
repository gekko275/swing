use rust_decimal::Decimal;
use swing_hypothesis::EntryIntent;
use swing_structure::Direction;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub event_time_ns: i64,
    pub bid: Decimal,
    pub ask: Decimal,
}

impl Quote {
    pub fn valid(&self) -> bool {
        self.bid > Decimal::ZERO && self.ask >= self.bid
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CostModel {
    pub latency_ns: i64,
    pub slippage: Decimal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitReason {
    Stop,
    Target,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    pub setup_id: u64,
    pub direction: Direction,
    pub signal_time_ns: i64,
    pub activation_time_ns: i64,
    pub entry_time_ns: i64,
    pub entry_price: Decimal,
    pub stop: Decimal,
    pub target: Decimal,
    pub exit_time_ns: Option<i64>,
    pub exit_price: Option<Decimal>,
    pub exit_reason: Option<ExitReason>,
}

impl Trade {
    pub fn net_pnl(&self) -> Option<Decimal> {
        let exit = self.exit_price?;
        Some(match self.direction {
            Direction::Bullish => exit - self.entry_price,
            Direction::Bearish => self.entry_price - exit,
            Direction::Neutral => Decimal::ZERO,
        })
    }
}

pub struct Broker {
    costs: CostModel,
    pending: Vec<EntryIntent>,
    open: Vec<Trade>,
    closed: Vec<Trade>,
}

impl Broker {
    pub fn new(costs: CostModel) -> Self {
        assert!(costs.latency_ns >= 0);
        assert!(costs.slippage >= Decimal::ZERO);
        Self {
            costs,
            pending: Vec::new(),
            open: Vec::new(),
            closed: Vec::new(),
        }
    }

    pub fn submit(&mut self, intent: EntryIntent) {
        self.pending.push(intent);
    }
    pub fn open_trades(&self) -> &[Trade] {
        &self.open
    }
    pub fn closed_trades(&self) -> &[Trade] {
        &self.closed
    }

    pub fn on_quote(&mut self, quote: &Quote) {
        if !quote.valid() {
            return;
        }
        let mut index = 0;
        while index < self.pending.len() {
            let activation = self.pending[index].created_at_ns + self.costs.latency_ns;
            if quote.event_time_ns < activation {
                index += 1;
                continue;
            }
            let intent = self.pending.remove(index);
            let entry = match intent.direction {
                Direction::Bullish => quote.ask + self.costs.slippage,
                Direction::Bearish => quote.bid - self.costs.slippage,
                Direction::Neutral => continue,
            };
            self.open.push(Trade {
                setup_id: intent.setup_id,
                direction: intent.direction,
                signal_time_ns: intent.created_at_ns,
                activation_time_ns: activation,
                entry_time_ns: quote.event_time_ns,
                entry_price: entry,
                stop: intent.stop,
                target: intent.target,
                exit_time_ns: None,
                exit_price: None,
                exit_reason: None,
            });
        }

        let mut survivors = Vec::new();
        for mut trade in self.open.drain(..) {
            let outcome = match trade.direction {
                Direction::Bullish if quote.bid <= trade.stop => {
                    Some((quote.bid - self.costs.slippage, ExitReason::Stop))
                }
                Direction::Bullish if quote.bid >= trade.target => {
                    Some((quote.bid - self.costs.slippage, ExitReason::Target))
                }
                Direction::Bearish if quote.ask >= trade.stop => {
                    Some((quote.ask + self.costs.slippage, ExitReason::Stop))
                }
                Direction::Bearish if quote.ask <= trade.target => {
                    Some((quote.ask + self.costs.slippage, ExitReason::Target))
                }
                _ => None,
            };
            if let Some((price, reason)) = outcome {
                trade.exit_time_ns = Some(quote.event_time_ns);
                trade.exit_price = Some(price);
                trade.exit_reason = Some(reason);
                self.closed.push(trade);
            } else {
                survivors.push(trade);
            }
        }
        self.open = survivors;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent(direction: Direction, at: i64, stop: i64, target: i64) -> EntryIntent {
        EntryIntent {
            setup_id: 1,
            direction,
            created_at_ns: at,
            stop: Decimal::new(stop, 0),
            target: Decimal::new(target, 0),
        }
    }

    #[test]
    fn long_enters_at_ask_after_latency_and_exits_at_bid() {
        let mut broker = Broker::new(CostModel {
            latency_ns: 2,
            slippage: Decimal::new(1, 1),
        });
        broker.submit(intent(Direction::Bullish, 10, 8, 12));
        broker.on_quote(&Quote {
            event_time_ns: 11,
            bid: Decimal::new(10, 0),
            ask: Decimal::new(101, 1),
        });
        assert!(broker.open_trades().is_empty());
        broker.on_quote(&Quote {
            event_time_ns: 12,
            bid: Decimal::new(10, 0),
            ask: Decimal::new(101, 1),
        });
        assert_eq!(broker.open_trades()[0].entry_price, Decimal::new(102, 1));
        broker.on_quote(&Quote {
            event_time_ns: 13,
            bid: Decimal::new(12, 0),
            ask: Decimal::new(121, 1),
        });
        let trade = &broker.closed_trades()[0];
        assert_eq!(trade.exit_reason, Some(ExitReason::Target));
        assert_eq!(trade.exit_price, Some(Decimal::new(119, 1)));
    }

    #[test]
    fn short_enters_at_bid_and_stop_uses_ask() {
        let mut broker = Broker::new(CostModel {
            latency_ns: 0,
            slippage: Decimal::ZERO,
        });
        broker.submit(intent(Direction::Bearish, 1, 12, 8));
        broker.on_quote(&Quote {
            event_time_ns: 1,
            bid: Decimal::new(10, 0),
            ask: Decimal::new(101, 1),
        });
        broker.on_quote(&Quote {
            event_time_ns: 2,
            bid: Decimal::new(119, 1),
            ask: Decimal::new(12, 0),
        });
        assert_eq!(
            broker.closed_trades()[0].exit_reason,
            Some(ExitReason::Stop)
        );
    }

    #[test]
    fn crossed_quote_is_ignored() {
        let mut broker = Broker::new(CostModel {
            latency_ns: 0,
            slippage: Decimal::ZERO,
        });
        broker.submit(intent(Direction::Bullish, 1, 8, 12));
        broker.on_quote(&Quote {
            event_time_ns: 1,
            bid: Decimal::new(11, 0),
            ask: Decimal::new(10, 0),
        });
        assert!(broker.open_trades().is_empty());
    }
}
