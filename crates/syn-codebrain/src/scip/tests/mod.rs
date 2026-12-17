use super::{is_type_symbol, symbol_crate, symbol_name};

#[test]
fn names_from_symbols() {
    let f = "rust-analyzer cargo se-object 0.1.0 format/omf/record/records().";
    assert_eq!(symbol_name(f), "records");
    assert_eq!(symbol_crate(f), Some("se-object"));
    let m = "rust-analyzer cargo se-toolchain 0.1.0 compile/borland/impl#[Borland][Compiler]name().";
    assert_eq!(symbol_name(m), "name");
    let t = "rust-analyzer cargo se-toolchain 0.1.0 compile/Compiler#";
    assert_eq!(symbol_name(t), "Compiler");
    assert!(is_type_symbol(t));
}
