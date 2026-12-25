pub mod check;

#[cfg(test)]
mod tests;

pub use check::{
    empty_dirs_check, EmptyDirViolation, EmptyDirsCheckOptions, EmptyDirsCheckReport,
};
