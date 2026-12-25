use super::{ident_tokens, is_names_test_path, names_check, NamesCheckOptions};

#[test]
fn splits_camel_snake_and_digits_without_false_substrings() {
    assert_eq!(ident_tokens("Bc501Grid"), vec!["bc501", "grid"]);
    assert_eq!(ident_tokens("BorlandEHFunc"), vec!["borland", "eh", "func"]);
    assert_eq!(ident_tokens("MsvcCDialect"), vec!["msvc", "c", "dialect"]);
    assert_eq!(ident_tokens("setcc_cond"), vec!["setcc", "cond"]);
    assert_eq!(ident_tokens("utf16_col"), vec!["utf16", "col"]);
    assert_eq!(ident_tokens("microseconds"), vec!["microseconds"]);
    assert_eq!(ident_tokens("micro_add"), vec!["micro", "add"]);
}

#[test]
fn examples_are_not_excluded_as_tests() {
    assert!(is_names_test_path("crates/a/tests/foo.rs"));
    assert!(is_names_test_path("crates/a/src/foo/tests/mod.rs"));
    assert!(is_names_test_path("crates/a/src/tests.rs"));
    assert!(!is_names_test_path("crates/se-srccmp/examples/bc501_grid/mod.rs"));
}

#[test]
fn checks_paths_and_items_respecting_allow_paths_and_cfg_test() {
    let dir = std::env::temp_dir().join(format!("syn-codebrain-names-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("crates/core/src/passes")).unwrap();
    std::fs::create_dir_all(dir.join("crates/core/src/profiles")).unwrap();
    std::fs::create_dir_all(dir.join("crates/tool/examples/bc501_grid")).unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();

    std::fs::write(
        dir.join("tests/names.toml"),
        r#"
exclude_tests = true
scopes = ["crates"]

[[rule]]
name = "tools"
tokens = ["gcc", "bc501", "tcc"]
allow_paths = ["crates/core/src/profiles/"]
"#,
    )
    .unwrap();

    std::fs::write(
        dir.join("crates/core/src/passes/mod.rs"),
        r#"
pub fn gcc_layout() {}
pub fn setcc_cond() {}

#[cfg(test)]
mod tests {
    #[test]
    fn gcc_probe() {}
}
"#,
    )
    .unwrap();

    std::fs::write(
        dir.join("crates/core/src/profiles/mod.rs"),
        "pub fn gcc_profile() {}\n",
    )
    .unwrap();

    std::fs::write(
        dir.join("crates/tool/examples/bc501_grid/mod.rs"),
        "pub fn run() {}\n",
    )
    .unwrap();

    let rep = names_check(&dir, None, &NamesCheckOptions::default()).unwrap();
    let keys: Vec<&str> = rep.violations.iter().map(|v| v.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "tools:dir:crates/tool/examples/bc501_grid",
            "tools:fn:crates/core/src/passes/mod.rs:gcc_layout",
        ]
    );
    let _ = std::fs::remove_dir_all(&dir);
}
