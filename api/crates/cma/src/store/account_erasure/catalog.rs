//! Account erasure policy for every collection in the service authority.
pub(crate) use super::inventory_set::InventorySet;

pub(crate) use super::selector_rules::{Erasure, KeyRule, ReferenceRule};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rule {
    pub erasure: Erasure,
    pub indexed: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub collection: &'static str,
    pub rules: &'static [Rule],
}

#[path = "catalog_entries.rs"]
mod entries;
pub(crate) use entries::ERASURE;

pub(crate) fn validate_catalog() -> Result<(), &'static str> {
    use std::collections::BTreeSet;
    let expected: BTreeSet<_> = super::super::isolation::COLLECTIONS
        .iter()
        .chain(super::super::isolation::replicas::COLLECTIONS)
        .copied()
        .collect();
    let actual: BTreeSet<_> = ERASURE.iter().map(|entry| entry.collection).collect();
    if actual != expected || actual.len() != ERASURE.len() {
        return Err("account erasure catalog differs from collection authority");
    }
    if ERASURE.iter().any(|entry| entry.rules.is_empty()) {
        return Err("account erasure catalog contains an unclassified collection");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn catalog_covers_every_isolation_collection() {
        assert_eq!(super::validate_catalog(), Ok(()));
    }
}
