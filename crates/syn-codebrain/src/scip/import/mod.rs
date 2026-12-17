use std::collections::HashSet;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;

use crate::parse::ItemKind;
use crate::scip::wire::documents;
use crate::scip::{is_type_symbol, symbol_crate, symbol_name, ScipReport};
use crate::store::scip::{ScipBatch, ScipRef};
use crate::store::{Store, StoredItem};

pub fn import_scip_file(store: &mut Store, path: &Path) -> Result<ScipReport> {
    let t = Instant::now();
    let data = std::fs::read(path)?;
    let docs = documents(&data);
    let crates: HashSet<String> = store.load_crates()?.into_iter().map(|c| c.name).collect();
    let mut batch = ScipBatch::default();
    for d in &docs {
        let items = store.items_by_file(&d.relative_path)?;
        let mut file_refs: Vec<ScipRef> = Vec::new();
        for o in &d.occurrences {
            if o.symbol.starts_with("local ") || !symbol_crate(&o.symbol).is_some_and(|c| crates.contains(c)) {
                continue;
            }
            if o.roles & 1 != 0 {
                let name = symbol_name(&o.symbol);
                let owner = innermost(&items, o.line, |it| it.name == name || it.kind == ItemKind::Impl);
                batch.symbols.push((o.symbol.clone(), owner.map(|it| it.id.clone()), d.relative_path.clone(), o.line));
            } else {
                let from = innermost(&items, o.line, |it| it.kind != ItemKind::Impl);
                file_refs.push(ScipRef {
                    symbol: o.symbol.clone(),
                    file_path: d.relative_path.clone(),
                    line: o.line,
                    from_item: from.map(|it| it.id.clone()),
                });
            }
        }
        for imp in items.iter().filter(|it| it.kind == ItemKind::Impl) {
            let Some(tr) = &imp.impl_trait else { continue };
            let header = file_refs
                .iter()
                .filter(|r| r.line >= imp.start_line && r.line <= imp.end_line && is_type_symbol(&r.symbol) && symbol_name(&r.symbol) == tr)
                .min_by_key(|r| r.line);
            if let Some(r) = header {
                batch.impls.push((imp.id.clone(), r.symbol.clone()));
            }
        }
        batch.refs.extend(file_refs);
    }
    let built_at = std::fs::metadata(path)?.modified().unwrap_or(SystemTime::now());
    let built_ns = built_at.duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as i64).unwrap_or(0);
    let rep = ScipReport {
        documents: docs.len(),
        symbols: batch.symbols.len(),
        refs: batch.refs.len(),
        impls: batch.impls.len(),
        build_secs: 0.0,
        import_secs: 0.0,
    };
    store.replace_scip(&batch, built_ns)?;
    Ok(ScipReport { import_secs: t.elapsed().as_secs_f32(), ..rep })
}

fn innermost(items: &[StoredItem], line: usize, ok: impl Fn(&StoredItem) -> bool) -> Option<&StoredItem> {
    items
        .iter()
        .filter(|it| it.start_line <= line && line <= it.end_line && ok(it))
        .min_by_key(|it| it.end_line - it.start_line)
}
