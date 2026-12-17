use super::normalize_code_tokens;

#[test]
fn comments_and_attrs_do_not_change_shape() {
    let a = "#[inline]\n/// doc\nfn f(x: u32) -> u32 { // tail\n x + 1 /* c */ }";
    let b = "fn g(y: u32) -> u32 { y + 2 }";
    assert_eq!(normalize_code_tokens(a).0, normalize_code_tokens(b).0);
}

#[test]
fn literals_and_lifetimes() {
    let (_, t) = normalize_code_tokens("fn f<'a>(s: &'a str) -> char { let _ = r#\"x{\"#; 'q' }");
    assert!(t.contains("STR") && t.contains("CHR"));
    assert!(!t.contains("'"));
}
