use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use super::check::{modularity_check_with_cache, ModularityCheckOptions, StagedFileChange};

#[test]
fn detects_flat_module_comment_env_and_limit() {
    let opts = ModularityCheckOptions {
        staged: true,
        all: false,
        scopes: vec!["crates".to_string()],
        line_limit: 5,
        facade_limit: 3,
    };
    let all_rs = vec![
        "crates/a/src/flat.rs".to_string(),
        "crates/a/src/sub/mod.rs".to_string(),
        "crates/a/src/sub/child/mod.rs".to_string(),
        "crates/a/tests/integration.rs".to_string(),
    ];
    let changes = vec![
        StagedFileChange {
            status: "A".to_string(),
            old_path: all_rs[0].clone(),
            new_path: all_rs[0].clone(),
        },
        StagedFileChange {
            status: "A".to_string(),
            old_path: all_rs[1].clone(),
            new_path: all_rs[1].clone(),
        },
        StagedFileChange {
            status: "A".to_string(),
            old_path: all_rs[3].clone(),
            new_path: all_rs[3].clone(),
        },
    ];
    let mut cache = HashMap::new();
    cache.insert(
        all_rs[0].clone(),
        Arc::new("// comment\nfn f() { let _ = std::env::var(\"HS_X\"); }\n".to_string()),
    );
    cache.insert(all_rs[1].clone(), Arc::new("mod child;\nfn a() {}\nfn b() {}\nfn c() {}\n".to_string()));
    cache.insert(all_rs[3].clone(), Arc::new("#[test]\nfn ok() {}\n".to_string()));

    let rep = modularity_check_with_cache(Path::new("/tmp"), &opts, &all_rs, &changes, &cache);
    let kinds: Vec<&str> = rep.violations.iter().map(|v| v.kind.as_str()).collect();
    assert!(kinds.contains(&"flat_module"));
    assert!(kinds.contains(&"forbid_comments"));
    assert!(kinds.contains(&"forbid_env"));
    assert!(kinds.contains(&"bloated_facade"));
    assert!(!rep.violations.iter().any(|v| v.file.ends_with("integration.rs")));
}
