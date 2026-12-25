use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::query::check::snapshot::RepoSnapshot;

pub fn parse_set_baseline(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

pub fn parse_kv_baseline(text: &str) -> BTreeMap<String, usize> {
    let mut map = BTreeMap::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let mut parts = t.split_whitespace();
        if let (Some(k), Some(v)) = (parts.next(), parts.next()) {
            if let Ok(n) = v.parse::<usize>() {
                map.insert(k.to_string(), n);
            }
        }
    }
    map
}

pub fn parse_dup_baseline(text: &str) -> Option<(usize, usize)> {
    let line = text.lines().find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))?;
    let mut parts = line.split_whitespace();
    let lines = parts.next()?.parse::<usize>().ok()?;
    let clones = parts.next()?.parse::<usize>().ok()?;
    Some((lines, clones))
}

pub struct SetDiff {
    pub base_count: usize,
    pub raised: Vec<String>,
    pub added: Vec<String>,
    pub fixed: Vec<String>,
}

pub fn check_set_baseline(
    repo_root: &Path,
    snap: &RepoSnapshot,
    rel_base: &str,
    current: &BTreeSet<String>,
) -> Result<SetDiff, String> {
    let Some(base_txt) = snap.read_text(repo_root, rel_base) else {
        return Err(format!("нет файла базы `{rel_base}`"));
    };
    let base = parse_set_baseline(&base_txt);
    let mut raised = Vec::new();
    if let Some(head_txt) = snap.read_head_text(repo_root, rel_base) {
        let head = parse_set_baseline(&head_txt);
        for k in base.difference(&head) {
            raised.push(k.clone());
        }
    }
    let added: Vec<String> = current.difference(&base).cloned().collect();
    let fixed: Vec<String> = base.difference(current).cloned().collect();
    Ok(SetDiff { base_count: base.len(), raised, added, fixed })
}

pub struct KvDiff {
    pub raised: Vec<(String, usize, usize)>,
    pub increased: Vec<(String, usize, usize)>,
    pub decreased: Vec<(String, usize, usize)>,
    pub base_map: BTreeMap<String, usize>,
}

pub fn check_kv_baseline(
    repo_root: &Path,
    snap: &RepoSnapshot,
    rel_base: &str,
    keys: &[String],
    current: &BTreeMap<String, usize>,
) -> Result<KvDiff, String> {
    let Some(base_txt) = snap.read_text(repo_root, rel_base) else {
        return Err(format!("нет файла базы `{rel_base}`"));
    };
    let base = parse_kv_baseline(&base_txt);
    let head = snap.read_head_text(repo_root, rel_base).map(|t| parse_kv_baseline(&t));

    let mut raised = Vec::new();
    let mut increased = Vec::new();
    let mut decreased = Vec::new();

    for k in keys {
        let cur_v = *current.get(k).unwrap_or(&0);
        let Some(&base_v) = base.get(k) else {
            return Err(format!("в базе `{rel_base}` нет ключа `{k}`"));
        };
        if let Some(hmap) = &head {
            if let Some(&hv) = hmap.get(k) {
                if base_v > hv {
                    raised.push((k.clone(), hv, base_v));
                }
            }
        }
        if cur_v > base_v {
            increased.push((k.clone(), base_v, cur_v));
        } else if cur_v < base_v {
            decreased.push((k.clone(), base_v, cur_v));
        }
    }
    Ok(KvDiff { raised, increased, decreased, base_map: base })
}
