use std::collections::HashSet;

use super::check::{parse_crate_manifest, unused_deps_check, UnusedDepsCheckOptions};
use super::scan::collect_used_crates;

#[test]
fn detects_root_paths_use_and_macros_and_ignores_strings_and_comments() {
    let src = r##"
        use serde::{Deserialize, Serialize};
        use ::anyhow::Result;
        use {foo_bar, baz_qux as bq};
        extern crate old_dep;
        fn demo() {
            let _ = "// fake_dep::x";
            let _ = r#"raw_dep::y"#;
            let _ = crate::local_mod::run();
            let _ = regex::Regex::new("a");
            let _ = ::tracing::info!("ok");
            bitflags! { struct F: u32 { const A = 1; } }
        }
    "##;
    let mut used = HashSet::new();
    collect_used_crates(src, &mut used);
    for expected in ["serde", "anyhow", "foo_bar", "baz_qux", "old_dep", "regex", "tracing", "bitflags"] {
        assert!(used.contains(expected), "missing {expected}");
    }
    for ignored in ["fake_dep", "raw_dep", "local_mod", "crate"] {
        assert!(!used.contains(ignored), "unexpected {ignored}");
    }
}

#[test]
fn parses_manifest_sections_and_feature_forwarding() {
    let toml_text = r#"
        [package]
        name = "demo"
        version = "0.1.0"

        [features]
        extra = ["forwarded/feat", "dep:opt-unused"]

        [dependencies]
        used-dep = "1"
        forwarded = { version = "1", optional = true }
        opt-unused = { version = "1", optional = true }

        [build-dependencies]
        cc = "1"
    "#;
    let parsed = parse_crate_manifest(toml_text).unwrap();
    let f = parsed.deps.iter().find(|d| d.key == "forwarded").unwrap();
    assert!(f.forwarded_feature);
    let o = parsed.deps.iter().find(|d| d.key == "opt-unused").unwrap();
    assert!(!o.forwarded_feature);
    assert!(o.optional);
    assert!(parsed.deps.iter().any(|d| d.section == "build-dependencies" && d.key == "cc"));
}

#[test]
fn checks_temp_workspace_for_used_and_unused_deps() {
    let dir = std::env::temp_dir().join(format!("syn-codebrain-unused-deps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("crates/alpha/src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/alpha/Cargo.toml"),
        "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\n\n[dependencies]\nused-a = \"1\"\nunused-b = \"1\"\n\n[build-dependencies]\ncc = \"1\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/alpha/src/lib.rs"),
        "pub fn f() { let _ = used_a::x(); }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/alpha/build.rs"),
        "fn main() { cc::Build::new(); }\n",
    )
    .unwrap();

    let rep = unused_deps_check(&dir, &UnusedDepsCheckOptions::default()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!rep.passed);
    let keys: Vec<&str> = rep.violations.iter().map(|v| v.key.as_str()).collect();
    assert_eq!(keys, vec!["alpha:dependencies:unused-b"]);
}

#[test]
fn resolves_custom_lib_name_for_path_and_workspace_deps() {
    let dir = std::env::temp_dir().join(format!("syn-codebrain-custom-lib-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("crates/my-hash/src")).unwrap();
    std::fs::create_dir_all(dir.join("crates/consumer/src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/my-hash/Cargo.toml"),
        "[package]\nname = \"my-hash\"\nversion = \"0.1.0\"\n\n[lib]\nname = \"myhash\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("crates/my-hash/src/lib.rs"), "pub fn hash() {}\n").unwrap();
    std::fs::write(
        dir.join("crates/consumer/Cargo.toml"),
        "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\n\n[dependencies]\nmy-hash = { path = \"../my-hash\" }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/consumer/src/lib.rs"),
        "pub fn run() { myhash::hash(); }\n",
    )
    .unwrap();

    let rep = unused_deps_check(&dir, &UnusedDepsCheckOptions::default()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(rep.passed, "unexpected violations: {:?}", rep.violations);
}
