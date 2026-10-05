use anyhow::{Context, Result};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path, str::FromStr};
use swing_bars::{Bar, MultiTimeframeBars};
use swing_hypothesis::{NestedSetup, SetupConfig, SetupState, TriggerRule};
use swing_metrics::{TradeSummary, summarise};
use swing_segmentation::{FixedPivotDetector, Pivot, PivotKind};
use swing_sim::{Broker, CostModel, Quote, Trade};
use swing_storage::{JsonlWriter, RunManifest, sha256_file, sha256_text, write_manifest};
use swing_structure::{BreakRule, Direction, StructureBreak, StructureEngine};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hierarchy {
    H1,
    H2,
    H3,
}
impl Hierarchy {
    pub fn context(self) -> &'static str {
        match self {
            Self::H1 => "5m",
            Self::H2 => "15m",
            Self::H3 => "30m",
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::H1 => "H1_5m_1m_1s",
            Self::H2 => "H2_15m_1m_1s",
            Self::H3 => "H3_30m_1m_1s",
        }
    }
}
#[derive(Debug, Clone)]
pub struct BacktestConfig {
    pub hierarchy: Hierarchy,
    pub trigger_rule: TriggerRule,
    pub left_bars: usize,
    pub right_bars: usize,
    pub latency_ns: i64,
    pub slippage: Decimal,
    pub max_setup_age_ns: i64,
}
impl Default for BacktestConfig {
    fn default() -> Self {
        Self {
            hierarchy: Hierarchy::H2,
            trigger_rule: TriggerRule::SecondBosRetest,
            left_bars: 2,
            right_bars: 2,
            latency_ns: 150_000_000,
            slippage: Decimal::ZERO,
            max_setup_age_ns: 14_400_000_000_000,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupRecord {
    pub setup_id: u64,
    pub at_ns: i64,
    pub event: String,
    pub state: String,
    pub direction: String,
    pub stop: String,
    pub target: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeRecord {
    pub setup_id: u64,
    pub direction: String,
    pub entry_time_ns: i64,
    pub entry_price: String,
    pub exit_time_ns: i64,
    pub exit_price: String,
    pub exit_reason: String,
    pub net_pnl: String,
}
#[derive(Debug, Clone)]
pub struct BacktestSummary {
    pub variant: String,
    pub rows: u64,
    pub rejected: u64,
    pub setups: u64,
    pub intents: u64,
    pub summary: TradeSummary,
}

struct ScaleState {
    detector: FixedPivotDetector,
    engine: StructureEngine,
    high: Option<Pivot>,
    low: Option<Pivot>,
    direction: Direction,
}
impl ScaleState {
    fn new(l: usize, r: usize) -> Self {
        Self {
            detector: FixedPivotDetector::new(l, r),
            engine: StructureEngine::new(BreakRule::CloseBeyond),
            high: None,
            low: None,
            direction: Direction::Neutral,
        }
    }
    fn update(&mut self, bar: &Bar) -> Vec<StructureBreak> {
        for p in self.detector.update(bar.clone()) {
            match p.kind {
                PivotKind::High => self.high = Some(p.clone()),
                PivotKind::Low => self.low = Some(p.clone()),
            }
            self.engine.ingest_pivot(p)
        }
        let e = self.engine.update_bar(bar);
        self.direction = self.engine.direction();
        e
    }
}

pub fn run_backtest(
    dataset: impl AsRef<Path>,
    output: impl AsRef<Path>,
    cfg: BacktestConfig,
) -> Result<BacktestSummary> {
    let dataset = dataset.as_ref();
    let output = output.as_ref();
    std::fs::create_dir_all(output)?;
    let cfg_text = format!(
        "{}|{:?}|{}:{}|{}|{}",
        cfg.hierarchy.id(),
        cfg.trigger_rule,
        cfg.left_bars,
        cfg.right_bars,
        cfg.latency_ns,
        cfg.slippage
    );
    let manifest = RunManifest {
        run_id: format!("bt-{}", &sha256_text(&cfg_text)[..12]),
        git_commit: "unknown".into(),
        dataset_path: dataset.display().to_string(),
        dataset_sha256: sha256_file(dataset)?,
        config_sha256: sha256_text(&cfg_text),
        engine_version: env!("CARGO_PKG_VERSION").into(),
    };
    write_manifest(output.join("manifest.json"), &manifest)?;
    let mut setup_log = JsonlWriter::open(output.join("setups.jsonl"))?;
    let mut trade_log = JsonlWriter::open(output.join("trades.jsonl"))?;
    let mut reader = csv::Reader::from_path(dataset)
        .with_context(|| format!("cannot open {}", dataset.display()))?;
    let mut bars = MultiTimeframeBars::new();
    let mut scales: HashMap<&'static str, ScaleState> = ["1s", "1m", "5m", "15m", "30m"]
        .into_iter()
        .map(|n| (n, ScaleState::new(cfg.left_bars, cfg.right_bars)))
        .collect();
    let mut broker = Broker::new(CostModel {
        latency_ns: cfg.latency_ns,
        slippage: cfg.slippage,
    });
    let (mut rows, mut rejected, mut setups, mut intents, mut setup_id) = (0, 0, 0, 0, 0);
    let mut previous = None;
    let mut active: Option<NestedSetup> = None;
    let mut closed_written = 0usize;
    for row in reader.records() {
        let row = row?;
        rows += 1;
        let ts = row.get(0).and_then(|x| x.parse::<i64>().ok());
        let bid = row.get(1).and_then(|x| Decimal::from_str(x).ok());
        let ask = row.get(2).and_then(|x| Decimal::from_str(x).ok());
        let (Some(ts), Some(bid), Some(ask)) = (ts, bid, ask) else {
            rejected += 1;
            continue;
        };
        if bid <= Decimal::ZERO || ask < bid || previous.is_some_and(|p| ts < p) {
            rejected += 1;
            continue;
        }
        previous = Some(ts);
        let mid = (bid + ask) / Decimal::TWO;
        for (name, bar) in bars.update(ts, mid) {
            let events = scales.get_mut(name).expect("scale").update(&bar);
            let context = cfg.hierarchy.context();
            if name == "1m" {
                let ctx = scales.get(context).expect("context");
                let path = scales.get("1m").expect("path");
                if active.is_none()
                    && ctx.direction != Direction::Neutral
                    && ctx.direction == path.direction
                {
                    let levels = match ctx.direction {
                        Direction::Bullish => path
                            .low
                            .as_ref()
                            .zip(ctx.high.as_ref())
                            .map(|(s, t)| (s.price, t.price)),
                        Direction::Bearish => path
                            .high
                            .as_ref()
                            .zip(ctx.low.as_ref())
                            .map(|(s, t)| (s.price, t.price)),
                        Direction::Neutral => None,
                    };
                    if let Some((stop, target)) = levels {
                        let valid = match ctx.direction {
                            Direction::Bullish => target > mid && stop < mid,
                            Direction::Bearish => target < mid && stop > mid,
                            Direction::Neutral => false,
                        };
                        if valid {
                            setup_id += 1;
                            let mut s = NestedSetup::new(
                                setup_id,
                                ctx.direction,
                                bar.close_time_ns,
                                SetupConfig {
                                    trigger_rule: cfg.trigger_rule,
                                    max_age_ns: cfg.max_setup_age_ns,
                                },
                            );
                            s.set_context(bar.close_time_ns, target, stop);
                            s.set_path_aligned(bar.close_time_ns);
                            s.start_path_pullback(bar.close_time_ns);
                            setup_log.append(&SetupRecord {
                                setup_id,
                                at_ns: bar.close_time_ns,
                                event: "created".into(),
                                state: format!("{:?}", s.state()),
                                direction: format!("{:?}", ctx.direction),
                                stop: stop.to_string(),
                                target: target.to_string(),
                            })?;
                            setups += 1;
                            active = Some(s);
                        }
                    }
                }
            }
            if name == "1s" {
                if let Some(s) = active.as_mut() {
                    s.observe_price(bar.close_time_ns, bar.close);
                    for e in events {
                        if let Some(intent) = s.on_trigger_break(&e) {
                            broker.submit(intent);
                            intents += 1;
                        }
                    }
                    if s.state() == SetupState::AwaitTriggerRetest {
                        if let Some(intent) = s.on_trigger_retest(bar.close_time_ns) {
                            broker.submit(intent);
                            intents += 1;
                        }
                    }
                    if matches!(
                        s.state(),
                        SetupState::Invalidated
                            | SetupState::Expired
                            | SetupState::DestinationReached
                    ) {
                        active = None;
                    }
                }
            }
        }
        broker.on_quote(&Quote {
            event_time_ns: ts,
            bid,
            ask,
        });
        while closed_written < broker.closed_trades().len() {
            let t = &broker.closed_trades()[closed_written];
            trade_log.append(&record(t))?;
            closed_written += 1;
            active = None;
        }
    }
    let summary = summarise(broker.closed_trades());
    Ok(BacktestSummary {
        variant: cfg.hierarchy.id().into(),
        rows,
        rejected,
        setups,
        intents,
        summary,
    })
}
fn record(t: &Trade) -> TradeRecord {
    TradeRecord {
        setup_id: t.setup_id,
        direction: format!("{:?}", t.direction),
        entry_time_ns: t.entry_time_ns,
        entry_price: t.entry_price.to_string(),
        exit_time_ns: t.exit_time_ns.unwrap_or_default(),
        exit_price: t.exit_price.unwrap_or_default().to_string(),
        exit_reason: format!("{:?}", t.exit_reason),
        net_pnl: t.net_pnl().unwrap_or_default().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn empty_but_valid_backtest_writes_artifacts() {
        let d = std::env::temp_dir().join("swing-backtest");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let data = d.join("q.csv");
        let mut text = String::from("timestamp,bid,ask\n");
        for i in 0_i64..40_i64 {
            text.push_str(&format!(
                "{},1.{:04},1.{:04}\n",
                i * 1_000_000_000,
                1000 + (i % 7) * 10,
                1002 + (i % 7) * 10
            ));
        }
        std::fs::write(&data, text).unwrap();
        let out = d.join("out");
        let s = run_backtest(
            &data,
            &out,
            BacktestConfig {
                latency_ns: 0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(s.rows, 40);
        assert!(out.join("manifest.json").exists());
        assert!(out.join("setups.jsonl").exists());
        assert!(out.join("trades.jsonl").exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
