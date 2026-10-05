use anyhow::{Context, Result};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
    str::FromStr,
};
use swing_bars::{Bar, MultiTimeframeBars};
use swing_hypothesis::EntryIntent;
use swing_metrics::{TradeSummary, summarise};
use swing_segmentation::{
    DirectionalChangeDetector, FixedPivotDetector, Pivot, PivotKind, ZigZagDetector,
};
use swing_sim::{Broker, CostModel, Quote, Trade};
use swing_storage::{JsonlWriter, RunManifest, sha256_file, sha256_text, write_manifest};
use swing_structure::{
    BreakKind, BreakRule, Direction, OrderBlock, StructureBreak, StructureEngine,
};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segmentation {
    Fixed,
    ZigZag,
    DirectionalChange,
}
impl Segmentation {
    pub fn id(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::ZigZag => "zigzag",
            Self::DirectionalChange => "directional-change",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FaithfulConfig {
    pub hierarchy: Hierarchy,
    pub segmentation: Segmentation,
    pub left_bars: usize,
    pub right_bars: usize,
    pub reversal_threshold: Decimal,
    pub latency_ns: i64,
    pub slippage: Decimal,
    pub max_setup_age_ns: i64,
}
impl Default for FaithfulConfig {
    fn default() -> Self {
        Self {
            hierarchy: Hierarchy::H2,
            segmentation: Segmentation::Fixed,
            left_bars: 2,
            right_bars: 2,
            reversal_threshold: Decimal::new(5, 5),
            latency_ns: 150_000_000,
            slippage: Decimal::ZERO,
            max_setup_age_ns: 14_400_000_000_000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditRecord {
    pub setup_id: u64,
    pub at_ns: i64,
    pub event: String,
    pub direction: String,
    pub stop: String,
    pub target: String,
    pub trigger_zone: Option<String>,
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
pub struct FaithfulSummary {
    pub variant: String,
    pub rows: u64,
    pub rejected: u64,
    pub path_choch: u64,
    pub context_ready: u64,
    pub opposite_context: u64,
    pub stop_ready: u64,
    pub destination_ready: u64,
    pub valid_geometry: u64,
    pub pullbacks: u64,
    pub choch: u64,
    pub second_bos: u64,
    pub retests: u64,
    pub intents: u64,
    pub summary: TradeSummary,
}

enum Segmenter {
    Fixed(FixedPivotDetector),
    ZigZag(ZigZagDetector),
    Dc(DirectionalChangeDetector),
}
impl Segmenter {
    fn new(cfg: &FaithfulConfig) -> Self {
        match cfg.segmentation {
            Segmentation::Fixed => {
                Self::Fixed(FixedPivotDetector::new(cfg.left_bars, cfg.right_bars))
            }
            Segmentation::ZigZag => Self::ZigZag(ZigZagDetector::new(cfg.reversal_threshold)),
            Segmentation::DirectionalChange => {
                Self::Dc(DirectionalChangeDetector::new(cfg.reversal_threshold))
            }
        }
    }
    fn update(&mut self, bar: &Bar) -> Vec<Pivot> {
        match self {
            Self::Fixed(x) => x.update(bar.clone()),
            Self::ZigZag(x) => x.update(bar),
            Self::Dc(x) => x.update(bar),
        }
    }
}

struct ScaleState {
    segmenter: Segmenter,
    engine: StructureEngine,
    high: Option<Pivot>,
    low: Option<Pivot>,
    direction: Direction,
    recent: VecDeque<Bar>,
    blocks: Vec<OrderBlock>,
    next_block_id: u64,
}
impl ScaleState {
    fn new(cfg: &FaithfulConfig) -> Self {
        Self {
            segmenter: Segmenter::new(cfg),
            engine: StructureEngine::new(BreakRule::CloseBeyond),
            high: None,
            low: None,
            direction: Direction::Neutral,
            recent: VecDeque::new(),
            blocks: Vec::new(),
            next_block_id: 1,
        }
    }
    fn update(&mut self, bar: &Bar) -> Vec<StructureBreak> {
        self.blocks.retain(|block| block.active());
        for block in &mut self.blocks {
            block.observe(bar);
        }
        self.blocks.retain(|block| block.active());
        if self.blocks.len() > 128 {
            let excess = self.blocks.len() - 128;
            self.blocks.drain(0..excess);
        }
        for pivot in self.segmenter.update(bar) {
            match pivot.kind {
                PivotKind::High => self.high = Some(pivot.clone()),
                PivotKind::Low => self.low = Some(pivot.clone()),
            }
            self.engine.ingest_pivot(pivot);
        }
        let events = self.engine.update_bar(bar);
        for event in &events {
            let origin = self
                .recent
                .iter()
                .rev()
                .find(|candidate| match event.direction {
                    Direction::Bullish => candidate.close < candidate.open,
                    Direction::Bearish => candidate.close > candidate.open,
                    Direction::Neutral => false,
                })
                .cloned();
            if let Some(origin) = origin {
                let block = OrderBlock::from_origin_candle(self.next_block_id, event, &origin);
                self.next_block_id += 1;
                self.blocks.push(block);
            }
        }
        self.direction = self.engine.direction();
        self.recent.push_back(bar.clone());
        while self.recent.len() > 200 {
            self.recent.pop_front();
        }
        events
    }
    fn destination(&self, direction: Direction, price: Decimal) -> Option<&OrderBlock> {
        self.blocks
            .iter()
            .filter(|b| b.active() && b.direction != direction)
            .filter(|b| match direction {
                Direction::Bullish => b.lower > price,
                Direction::Bearish => b.upper < price,
                Direction::Neutral => false,
            })
            .min_by_key(|b| match direction {
                Direction::Bullish => b.lower - price,
                Direction::Bearish => price - b.upper,
                Direction::Neutral => Decimal::MAX,
            })
    }
    fn latest_block(&self, direction: Direction, known_at: i64) -> Option<&OrderBlock> {
        self.blocks
            .iter()
            .rev()
            .find(|b| b.active() && b.direction == direction && b.known_at_ns == known_at)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TriggerStage {
    NeedCountertrend,
    NeedChoch,
    NeedBosOne,
    NeedBosTwo,
    NeedRetest,
    Submitted,
}
struct ActiveSetup {
    id: u64,
    direction: Direction,
    created_at: i64,
    stop: Decimal,
    target: Decimal,
    stage: TriggerStage,
    zone: Option<(Decimal, Decimal, i64)>,
}

pub fn run_faithful_backtest(
    dataset: impl AsRef<Path>,
    output: impl AsRef<Path>,
    cfg: FaithfulConfig,
) -> Result<FaithfulSummary> {
    let dataset = dataset.as_ref();
    let output = output.as_ref();
    std::fs::create_dir_all(output)?;
    let cfg_text = format!(
        "{}|{}|{}:{}|{}|{}|{}",
        cfg.hierarchy.id(),
        cfg.segmentation.id(),
        cfg.left_bars,
        cfg.right_bars,
        cfg.reversal_threshold,
        cfg.latency_ns,
        cfg.slippage
    );
    let manifest = RunManifest {
        run_id: format!("faithful-{}", &sha256_text(&cfg_text)[..12]),
        git_commit: "unknown".into(),
        dataset_path: dataset.display().to_string(),
        dataset_sha256: sha256_file(dataset)?,
        config_sha256: sha256_text(&cfg_text),
        engine_version: env!("CARGO_PKG_VERSION").into(),
    };
    write_manifest(output.join("manifest.json"), &manifest)?;
    let mut audit = JsonlWriter::open(output.join("setups.jsonl"))?;
    let mut trade_log = JsonlWriter::open(output.join("trades.jsonl"))?;
    let mut reader = csv::Reader::from_path(dataset)
        .with_context(|| format!("cannot open {}", dataset.display()))?;
    let mut builders = MultiTimeframeBars::new();
    let mut scales: HashMap<&'static str, ScaleState> = ["1s", "1m", "5m", "15m", "30m"]
        .into_iter()
        .map(|name| (name, ScaleState::new(&cfg)))
        .collect();
    let mut broker = Broker::new(CostModel {
        latency_ns: cfg.latency_ns,
        slippage: cfg.slippage,
    });
    let mut active: Vec<ActiveSetup> = Vec::new();
    let mut next_setup_id = 1_u64;
    let mut closed_written = 0_usize;
    let (
        mut rows,
        mut rejected,
        mut path_choch,
        mut context_ready,
        mut opposite_context,
        mut stop_ready,
        mut destination_ready,
        mut valid_geometry,
        mut pullbacks,
        mut choch,
        mut second_bos,
        mut retests,
        mut intents,
    ) = (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    let mut previous = None;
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
        for (name, bar) in builders.update(ts, mid) {
            let events = scales.get_mut(name).expect("scale").update(&bar);
            if name == "1m" {
                let context_name = cfg.hierarchy.context();
                let context_direction = scales.get(context_name).expect("context").direction;
                for event in &events {
                    if event.kind != BreakKind::Choch {
                        continue;
                    }
                    path_choch += 1;
                    if context_direction == Direction::Neutral {
                        continue;
                    }
                    context_ready += 1;
                    if event.direction == context_direction {
                        continue;
                    }
                    opposite_context += 1;

                    let context = scales.get(context_name).expect("context");

                    let stop = match context_direction {
                        Direction::Bullish => context.low.as_ref().map(|pivot| pivot.price),
                        Direction::Bearish => context.high.as_ref().map(|pivot| pivot.price),
                        Direction::Neutral => None,
                    };
                    let Some(stop) = stop else {
                        continue;
                    };
                    stop_ready += 1;

                    let target = scales
                        .get(context_name)
                        .expect("context")
                        .destination(context_direction, bar.close)
                        .map(|block| match context_direction {
                            Direction::Bullish => block.lower,
                            Direction::Bearish => block.upper,
                            Direction::Neutral => block.lower,
                        });
                    let Some(target) = target else {
                        continue;
                    };
                    destination_ready += 1;

                    let valid = match context_direction {
                        Direction::Bullish => stop < bar.close && target > bar.close,
                        Direction::Bearish => stop > bar.close && target < bar.close,
                        Direction::Neutral => false,
                    };
                    if !valid {
                        continue;
                    }
                    valid_geometry += 1;

                    let id = next_setup_id;
                    next_setup_id += 1;
                    active.push(ActiveSetup {
                        id,
                        direction: context_direction,
                        created_at: bar.close_time_ns,
                        stop,
                        target,
                        stage: TriggerStage::NeedCountertrend,
                        zone: None,
                    });
                    audit.append(&AuditRecord {
                        setup_id: id,
                        at_ns: bar.close_time_ns,
                        event: "path_pullback_confirmed".into(),
                        direction: format!("{:?}", context_direction),
                        stop: stop.to_string(),
                        target: target.to_string(),
                        trigger_zone: None,
                    })?;
                    pullbacks += 1;
                }
            }
            if name == "1s" {
                let trigger_direction = scales.get("1s").expect("trigger").direction;
                for setup in &mut active {
                    if bar.close_time_ns - setup.created_at > cfg.max_setup_age_ns
                        || match setup.direction {
                            Direction::Bullish => {
                                bar.close <= setup.stop || bar.close >= setup.target
                            }
                            Direction::Bearish => {
                                bar.close >= setup.stop || bar.close <= setup.target
                            }
                            Direction::Neutral => true,
                        }
                    {
                        setup.stage = TriggerStage::Submitted;
                        continue;
                    }
                    if setup.stage == TriggerStage::NeedCountertrend
                        && trigger_direction != Direction::Neutral
                        && trigger_direction != setup.direction
                    {
                        setup.stage = TriggerStage::NeedChoch;
                    }
                    for event in &events {
                        match setup.stage {
                            TriggerStage::NeedChoch
                                if event.kind == BreakKind::Choch
                                    && event.direction == setup.direction =>
                            {
                                setup.stage = TriggerStage::NeedBosOne;
                                choch += 1;
                                audit.append(&AuditRecord {
                                    setup_id: setup.id,
                                    at_ns: event.event_time_ns,
                                    event: "trigger_choch".into(),
                                    direction: format!("{:?}", setup.direction),
                                    stop: setup.stop.to_string(),
                                    target: setup.target.to_string(),
                                    trigger_zone: None,
                                })?;
                            }
                            TriggerStage::NeedBosOne
                                if event.kind == BreakKind::Bos
                                    && event.direction == setup.direction =>
                            {
                                setup.stage = TriggerStage::NeedBosTwo
                            }
                            TriggerStage::NeedBosTwo
                                if event.kind == BreakKind::Bos
                                    && event.direction == setup.direction =>
                            {
                                if let Some(block) = scales
                                    .get("1s")
                                    .expect("trigger")
                                    .latest_block(setup.direction, event.event_time_ns)
                                {
                                    setup.zone =
                                        Some((block.lower, block.upper, block.known_at_ns));
                                    setup.stage = TriggerStage::NeedRetest;
                                    second_bos += 1;
                                }
                            }
                            _ => {}
                        }
                    }
                    if setup.stage == TriggerStage::NeedRetest {
                        if let Some((lower, upper, known)) = setup.zone {
                            if bar.close_time_ns > known && bar.high >= lower && bar.low <= upper {
                                broker.submit(EntryIntent {
                                    setup_id: setup.id,
                                    direction: setup.direction,
                                    created_at_ns: bar.close_time_ns,
                                    stop: setup.stop,
                                    target: setup.target,
                                });
                                setup.stage = TriggerStage::Submitted;
                                intents += 1;
                                retests += 1;
                                audit.append(&AuditRecord {
                                    setup_id: setup.id,
                                    at_ns: bar.close_time_ns,
                                    event: "real_trigger_retest".into(),
                                    direction: format!("{:?}", setup.direction),
                                    stop: setup.stop.to_string(),
                                    target: setup.target.to_string(),
                                    trigger_zone: Some(format!("{}..{}", lower, upper)),
                                })?;
                            }
                        }
                    }
                }
                active.retain(|s| s.stage != TriggerStage::Submitted);
            }
        }
        broker.on_quote(&Quote {
            event_time_ns: ts,
            bid,
            ask,
        });
        while closed_written < broker.closed_trades().len() {
            let t = &broker.closed_trades()[closed_written];
            trade_log.append(&trade_record(t))?;
            closed_written += 1;
        }
    }
    Ok(FaithfulSummary {
        variant: format!("{}__{}", cfg.hierarchy.id(), cfg.segmentation.id()),
        rows,
        rejected,
        path_choch,
        context_ready,
        opposite_context,
        stop_ready,
        destination_ready,
        valid_geometry,
        pullbacks,
        choch,
        second_bos,
        retests,
        intents,
        summary: summarise(broker.closed_trades()),
    })
}
fn trade_record(t: &Trade) -> TradeRecord {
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
    fn faithful_pipeline_writes_artifacts() {
        let dir = std::env::temp_dir().join("swing-faithful");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let data = dir.join("q.csv");
        let mut text = String::from("timestamp,bid,ask\n");
        for i in 0_i64..1000_i64 {
            let p = 10000 + ((i % 40) - 20).abs();
            text.push_str(&format!(
                "{},{},{}\n",
                i * 1_000_000_000,
                Decimal::new(p, 4),
                Decimal::new(p + 2, 4)
            ));
        }
        std::fs::write(&data, text).unwrap();
        let out = dir.join("out");
        let s = run_faithful_backtest(
            &data,
            &out,
            FaithfulConfig {
                latency_ns: 0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(s.rows, 1000);
        assert!(out.join("manifest.json").exists());
        assert!(out.join("setups.jsonl").exists());
        assert!(out.join("trades.jsonl").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
