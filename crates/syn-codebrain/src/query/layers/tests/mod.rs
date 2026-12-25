use super::{analyze_layers, LayerDef, LayersConfig};
use crate::parse::cargo::CrateInfo;

fn cr(name: &str, deps: &[&str]) -> CrateInfo {
    CrateInfo {
        name: name.to_string(),
        rel_root: format!("crates/{name}"),
        workspace_deps: deps.iter().map(|d| (*d).to_string()).collect(),
    }
}

fn cfg(layers: &[(&str, &[&str])]) -> LayersConfig {
    LayersConfig {
        layers: layers
            .iter()
            .map(|(name, crates)| LayerDef {
                name: (*name).to_string(),
                title: String::new(),
                crates: crates.iter().map(|c| (*c).to_string()).collect(),
            })
            .collect(),
    }
}

#[test]
fn allows_same_and_lower_layer_deps() {
    let crates = vec![
        cr("core", &[]),
        cr("fmt", &["core"]),
        cr("ir", &["core", "fmt"]),
        cr("app", &["ir", "core"]),
    ];
    let layers = cfg(&[("formats", &["core", "fmt"]), ("ir", &["ir"]), ("app", &["app"])]);
    let res = analyze_layers(&crates, &layers);
    assert!(res.violations.is_empty());
    assert!(res.cycles.is_empty());
    assert!(res.unassigned.is_empty());
    assert!(res.unknown_crates.is_empty());
    assert!(res.duplicate_crates.is_empty());
}

#[test]
fn detects_upward_dependency_and_cycle() {
    let crates = vec![
        cr("a", &["b"]),
        cr("b", &["c"]),
        cr("c", &["a"]),
    ];
    let layers = cfg(&[("low", &["a"]), ("mid", &["b"]), ("high", &["c"])]);
    let res = analyze_layers(&crates, &layers);
    let keys: Vec<&str> = res.violations.iter().map(|v| v.key.as_str()).collect();
    assert_eq!(keys, vec!["a -> b", "b -> c"]);
    assert_eq!(res.cycles, vec![vec!["a", "b", "c", "a"]]);
}

#[test]
fn detects_unassigned_unknown_and_duplicate_crates() {
    let crates = vec![cr("a", &[]), cr("b", &[])];
    let layers = cfg(&[("low", &["a", "ghost"]), ("high", &["a"])]);
    let res = analyze_layers(&crates, &layers);
    assert_eq!(res.unassigned, vec!["b"]);
    assert_eq!(res.unknown_crates, vec!["ghost"]);
    assert_eq!(res.duplicate_crates, vec!["a"]);
}
