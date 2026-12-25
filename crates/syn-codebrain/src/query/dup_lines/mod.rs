pub mod detect;
pub mod lex;

#[cfg(test)]
mod tests;

pub use detect::{
    dup_lines_check, dup_lines_check_with_cache, CloneMatch, DupLinesCheckOptions,
    DupLinesCheckReport,
};
