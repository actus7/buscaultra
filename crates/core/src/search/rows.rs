use super::{ResultId, Row, unpack};
use crate::index::{Index, filetime_to_unix_ms, read};

/// Monta as linhas de uma página de resultados.
pub fn rows(index: &Index, ids: &[ResultId]) -> Vec<Row> {
    let vols = index.volumes();
    let guards: Vec<_> = vols.iter().map(|v| read(v)).collect();
    ids.iter()
        .filter_map(|&id| {
            let (v, i) = unpack(id);
            guards.iter().find(|g| g.id == v).and_then(|g| {
                let e = g.get(i)?;
                let mut dir = g.full_path(e.parent)?;
                if dir.ends_with(':') || dir.is_empty() {
                    dir.push('\\');
                }
                Some(Row {
                    name: g.name(e).to_string(),
                    path: dir,
                    size: e.size,
                    modified: filetime_to_unix_ms(e.mtime),
                    created: filetime_to_unix_ms(e.ctime),
                    attrs: e.attrs,
                    is_dir: e.is_dir(),
                })
            })
        })
        .collect()
}
