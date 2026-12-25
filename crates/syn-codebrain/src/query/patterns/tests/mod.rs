use std::collections::HashMap;
use std::sync::Arc;

use super::check::pattern_check_with_cache;
use super::config::{strip_cfg_test_modules, CountMode, PatternRule, PatternsConfig};

#[test]
fn strips_cfg_test_module_preserving_line_numbers() {
    let src = "fn live() {}\n#[cfg(test)]\nmod tests {\n    fn is_gcc() {}\n}\nfn after() {}\n";
    let stripped = strip_cfg_test_modules(src);
    assert_eq!(stripped.lines().count(), src.lines().count());
    assert!(!stripped.contains("is_gcc"));
    assert!(stripped.contains("fn after()"));
}

#[test]
fn counts_matches_and_excludes_allowed_env_and_paths() {
    let cfg = PatternsConfig {
        scopes: vec!["crates".to_string()],
        exclude_tests: true,
        strip_cfg_test: true,
        count_mode: CountMode::Matches,
        rules: vec![
            PatternRule {
                name: "env".to_string(),
                title: "env".to_string(),
                patterns: vec![r#"\b(?:env|option_env)!\s*\(\s*"(?:HS|HEXSPIRE)_\w+""#.to_string()],
                exclude_matches: vec![r#""HEXSPIRE_(?:BUILD|COMMIT)""#.to_string()],
                scopes: vec![],
                exclude_paths: vec![],
                forbid_paths: vec![],
            },
            PatternRule {
                name: "name".to_string(),
                title: "name".to_string(),
                patterns: vec![r"\bfn is_gcc\w*|\bis_gcc\b".to_string()],
                exclude_matches: vec![],
                scopes: vec![],
                exclude_paths: vec!["crates/allowed/".to_string()],
                forbid_paths: vec![],
            },
        ],
    };
    let files = vec![
        "crates/a/src/lib.rs".to_string(),
        "crates/allowed/src/lib.rs".to_string(),
    ];
    let mut cache = HashMap::new();
    cache.insert(
        files[0].clone(),
        Arc::new(
            "fn a() { let _ = option_env!(\"HEXSPIRE_COMMIT\"); let _ = env!(\"HS_BAD\"); }\nfn is_gcc() {}\n#[cfg(test)]\nmod tests {\n    fn is_gcc_test() {}\n}\n"
                .to_string(),
        ),
    );
    cache.insert(files[1].clone(), Arc::new("fn is_gcc() {}\n".to_string()));

    let rep = pattern_check_with_cache("test.toml", false, &cfg, &files, &cache).unwrap();
    assert_eq!(rep.counts["env"], 1);
    assert_eq!(rep.counts["name"], 1);
}
