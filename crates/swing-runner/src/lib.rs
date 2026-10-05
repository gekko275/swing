pub mod backtest;
pub mod faithful;
pub use backtest::{BacktestConfig, BacktestSummary, Hierarchy as LegacyHierarchy, run_backtest};
pub use faithful::{
    FaithfulConfig, FaithfulSummary, Hierarchy, Segmentation, run_faithful_backtest,
};
