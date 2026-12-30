#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MajorityCollectionOptions<'a> {
    pub name: &'a str,
    pub majority_read: bool,
    pub majority_write: bool,
}

/// Projection — Use the exact supplied name and explicitly require majority reads and writes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures majority_collection_options_rule(name, result)))]
pub fn majority_collection_options(name: &str) -> MajorityCollectionOptions<'_> {
    MajorityCollectionOptions {
        name,
        majority_read: true,
        majority_write: true,
    }
}
