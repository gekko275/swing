# Swing

Swing is a research-only, event-driven Rust system for testing recursive multi-scale market-structure hypotheses.

## Current scope

This repository is a historical research and backtesting system.

It is not:

- a live trading bot;
- an execution gateway;
- a clone of a chart indicator;
- proof that the strategy has an edge.

## Research rule

The system must be capable of proving the remembered strategy wrong.

No structure, order block, timeframe hierarchy or trigger may be selected retrospectively because it looked clean after the outcome.

## Initial checks

- cargo fmt --all --check
- cargo check --workspace
- cargo test --workspace
- cargo clippy --workspace --all-targets -- -D warnings
