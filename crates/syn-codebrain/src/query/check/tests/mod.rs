use super::baselines::{parse_dup_baseline, parse_kv_baseline, parse_set_baseline};

#[test]
fn parses_baseline_formats() {
    let set = parse_set_baseline("# comment\nalpha\n\nbeta\n");
    assert_eq!(set.len(), 2);
    assert!(set.contains("alpha"));
    assert!(set.contains("beta"));

    let kv = parse_kv_baseline("имя 25\nсравнение 17\nenv 0\n");
    assert_eq!(kv["имя"], 25);
    assert_eq!(kv["сравнение"], 17);
    assert_eq!(kv["env"], 0);

    assert_eq!(parse_dup_baseline("13034 1731\n"), Some((13034, 1731)));
}
