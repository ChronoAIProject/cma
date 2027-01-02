//! Finality rules for the Account residue and record steps.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("residue_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures account_residue_any_rule(observed@, found)))]
pub fn observed_any(observed: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall|i: int| 0 <= i < index ==> !#[trigger] observed@[i],
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        if observed[index] {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(clear =>
    ensures account_residue_census_rule(records@, objects, homes, keys, key_observed, clear),
))]
pub fn every_census_count_is_clear(
    records: &[u64],
    objects: u64,
    homes: usize,
    keys: u64,
    key_observed: bool,
) -> bool {
    if objects != 0 || homes != 0 || keys != 0 || !key_observed {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= records.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] records@[i] == 0,
        decreases records.len() - index,
    ))]
    while index < records.len() {
        if records[index] != 0 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures account_namespace_absence_rule(enabled, present, allowed),
))]
pub fn namespace_absence_allowed(enabled: Option<bool>, present: bool) -> bool {
    enabled == Some(false) && !present
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NamespaceAbsence<'a> {
    pub collection: &'a str,
    pub absent: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(skip =>
    ensures account_skip_namespace_rule(collection, observed@, managed, present, skip),
))]
pub fn skips_namespace(
    collection: &str,
    observed: &[NamespaceAbsence<'_>],
    managed: bool,
    present: bool,
) -> bool {
    if managed && !present {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(), !(managed && !present),
            forall|i: int| 0 <= i < index ==> !namespace_matches(collection, &#[trigger] observed@[i]),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let row = &observed[index];
        if row.collection == collection && row.absent {
            #[cfg(verus_keep_ghost)]
            proof! { assert(namespace_matches(collection, &observed@[index as int])); }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(changed =>
    ensures account_record_scope_change_rule(inventory_equal, old_homes, homes, old_mints, mints, changed),
))]
pub fn record_scope_changed(
    inventory_equal: bool,
    old_homes: usize,
    homes: usize,
    old_mints: usize,
    mints: usize,
) -> bool {
    !inventory_equal || old_homes != homes || old_mints != mints
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordPreflight {
    Wait,
    SaveScope,
    Read,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures account_records_preflight_rule(released, native, scope_changed, action),
))]
pub fn record_preflight(
    released: bool,
    native: Option<usize>,
    scope_changed: bool,
) -> RecordPreflight {
    if !released || native != Some(0) {
        RecordPreflight::Wait
    } else if scope_changed {
        RecordPreflight::SaveScope
    } else {
        RecordPreflight::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordBatch {
    Wait,
    Continue,
    Complete,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures account_records_batch_rule(waiting, more, action),
))]
pub fn record_batch(waiting: bool, more: bool) -> RecordBatch {
    if waiting {
        RecordBatch::Wait
    } else if more {
        RecordBatch::Continue
    } else {
        RecordBatch::Complete
    }
}
