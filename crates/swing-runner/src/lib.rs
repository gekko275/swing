use anyhow::Result;
use rust_decimal::Decimal;
use serde::{Deserialize,Serialize};
use std::path::Path;
use swing_hypothesis::{NestedSetup,SetupConfig,TriggerRule};
use swing_metrics::{summarise,TradeSummary};
use swing_sim::{Broker,CostModel,Quote};
use swing_storage::{sha256_file,sha256_text,write_manifest,JsonlWriter,RunManifest};
use swing_structure::{BreakKind,BreakRule,Direction,StructureBreak};
#[derive(Debug,Clone,PartialEq,Eq,Serialize,Deserialize)] pub struct ReplayEvent{pub event_time_ns:i64,pub event:String}
pub struct ReplayResult{pub summary:TradeSummary,pub manifest:RunManifest}
pub fn run_reference_replay(dir:impl AsRef<Path>)->Result<ReplayResult>{
 let dir=dir.as_ref();std::fs::create_dir_all(dir)?;let data=dir.join("reference_quotes.csv");std::fs::write(&data,"timestamp,bid,ask\n8,10.0,10.1\n9,12.0,12.1\n")?;
 let manifest=RunManifest{run_id:"reference-v1".into(),git_commit:"unknown".into(),dataset_path:data.display().to_string(),dataset_sha256:sha256_file(&data)?,config_sha256:sha256_text("15m-1m-1s|t4|latency=1|slippage=.1"),engine_version:env!("CARGO_PKG_VERSION").into()};write_manifest(dir.join("manifest.json"),&manifest)?;let mut log=JsonlWriter::open(dir.join("events.jsonl"))?;
 let mut setup=NestedSetup::new(1,Direction::Bullish,0,SetupConfig{trigger_rule:TriggerRule::SecondBosRetest,max_age_ns:100});setup.set_context(1,Decimal::new(12,0),Decimal::new(8,0));setup.set_path_aligned(2);setup.start_path_pullback(3);
 let br=|kind,at|StructureBreak{kind,direction:Direction::Bullish,event_time_ns:at,reference_origin_time_ns:1,reference_confirmed_time_ns:2,reference_price:Decimal::new(10,0),break_price:Decimal::new(11,0),rule:BreakRule::CloseBeyond};setup.on_trigger_break(&br(BreakKind::Choch,4));setup.on_trigger_break(&br(BreakKind::Bos,5));setup.on_trigger_break(&br(BreakKind::Bos,6));let intent=setup.on_trigger_retest(7).expect("eligible");log.append(&ReplayEvent{event_time_ns:7,event:"entry_eligible".into()})?;
 let mut broker=Broker::new(CostModel{latency_ns:1,slippage:Decimal::new(1,1)});broker.submit(intent);broker.on_quote(&Quote{event_time_ns:8,bid:Decimal::new(10,0),ask:Decimal::new(101,1)});broker.on_quote(&Quote{event_time_ns:9,bid:Decimal::new(12,0),ask:Decimal::new(121,1)});log.append(&ReplayEvent{event_time_ns:9,event:"trade_closed".into()})?;Ok(ReplayResult{summary:summarise(broker.closed_trades()),manifest})}
#[cfg(test)] mod tests{use super::*;#[test]fn reference_replay_closes_trade(){let d=std::env::temp_dir().join("swing-reference-replay");let _=std::fs::remove_dir_all(&d);let r=run_reference_replay(&d).unwrap();assert_eq!(r.summary.trades,1);assert_eq!(r.summary.targets,1);assert!(r.summary.net_pnl>Decimal::ZERO);assert!(d.join("manifest.json").exists());assert!(d.join("events.jsonl").exists());let _=std::fs::remove_dir_all(d);}}
