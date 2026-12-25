pub mod check;
pub mod config;

#[cfg(test)]
mod tests;

pub use check::{
    pattern_check, pattern_check_with_cache, PatternCheckOptions, PatternCheckReport,
    PatternMatchHit,
};
pub use config::{CountMode, PatternRule, PatternsConfig};
