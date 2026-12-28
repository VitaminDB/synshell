use std::collections::HashSet;

use super::check::{passport_check, PassportCheckOptions};
use super::parse::{parse_passport, RefKind};
use super::symbols::CrateSymbolIndex;

#[test]
fn parses_grouped_paths_and_dep_lines() {
    let md = r#"# se-demo

## Публичные входы
- `foo::{Bar, baz}` (`src/foo/mod.rs`) — описание.
- `Type::method()` — вызов.

## Зависимости
- Зависит от: `se-core`, `se-model` (плюс `libc`).
- От него зависят: `se-top` (и динамически `se-other`).

## Запрещено
- Использовать `OLD_ENV_VAR` и `deleted_fn`.
"#;
    let known: HashSet<String> = ["se-demo", "se-core", "se-model", "se-top", "se-other"]
        .into_iter()
        .map(String::from)
        .collect();
    let skip = HashSet::new();
    let p = parse_passport(md, &known, &skip);
    assert_eq!(p.depends_on.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), vec!["se-core", "se-model"]);
    assert_eq!(p.dependents.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>(), vec!["se-top"]);
    let syms: Vec<&str> = p.refs.iter().filter(|r| r.kind == RefKind::Symbol).map(|r| r.target.as_str()).collect();
    assert_eq!(syms, vec!["foo", "foo::Bar", "foo::baz", "Type::method"]);
    let paths: Vec<&str> = p.refs.iter().filter(|r| r.kind == RefKind::Path).map(|r| r.target.as_str()).collect();
    assert_eq!(paths, vec!["src/foo/mod.rs"]);
}

#[test]
fn detects_stale_symbol_and_dep_mismatch_in_workspace() {
    let dir = std::env::temp_dir().join(format!("syn-codebrain-passport-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("crates/se-a/src")).unwrap();
    std::fs::create_dir_all(dir.join("crates/se-b/src")).unwrap();
    std::fs::create_dir_all(dir.join("tests/api")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = [\"crates/*\"]\n").unwrap();
    std::fs::write(
        dir.join("tests/layers.toml"),
        "[[layer]]\nname = \"low\"\ncrates = [\"se-a\"]\n[[layer]]\nname = \"high\"\ncrates = [\"se-b\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/se-a/Cargo.toml"),
        "[package]\nname = \"se-a\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("crates/se-a/src/lib.rs"), "pub struct Live;\n").unwrap();
    std::fs::write(dir.join("tests/api/se-a.txt"), "se_a::Live | pub struct Live\n").unwrap();
    std::fs::write(
        dir.join("crates/se-a/CRATE.md"),
        "# se-a\n\n## Публичные входы\n- `Live`, `Ghost`\n\n## Зависимости\n- Зависит от: `se-b`.\n- От него зависят: `se-b`.\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/se-b/Cargo.toml"),
        "[package]\nname = \"se-b\"\nversion = \"0.1.0\"\n\n[dependencies]\nse-a = { path = \"../se-a\" }\n",
    )
    .unwrap();
    std::fs::write(dir.join("crates/se-b/src/lib.rs"), "pub fn run() {}\n").unwrap();
    std::fs::write(dir.join("tests/api/se-b.txt"), "se_b::run | pub fn run()\n").unwrap();
    std::fs::write(
        dir.join("crates/se-b/CRATE.md"),
        "# se-b\n\n## Публичные входы\n- `run`\n\n## Зависимости\n- Зависит от: `se-a`.\n- От него зависят: нет.\n",
    )
    .unwrap();

    let rep = passport_check(&dir, &PassportCheckOptions::default()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!rep.passed);
    let keys: Vec<&str> = rep.violations.iter().map(|v| v.key.as_str()).collect();
    assert_eq!(keys, vec!["se-a:dep_extra:se-b", "se-a:stale_symbol:Ghost"]);
}

#[test]
fn verifies_cross_crate_trait_impl_hints_and_reexported_submodules() {
    let dir = std::env::temp_dir().join(format!("syn-codebrain-passport-hint-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("crates/se-base/src/sub")).unwrap();
    std::fs::create_dir_all(dir.join("crates/se-ext/src")).unwrap();
    std::fs::create_dir_all(dir.join("tests/api")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[workspace]\nmembers = [\"crates/*\"]\n").unwrap();
    std::fs::write(
        dir.join("crates/se-base/Cargo.toml"),
        "[package]\nname = \"se-base\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("crates/se-base/src/lib.rs"), "pub mod sub;\n").unwrap();
    std::fs::write(dir.join("crates/se-base/src/sub/mod.rs"), "pub trait Hook {}\n").unwrap();
    std::fs::write(
        dir.join("tests/api/se-base.txt"),
        "se_base::sub | pub mod sub\nse_base::sub::inner::Hook | pub trait Hook\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/se-base/CRATE.md"),
        "# se-base\n\n## Публичные входы\n- `sub::Hook`\n\n## Трейты расширения и реализации\n- `sub::Hook` — реализации: `ExtHook` (`se-ext`), `MissingHook` (`se-ext`).\n\n## Зависимости\n- Зависит от: нет.\n- От него зависят: `se-ext`.\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/se-ext/Cargo.toml"),
        "[package]\nname = \"se-ext\"\nversion = \"0.1.0\"\n\n[dependencies]\nse-base = { path = \"../se-base\" }\n",
    )
    .unwrap();
    std::fs::write(dir.join("crates/se-ext/src/lib.rs"), "pub struct ExtHook;\n").unwrap();
    std::fs::write(dir.join("tests/api/se-ext.txt"), "se_ext::ExtHook | pub struct ExtHook\n").unwrap();
    std::fs::write(
        dir.join("crates/se-ext/CRATE.md"),
        "# se-ext\n\n## Публичные входы\n- `ExtHook`\n\n## Зависимости\n- Зависит от: `se-base`.\n- От него зависят: нет.\n",
    )
    .unwrap();

    let rep = passport_check(&dir, &PassportCheckOptions::default()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let keys: Vec<&str> = rep.violations.iter().map(|v| v.key.as_str()).collect();
    assert_eq!(keys, vec!["se-base:stale_symbol:MissingHook"]);
}

#[test]
fn a_name_without_a_path_is_known_only_from_a_public_declaration() {
    let src = r#"
#[cfg(test)]
pub fn only_in_tests(a: u8, b: [u8; 2]) -> u8 { a }
#[cfg(test)]
pub use helper::{one, two};
#[cfg(test)]
mod checks { pub fn inner() {} }
#[test]
fn a_case() {}
fn private_one() {}
pub(crate) fn crate_one() {}
pub const unsafe fn open_one() {}
pub trait Shape { fn area(&self) -> u32; }
trait Hidden { fn secret(&self); }
#[derive(Debug, Clone)]
pub enum Kind { #[serde(rename = "x")] First(Inner, Outer), #[cfg(test)] Fake, Second { size: u8 } }
pub struct Held { #[cfg(test)] pub probe: u8, pub kept: u8 }
pub use other::Shown;
impl Held { pub fn made() {} fn own() {} }
"#;
    let mut idx = CrateSymbolIndex::default();
    idx.index_rust_decls(src, "place");
    for name in ["open_one", "Shape", "area", "Kind", "First", "Second", "Held", "Shown", "made"] {
        assert!(idx.has_in_code(name), "{name}");
    }
    for name in ["only_in_tests", "one", "two", "checks", "inner", "a_case", "private_one", "crate_one", "Hidden", "secret", "Fake", "Inner", "Outer", "serde", "own"] {
        assert!(!idx.has_in_code(name), "{name}");
    }
    assert!(idx.has_in_code("place::private_one") && idx.has_in_code("Kind::Second") && idx.has_in_code("Held::own"));
    assert!(!idx.has_in_code("place::only_in_tests"));
}
