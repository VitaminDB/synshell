pub mod check;
pub mod scan;

#[cfg(test)]
mod tests;

pub use check::{
    unused_deps_check, UnusedDepViolation, UnusedDepsCheckOptions, UnusedDepsCheckReport,
};
