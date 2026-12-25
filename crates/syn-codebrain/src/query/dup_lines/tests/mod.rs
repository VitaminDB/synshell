use std::collections::HashMap;
use std::sync::Arc;

use super::detect::{dup_lines_check_with_cache, DupLinesCheckOptions};

#[test]
fn detects_duplicate_rust_blocks_and_ignores_comments() {
    let block = "fn compute(a: u32, b: u32) -> u32 {\n    let x = a.wrapping_add(b);\n    let y = x.wrapping_mul(3);\n    let z = y ^ 0x55aa;\n    if z > 100 {\n        z.wrapping_sub(17)\n    } else {\n        z.wrapping_add(42)\n    }\n}\n";
    let mut cache = HashMap::new();
    let files = vec!["crates/a/src/lib.rs".to_string(), "crates/b/src/lib.rs".to_string()];
    cache.insert(files[0].clone(), Arc::new(format!("{block}\n")));
    cache.insert(files[1].clone(), Arc::new(format!("// ignored comment\n{block}\n")));

    let opts = DupLinesCheckOptions { min_lines: 5, min_tokens: 20, ..Default::default() };
    let rep = dup_lines_check_with_cache(&opts, &files, &cache);
    assert_eq!(rep.clones, 1);
    assert_eq!(rep.duplicated_lines, 10);
}
