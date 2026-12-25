use std::collections::BTreeSet;

use super::format::{emit_api_lines, is_api_item};
use crate::parse::rust::parse_rust;
use crate::parse::{ItemKind, Visibility};

fn snapshot_of(src: &str) -> Vec<String> {
    let items = parse_rust("crates/demo/src/lib.rs", "demo", "demo", src);
    let mut lines = BTreeSet::new();
    for it in &items {
        if is_api_item(&it.file_path, it.kind, it.visibility, it.is_test, it.impl_trait.as_deref()) {
            emit_api_lines(&it.qualified_name, &it.name, it.kind, &it.signature, &it.body, &mut lines);
        }
    }
    lines.into_iter().collect()
}

#[test]
fn extracts_pub_api_elements_fields_variants_and_reexports() {
    let src = r#"
pub mod sub;
mod hidden;
#[cfg(test)]
mod tests;

use hidden::Secret;
pub(crate) use hidden::Internal;
pub use sub::{Alpha, Beta as Gamma, inner::{self, Delta}, glob::*};

pub struct Foo {
    pub x: u32,
    pub(crate) mid: u16,
    priv_y: u8,
}

pub struct Pair(pub u32, u8);
pub struct Opaque(u64);

pub enum Bar {
    A,
    B(u32, &'static str),
    C { count: usize, flag: bool },
}

pub type Alias = u64;
pub const MAX: usize = 42;
pub static GLOBAL: u32 = 1;

pub trait Runner: Send {
    type Output;
    fn run(&self, x: u32) -> Self::Output;
}

impl Foo {
    pub fn make(x: u32) -> Self { Self { x, mid: 0, priv_y: 0 } }
    pub(crate) fn internal(&self) {}
    fn priv_fn(&self) {}
}

impl Default for Foo {
    fn default() -> Self { Self { x: 0, mid: 0, priv_y: 0 } }
}

macro_rules! priv_mac { () => {}; }

#[macro_export]
macro_rules! pub_mac { () => {}; }
"#;
    assert_eq!(
        snapshot_of(src),
        vec![
            "demo::* | pub use sub::glob::*",
            "demo::Alias | pub type Alias = u64",
            "demo::Alpha | pub use sub::Alpha",
            "demo::Bar | pub enum Bar",
            "demo::Bar::A | variant A",
            "demo::Bar::B | variant B(u32, &'static str)",
            "demo::Bar::C | variant C { count: usize, flag: bool }",
            "demo::Delta | pub use sub::inner::Delta",
            "demo::Foo | pub struct Foo",
            "demo::Foo.x | pub x: u32",
            "demo::Foo::make | pub fn make(x: u32) -> Self",
            "demo::GLOBAL | pub static GLOBAL: u32",
            "demo::Gamma | pub use sub::Beta as Gamma",
            "demo::MAX | pub const MAX: usize",
            "demo::Opaque | pub struct Opaque",
            "demo::Pair | pub struct Pair",
            "demo::Pair.0 | pub 0: u32",
            "demo::Runner | pub trait Runner: Send { type Output; fn run(&self, x: u32) -> Self::Output }",
            "demo::inner | pub use sub::inner",
            "demo::pub_mac | #[macro_export] macro_rules! pub_mac",
            "demo::sub | pub mod sub",
        ]
    );
}

#[test]
fn detects_field_type_change_and_variant_removal() {
    let base = snapshot_of("pub struct S { pub a: u32, b: u8 }\npub enum E { X, Y(i32) }\n");
    let field_changed = snapshot_of("pub struct S { pub a: u64, b: u8 }\npub enum E { X, Y(i32) }\n");
    let priv_changed = snapshot_of("pub struct S { pub a: u32, b: u16 }\npub enum E { X, Y(i32) }\n");
    let variant_removed = snapshot_of("pub struct S { pub a: u32, b: u8 }\npub enum E { X }\n");
    assert_eq!(base, priv_changed);
    assert_ne!(base, field_changed);
    assert_ne!(base, variant_removed);
}

#[test]
fn filters_non_rust_and_build_rs() {
    assert!(!is_api_item("crates/a/cmodels/build.sh", ItemKind::Fn, Visibility::Pub, false, None));
    assert!(!is_api_item("crates/a/build.rs", ItemKind::Fn, Visibility::Pub, false, None));
    assert!(!is_api_item("crates/a/src/lib.rs", ItemKind::Method, Visibility::Pub, false, Some("Default")));
    assert!(is_api_item("crates/a/src/lib.rs", ItemKind::Fn, Visibility::Pub, false, None));
}
