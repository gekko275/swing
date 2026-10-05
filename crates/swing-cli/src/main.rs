use anyhow::{Context, Result};
use rust_decimal::Decimal;
use std::{env, str::FromStr};
use swing_bars::BarBuilder;

fn main() -> Result<()> {
    let path = env::args()
        .nth(1)
        .context("usage: swing-cli <quotes.csv>")?;

    let mut reader = csv::Reader::from_path(&path)
        .with_context(|| format!("cannot open {path}"))?;

    let mut builder = BarBuilder::new(1_000_000_000);
    let mut bars = Vec::new();

    let mut rows = 0_u64;
    let mut invalid = 0_u64;
    let mut crossed = 0_u64;
    let mut out_of_order = 0_u64;
    let mut previous_ts: Option<i64> = None;

    for record in reader.records() {
        let record = record?;
        rows += 1;

        let timestamp = record
            .get(0)
            .and_then(|value| value.parse::<i64>().ok());

        let bid = record
            .get(1)
            .and_then(|value| Decimal::from_str(value).ok());

        let ask = record
            .get(2)
            .and_then(|value| Decimal::from_str(value).ok());

        let (Some(timestamp), Some(bid), Some(ask)) =
            (timestamp, bid, ask)
        else {
            invalid += 1;
            continue;
        };

        if bid <= Decimal::ZERO || ask <= Decimal::ZERO {
            invalid += 1;
            continue;
        }

        if bid > ask {
            crossed += 1;
            continue;
        }

        if previous_ts.is_some_and(|previous| timestamp < previous) {
            out_of_order += 1;
            continue;
        }

        previous_ts = Some(timestamp);

        let midpoint = (bid + ask) / Decimal::TWO;

        if let Some(completed) = builder.update(timestamp, midpoint) {
            bars.push(completed);
        }
    }

    if let Some(final_bar) = builder.finish() {
        bars.push(final_bar);
    }

    let usable =
        rows > 0 && invalid == 0 && crossed == 0 && out_of_order == 0;

    println!("SWING DATA VALIDATION");
    println!("=====================");
    println!("File:           {path}");
    println!("Rows:           {rows}");
    println!("Invalid:        {invalid}");
    println!("Crossed:        {crossed}");
    println!("Out-of-order:   {out_of_order}");
    println!("One-sec bars:   {}", bars.len());
    println!(
        "Result:         {}",
        if usable { "USABLE" } else { "REJECTED" }
    );

    if usable {
        println!();
        println!(
            "OPEN_NS             OPEN       HIGH       LOW        CLOSE      QUOTES"
        );

        for bar in bars {
            println!(
                "{:<20} {:<10} {:<10} {:<10} {:<10} {}",
                bar.open_time_ns,
                bar.open,
                bar.high,
                bar.low,
                bar.close,
                bar.quotes
            );
        }
    }

    Ok(())
}