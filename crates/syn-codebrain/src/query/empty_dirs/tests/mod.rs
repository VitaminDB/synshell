use super::{empty_dirs_check, EmptyDirsCheckOptions};

#[test]
fn reports_maximal_empty_dirs_and_ignores_non_empty() {
    let dir = std::env::temp_dir().join(format!("syn-codebrain-empty-dirs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("crates/a/src/dead/nested")).unwrap();
    std::fs::create_dir_all(dir.join("crates/a/src/live")).unwrap();
    std::fs::write(dir.join("crates/a/src/live/mod.rs"), "pub fn ok() {}\n").unwrap();
    std::fs::create_dir_all(dir.join("tests/ghost")).unwrap();
    std::fs::write(dir.join("tests/keep.sh"), "#!/bin/sh\n").unwrap();

    let rep = empty_dirs_check(&dir, &EmptyDirsCheckOptions::default()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!rep.passed);
    let keys: Vec<&str> = rep.violations.iter().map(|v| v.key.as_str()).collect();
    assert_eq!(keys, vec!["crates/a/src/dead", "tests/ghost"]);
}
