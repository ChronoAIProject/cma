//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) fn select(names: &str) -> Result<Vec<Query>> {
    let catalog = all();
    let mut selected = Vec::new();
    for name in names.split(',') {
        if selected.len() == 8 || selected.iter().any(|q: &Query| q.name == name) {
            return Err("index query selection exceeds bound or contains duplicates");
        }
        let query = catalog
            .iter()
            .find(|q| q.name == name)
            .ok_or("unknown index query name")?;
        selected.push(query.clone());
    }
    Ok(selected)
}

pub(in super::super) fn one(name: &str) -> Result<Query> {
    let mut queries = select(name)?;
    if queries.len() != 1 {
        return Err("index mutation requires exactly one named query");
    }
    let query = queries.remove(0);
    query.migration()?;
    Ok(query)
}
