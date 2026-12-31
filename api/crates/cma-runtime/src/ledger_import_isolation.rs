//! Check migration output separation against retained paths and directory identities.

use crate::filesystem_rules::{PathPart, descriptor_identity_matches, path_components_equal};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_isolation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtectedRoot {
    Changed,
    Overlap,
    Separate,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineageStep {
    Root,
    Cycle,
    Descend,
}

// Rule — Match both device and inode of an observed ancestor.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures isolation_ancestor_rule(ancestors@, target, found),
))]
pub fn isolation_has_ancestor(ancestors: &[(u64, u64)], target: (u64, u64)) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= ancestors@.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] ancestors@[i] != target,
        decreases ancestors@.len() - index,
    ))]
    while index < ancestors.len() {
        let ancestor = ancestors[index];
        if descriptor_identity_matches(ancestor.0, ancestor.1, target.0, target.1) {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — Refuse a changed root before testing lexical and physical overlap.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures isolation_root_rule(destination@, protected@, expected, observed, ancestors@, result),
))]
pub fn isolation_protected_root(
    destination: &[PathPart<'_>],
    protected: &[PathPart<'_>],
    expected: (u64, u64),
    observed: (u64, u64),
    ancestors: &[(u64, u64)],
) -> ProtectedRoot {
    if !descriptor_identity_matches(expected.0, expected.1, observed.0, observed.1) {
        ProtectedRoot::Changed
    } else if path_components_equal(destination, 0, protected, 0, protected.len())
        || path_components_equal(protected, 0, destination, 0, destination.len())
        || isolation_has_ancestor(ancestors, expected)
    {
        ProtectedRoot::Overlap
    } else {
        ProtectedRoot::Separate
    }
}

// Rule — Stop before observing an ancestor beyond the depth bound.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures isolation_depth_rule(count, allowed),
))]
pub fn isolation_can_observe_ancestor(count: usize) -> bool {
    count < 256
}

// Rule — An immediate repeat is the root. Any earlier repeat is a cycle.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures isolation_lineage_rule(ancestors@, current, step),
))]
pub fn isolation_lineage_step(ancestors: &[(u64, u64)], current: (u64, u64)) -> LineageStep {
    if !ancestors.is_empty() {
        let last = ancestors[ancestors.len() - 1];
        if descriptor_identity_matches(last.0, last.1, current.0, current.1) {
            return LineageStep::Root;
        }
    }
    if isolation_has_ancestor(ancestors, current) {
        LineageStep::Cycle
    } else {
        LineageStep::Descend
    }
}
