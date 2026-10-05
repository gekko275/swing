use anyhow::{Context, Result};
use rust_decimal::Decimal;
use std::{env, str::FromStr};
use swing_runner::{FaithfulConfig, Hierarchy, Segmentation, run_faithful_backtest};

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let command = args.next().context("usage: swing-cli backtest-v2 <csv> <out> <h1|h2|h3> <fixed|zigzag|dc> [threshold] [latency-ns] [slippage]")?;
    if command != "backtest-v2" {
        anyhow::bail!("unknown command: {command}");
    }
    let dataset = args.next().context("missing csv")?;
    let output = args.next().context("missing output")?;
    let hierarchy = match args.next().as_deref() {
        Some("h1") => Hierarchy::H1,
        Some("h3") => Hierarchy::H3,
        _ => Hierarchy::H2,
    };
    let segmentation = match args.next().as_deref() {
        Some("zigzag") => Segmentation::ZigZag,
        Some("dc") => Segmentation::DirectionalChange,
        _ => Segmentation::Fixed,
    };
    let threshold = args
        .next()
        .and_then(|x| Decimal::from_str(&x).ok())
        .unwrap_or(Decimal::new(5, 5));
    let latency = args
        .next()
        .and_then(|x| x.parse().ok())
        .unwrap_or(150_000_000);
    let slippage = args
        .next()
        .and_then(|x| Decimal::from_str(&x).ok())
        .unwrap_or(Decimal::ZERO);
    let result = run_faithful_backtest(
        dataset,
        output,
        FaithfulConfig {
            hierarchy,
            segmentation,
            reversal_threshold: threshold,
            latency_ns: latency,
            slippage,
            ..Default::default()
        },
    )?;
    println!("SWING FAITHFUL BACKTEST {}", result.variant);
    println!(
        "Rows {} Rejected {} PathCHoCH {} ContextReady {} OppositeContext {} StopReady {} DestinationReady {} ValidGeometry {} Pullbacks {} TriggerCHoCH {} SecondBOS {} Retests {} Intents {} Trades {} Wins {} Losses {} NetPnL {} MaxDD {}",
        result.rows,
        result.rejected,
        result.path_choch,
        result.context_ready,
        result.opposite_context,
        result.stop_ready,
        result.destination_ready,
        result.valid_geometry,
        result.pullbacks,
        result.choch,
        result.second_bos,
        result.retests,
        result.intents,
        result.summary.trades,
        result.summary.wins,
        result.summary.losses,
        result.summary.net_pnl,
        result.summary.max_drawdown
    );
    Ok(())
}
