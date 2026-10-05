use rust_decimal::Decimal;
use swing_sim::{ExitReason, Trade};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeSummary {
    pub trades: usize,
    pub wins: usize,
    pub losses: usize,
    pub targets: usize,
    pub stops: usize,
    pub net_pnl: Decimal,
    pub gross_profit: Decimal,
    pub gross_loss: Decimal,
    pub max_drawdown: Decimal,
}

pub fn summarise(trades: &[Trade]) -> TradeSummary {
    let mut s = TradeSummary {
        trades: 0,
        wins: 0,
        losses: 0,
        targets: 0,
        stops: 0,
        net_pnl: Decimal::ZERO,
        gross_profit: Decimal::ZERO,
        gross_loss: Decimal::ZERO,
        max_drawdown: Decimal::ZERO,
    };
    let (mut equity, mut peak) = (Decimal::ZERO, Decimal::ZERO);
    for trade in trades {
        let Some(pnl) = trade.net_pnl() else { continue };
        s.trades += 1;
        s.net_pnl += pnl;
        if pnl > Decimal::ZERO {
            s.wins += 1;
            s.gross_profit += pnl;
        } else if pnl < Decimal::ZERO {
            s.losses += 1;
            s.gross_loss += -pnl;
        }
        match trade.exit_reason {
            Some(ExitReason::Target) => s.targets += 1,
            Some(ExitReason::Stop) => s.stops += 1,
            None => {}
        }
        equity += pnl;
        peak = peak.max(equity);
        s.max_drawdown = s.max_drawdown.max(peak - equity);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use swing_structure::Direction;
    fn trade(entry: i64, exit: i64, reason: ExitReason) -> Trade {
        Trade {
            setup_id: 1,
            direction: Direction::Bullish,
            signal_time_ns: 1,
            activation_time_ns: 1,
            entry_time_ns: 1,
            entry_price: Decimal::new(entry, 0),
            stop: Decimal::new(8, 0),
            target: Decimal::new(12, 0),
            exit_time_ns: Some(2),
            exit_price: Some(Decimal::new(exit, 0)),
            exit_reason: Some(reason),
        }
    }
    #[test]
    fn computes_summary() {
        let s = summarise(&[
            trade(10, 12, ExitReason::Target),
            trade(10, 7, ExitReason::Stop),
        ]);
        assert_eq!(s.trades, 2);
        assert_eq!(s.net_pnl, Decimal::new(-1, 0));
        assert_eq!(s.max_drawdown, Decimal::new(3, 0));
    }
}
