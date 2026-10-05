use anyhow::{Context, Result};
use rust_decimal::Decimal;
use std::{env, str::FromStr};

fn main() -> Result<()> {
    let path = env::args()
        .nth(1)
        .context("usage: swing-cli <quotes.csv>")?;

    let mut reader = csv::Reader::from_path(&path)
        .with_context(|| format!("cannot open {path}"))?;

    let mut rows = 0_u64;
    let mut invalid = 0_u64;
    let mut crossed = 0_u64;
    let mut previous_ts: Option<i64> = None;
    let mut out_of_order = 0_u64;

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
        }

        if previous_ts.is_some_and(|previous| timestamp < previous) {
            out_of_order += 1;
        }

        previous_ts = Some(timestamp);
    }

    println!("SWING DATA VALIDATION");
    println!("=====================");
    println!("File:             {path}");
    println!("Rows:             {rows}");
    println!("Invalid rows:     {invalid}");
    println!("Crossed quotes:   {crossed}");
    println!("Out-of-order:     {out_of_order}");

    let usable =
        rows > 0 && invalid == 0 && crossed == 0 && out_of_order == 0;

    println!(
        "Result:           {}",
        if usable { "USABLE" } else { "REJECTED" }
    );

    Ok(())
}
