pub mod check;

#[cfg(test)]
mod tests;

pub use check::{
    collect_staged_rs_changes, modularity_check, modularity_check_with_cache,
    ModularityCheckOptions, ModularityCheckReport, ModularityViolation, StagedFileChange,
};
