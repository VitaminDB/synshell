use super::{format_api_line, is_api_item};
use crate::parse::rust::parse_rust;
use crate::parse::{ItemKind, Visibility};

#[test]
fn extracts_pub_api_elements_only() {
    let src = r#"
pub mod sub;
mod hidden;
#[cfg(test)]
mod tests;

pub struct Foo {
    pub x: u32,
}

pub enum Bar {
    A,
    B,
}

pub type Alias = u64;
pub const MAX: usize = 42;
pub static GLOBAL: u32 = 1;

pub trait Runner: Send {
    type Output;
    fn run(&self, x: u32) -> Self::Output;
}

impl Foo {
    pub fn make(x: u32) -> Self { Self { x } }
    pub(crate) fn internal(&self) {}
    fn priv_fn(&self) {}
}

impl Default for Foo {
    fn default() -> Self { Self { x: 0 } }
}

macro_rules! priv_mac { () => {}; }

#[macro_export]
macro_rules! pub_mac { () => {}; }
"#;
    let items = parse_rust("crates/demo/src/lib.rs", "demo", "demo", src);
    let mut lines: Vec<String> = items
        .iter()
        .filter(|it| is_api_item(&it.file_path, it.kind, it.visibility, it.is_test, it.impl_trait.as_deref()))
        .map(|it| format_api_line(&it.qualified_name, it.kind, &it.signature))
        .collect();
    lines.sort();
    assert_eq!(
        lines,
        vec![
            "demo::Alias | pub type Alias = u64",
            "demo::Bar | pub enum Bar",
            "demo::Foo | pub struct Foo",
            "demo::Foo::make | pub fn make(x: u32) -> Self",
            "demo::GLOBAL | pub static GLOBAL: u32",
            "demo::MAX | pub const MAX: usize",
            "demo::Runner | pub trait Runner: Send { type Output; fn run(&self, x: u32) -> Self::Output }",
            "demo::pub_mac | #[macro_export] macro_rules! pub_mac",
            "demo::sub | pub mod sub",
        ]
    );
}

#[test]
fn filters_non_rust_and_build_rs() {
    assert!(!is_api_item("crates/a/cmodels/build.sh", ItemKind::Fn, Visibility::Pub, false, None));
    assert!(!is_api_item("crates/a/build.rs", ItemKind::Fn, Visibility::Pub, false, None));
    assert!(!is_api_item("crates/a/src/lib.rs", ItemKind::Method, Visibility::Pub, false, Some("Default")));
    assert!(is_api_item("crates/a/src/lib.rs", ItemKind::Fn, Visibility::Pub, false, None));
}
