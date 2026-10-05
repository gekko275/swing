use anyhow::{Context, Result};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path, str::FromStr};
use swing_bars::{Bar, MultiTimeframeBars};
use swing_hypothesis::{NestedSetup, SetupConfig, TriggerRule};
use swing_metrics::{summarise, TradeSummary};
use swing_segmentation::FixedPivotDetector;
use swing_sim::{Broker, CostModel, Quote};
use swing_storage::{sha256_file, sha256_text, write_manifest, JsonlWriter, RunManifest};
use swing_structure::{BreakKind, BreakRule, Direction, StructureBreak, StructureEngine};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayEvent { pub event_time_ns:i64, pub event:String }
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureRecord { pub timeframe:String, pub event_time_ns:i64, pub kind:String, pub direction:String, pub reference_price:String, pub break_price:String }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventStudySummary { pub rows:u64, pub rejected:u64, pub bars:u64, pub pivots:u64, pub bos:u64, pub choch:u64 }
pub struct ReplayResult { pub summary:TradeSummary, pub manifest:RunManifest }

fn manifest(dataset:&Path, config:&str)->Result<RunManifest>{ Ok(RunManifest{run_id:format!("run-{}",sha256_text(&format!("{}:{config}",dataset.display()))[..12].to_string()),git_commit:"unknown".into(),dataset_path:dataset.display().to_string(),dataset_sha256:sha256_file(dataset)?,config_sha256:sha256_text(config),engine_version:env!("CARGO_PKG_VERSION").into()}) }

pub fn run_event_study(dataset:impl AsRef<Path>, output:impl AsRef<Path>)->Result<EventStudySummary>{
 let dataset=dataset.as_ref();let output=output.as_ref();std::fs::create_dir_all(output)?;
 let config="fixed-pivot:2:2|close-beyond|1s,1m,5m,15m,30m";let man=manifest(dataset,config)?;write_manifest(output.join("manifest.json"),&man)?;let mut log=JsonlWriter::open(output.join("structure.jsonl"))?;
 let mut reader=csv::Reader::from_path(dataset).with_context(||format!("cannot open {}",dataset.display()))?;let mut builders=MultiTimeframeBars::new();
 let mut detectors:HashMap<&'static str,FixedPivotDetector>=["1s","1m","5m","15m","30m"].into_iter().map(|x|(x,FixedPivotDetector::new(2,2))).collect();
 let mut engines:HashMap<&'static str,StructureEngine>=["1s","1m","5m","15m","30m"].into_iter().map(|x|(x,StructureEngine::new(BreakRule::CloseBeyond))).collect();
 let mut s=EventStudySummary{rows:0,rejected:0,bars:0,pivots:0,bos:0,choch:0};let mut previous=None;
 for row in reader.records(){let row=row?;s.rows+=1;let ts=row.get(0).and_then(|x|x.parse::<i64>().ok());let bid=row.get(1).and_then(|x|Decimal::from_str(x).ok());let ask=row.get(2).and_then(|x|Decimal::from_str(x).ok());let(Some(ts),Some(bid),Some(ask))=(ts,bid,ask)else{s.rejected+=1;continue};if bid<=Decimal::ZERO||ask<bid||previous.is_some_and(|p|ts<p){s.rejected+=1;continue}previous=Some(ts);let mid=(bid+ask)/Decimal::TWO;for(name,bar)in builders.update(ts,mid){process(name,bar,&mut detectors,&mut engines,&mut log,&mut s)?;}}
 for(name,bar)in builders.finish(){process(name,bar,&mut detectors,&mut engines,&mut log,&mut s)?;}Ok(s)
}
fn process(name:&'static str,bar:Bar,detectors:&mut HashMap<&'static str,FixedPivotDetector>,engines:&mut HashMap<&'static str,StructureEngine>,log:&mut JsonlWriter,s:&mut EventStudySummary)->Result<()>{s.bars+=1;let pivots=detectors.get_mut(name).expect("detector").update(bar.clone());s.pivots+=pivots.len()as u64;let engine=engines.get_mut(name).expect("engine");for p in pivots{engine.ingest_pivot(p)}for e in engine.update_bar(&bar){match e.kind{BreakKind::Bos=>s.bos+=1,BreakKind::Choch=>s.choch+=1}log.append(&StructureRecord{timeframe:name.into(),event_time_ns:e.event_time_ns,kind:format!("{:?}",e.kind),direction:format!("{:?}",e.direction),reference_price:e.reference_price.to_string(),break_price:e.break_price.to_string()})?;}Ok(())}

pub fn run_reference_replay(dir:impl AsRef<Path>)->Result<ReplayResult>{let dir=dir.as_ref();std::fs::create_dir_all(dir)?;let data=dir.join("reference_quotes.csv");std::fs::write(&data,"timestamp,bid,ask\n8,10.0,10.1\n9,12.0,12.1\n")?;let man=manifest(&data,"reference")?;write_manifest(dir.join("manifest.json"),&man)?;let mut setup=NestedSetup::new(1,Direction::Bullish,0,SetupConfig{trigger_rule:TriggerRule::SecondBosRetest,max_age_ns:100});setup.set_context(1,Decimal::new(12,0),Decimal::new(8,0));setup.set_path_aligned(2);setup.start_path_pullback(3);let br=|kind,at|StructureBreak{kind,direction:Direction::Bullish,event_time_ns:at,reference_origin_time_ns:1,reference_confirmed_time_ns:2,reference_price:Decimal::new(10,0),break_price:Decimal::new(11,0),rule:BreakRule::CloseBeyond};setup.on_trigger_break(&br(BreakKind::Choch,4));setup.on_trigger_break(&br(BreakKind::Bos,5));setup.on_trigger_break(&br(BreakKind::Bos,6));let intent=setup.on_trigger_retest(7).expect("eligible");let mut broker=Broker::new(CostModel{latency_ns:1,slippage:Decimal::new(1,1)});broker.submit(intent);broker.on_quote(&Quote{event_time_ns:8,bid:Decimal::new(10,0),ask:Decimal::new(101,1)});broker.on_quote(&Quote{event_time_ns:9,bid:Decimal::new(12,0),ask:Decimal::new(121,1)});Ok(ReplayResult{summary:summarise(broker.closed_trades()),manifest:man})}

#[cfg(test)]mod tests{use super::*;#[test]fn real_csv_event_study_runs(){let d=std::env::temp_dir().join("swing-event-study");let _=std::fs::remove_dir_all(&d);std::fs::create_dir_all(&d).unwrap();let csv=d.join("quotes.csv");std::fs::write(&csv,"timestamp,bid,ask\n0,10,10.2\n1000000000,11,11.2\n2000000000,12,12.2\n3000000000,11,11.2\n4000000000,10,10.2\n5000000000,13,13.2\n").unwrap();let out=d.join("out");let s=run_event_study(&csv,&out).unwrap();assert_eq!(s.rows,6);assert!(s.bars>=6);assert!(out.join("manifest.json").exists());assert!(out.join("structure.jsonl").exists());let _=std::fs::remove_dir_all(d);}}
