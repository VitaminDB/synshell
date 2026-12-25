pub mod check;

#[cfg(test)]
mod tests;

pub use check::{
    deps_check, deps_check_with_cache, DepsCheckOptions, DepsCheckReport, DepsViolation,
};
