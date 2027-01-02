//! Public names stay current without becoming part of immutable evidence.
use crate::{
    owner_labels::selection::owner_name_lookup_needed,
    pool::DB_DEADLINE,
    sandbox_metrics::{Owner, Result},
    unavailable,
};
use std::{collections::BTreeMap, future::Future};

// formal: core — Tokio and the directory port supply the same deadline and lookup. | owner_labels::selection::owner_name_lookup_needed | owner_labels::selection::public_name
pub async fn hydrate_report_owner_names<Guard, Lookup, Error>(
    owners: Vec<&mut Owner>,
    start_read: impl FnOnce() -> Result<Guard>,
    lookup: impl FnOnce(Vec<String>) -> Lookup,
) -> Result<()>
where
    Lookup: Future<Output = std::result::Result<BTreeMap<String, String>, Error>>,
{
    if !owner_name_lookup_needed(owners.len()) {
        return Ok(());
    }
    let _timer = start_read()?;
    let subjects = owners.iter().map(|owner| owner.subject.clone()).collect();
    let names = tokio::time::timeout(DB_DEADLINE, lookup(subjects))
        .await
        .map_err(|_| unavailable("report owner name lookup exceeded its deadline"))?
        .map_err(|_| unavailable("report owner names could not be loaded"))?;
    for owner in owners {
        let current = names.get(&owner.subject).map(String::as_str);
        owner.display_name =
            crate::sandbox_metrics::public_option_name(&owner.subject, current).map(str::to_owned);
    }
    Ok(())
}
