use std::collections::HashMap;
use std::sync::Arc;

use super::check::{deps_check_with_cache, extract_external_deps, DepsCheckOptions};

#[test]
fn extracts_external_and_skips_path_and_workspace_deps() {
    let manifest = r#"
        [dependencies]
        se-core = { path = "../se-core" }
        serde = { workspace = true }
        regex = "1"
        [dependencies.foo-bar]
        version = "0.2"
        [dependencies.local-mod]
        path = "../local"
    "#;
    let deps = extract_external_deps(manifest);
    assert!(deps.contains("regex"));
    assert!(deps.contains("foo-bar"));
    assert!(!deps.contains("se-core"));
    assert!(!deps.contains("serde"));
    assert!(!deps.contains("local-mod"));
}

#[test]
fn flags_unlisted_external_crate() {
    let manifests = vec!["crates/a/Cargo.toml".to_string()];
    let mut cache = HashMap::new();
    cache.insert(
        manifests[0].clone(),
        Arc::new("[dependencies]\nregex = \"1\"\nforbidden = \"0.1\"\n".to_string()),
    );
    let rep = deps_check_with_cache(&DepsCheckOptions::default(), "# ok\nregex\n", &manifests, &cache);
    assert!(!rep.passed);
    assert_eq!(rep.violations.len(), 1);
    assert_eq!(rep.violations[0].dep, "forbidden");
}
