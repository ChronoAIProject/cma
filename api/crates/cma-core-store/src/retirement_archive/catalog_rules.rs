//! Which collections an archive covers, by which census, and how two of them compare.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("catalog_rules_spec.rs");

/// How the rows of one collection belong to a Sandbox. The text of a policy is
/// part of the census digest, so its names must not change.
/// `Empty` means unsupported: any row refuses the archive.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum Policy {
    Sandbox(&'static [&'static str]),
    Agent(&'static [&'static str]),
    Command,
    Budget,
    Activity,
    Documents,
    Independent,
    Empty,
}

/// What must hold for a collection before its rows are selected.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyChecks {
    pub budget_shapes: bool,
    pub document_shapes: bool,
    pub known_version: bool,
    pub empty: bool,
    pub independent: bool,
}

// Rule — Every collection with owned rows needs a known version. Budgets and documents need known shapes. An unsupported one must be empty.
#[cfg_attr(verus_keep_ghost, verus_spec(checks =>
    ensures archive_policy_checks_rule(policy, checks)
))]
pub fn archive_policy_checks(policy: Policy) -> PolicyChecks {
    let owned = match policy {
        Policy::Independent | Policy::Empty | Policy::Documents => false,
        _ => true,
    };
    PolicyChecks {
        budget_shapes: matches!(policy, Policy::Budget),
        document_shapes: matches!(policy, Policy::Documents),
        known_version: owned,
        empty: matches!(policy, Policy::Empty),
        independent: matches!(policy, Policy::Independent),
    }
}

/// The rows that a policy gives to one Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum OwnedRows {
    Sandbox(&'static [&'static str]),
    Agent(&'static [&'static str]),
    Command,
    Budget,
    Documents,
}

/// Where the rows of a collection come from.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum PolicyRows {
    Owned(OwnedRows),
    /// The rows of the activity policy need their own lookup.
    Activity,
    Nothing,
}

// Rule — A policy with owners selects exactly its own rows with its own paths. An independent or unsupported collection gives no row.
#[cfg_attr(verus_keep_ghost, verus_spec(rows =>
    ensures archive_policy_rows_rule(policy, rows)
))]
pub fn archive_policy_rows(policy: Policy) -> PolicyRows {
    match policy {
        Policy::Sandbox(paths) => PolicyRows::Owned(OwnedRows::Sandbox(paths)),
        Policy::Agent(paths) => PolicyRows::Owned(OwnedRows::Agent(paths)),
        Policy::Command => PolicyRows::Owned(OwnedRows::Command),
        Policy::Budget => PolicyRows::Owned(OwnedRows::Budget),
        Policy::Documents => PolicyRows::Owned(OwnedRows::Documents),
        Policy::Activity => PolicyRows::Activity,
        Policy::Independent | Policy::Empty => PolicyRows::Nothing,
    }
}

// Rule — A catalogue is complete when it names every declared collection once and holds deployment collections as independent.
#[cfg_attr(verus_keep_ghost, verus_spec(complete =>
    ensures archive_catalog_complete_rule(distinct, audited, outside, declared, deployment, complete)
))]
pub fn archive_catalog_complete(
    distinct: usize,
    audited: usize,
    outside: usize,
    declared: bool,
    deployment: bool,
) -> bool {
    distinct >= audited && distinct - audited == outside && declared && deployment
}

// Rule — A manifest leaves out creation evidence, detached collections and deployment collections.
#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    ensures archive_manifest_collection_rule(creation, outside, deployment, covered)
))]
pub fn archive_manifest_covers(creation: bool, outside: bool, deployment: bool) -> bool {
    !creation && !outside && !deployment
}

// Rule — A name is found at its first place, or not at all.
#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures archive_first_name_rule(names@, name@, found)
))]
pub fn archive_first_name(names: &[&str], name: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall |i: int| 0 <= i < index ==> names@[i]@ != name@,
        decreases names.len() - index
    ))]
    while index < names.len() {
        if names[index] == name {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// How an archived census is compared with a fresh one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CensusCompare {
    Refuse,
    Whole,
    Reduce,
}

// Rule — A fresh census must have the current version. It is reduced only to compare it with an older archive.
#[cfg_attr(verus_keep_ghost, verus_spec(compare =>
    ensures archive_census_compare_rule(current, same, compare)
))]
pub fn archive_census_compare(current: bool, same: bool) -> CensusCompare {
    if !current {
        CensusCompare::Refuse
    } else if same {
        CensusCompare::Whole
    } else {
        CensusCompare::Reduce
    }
}

// Rule — Only the Sandbox collection has work versions and keeps its original row in an archive.
#[cfg_attr(verus_keep_ghost, verus_spec(sandbox =>
    ensures archive_sandbox_collection_rule(collection, sandbox)
))]
pub fn archive_sandbox_collection(collection: &str) -> bool {
    collection == "sandboxes"
}

// Rule — Every collection of the deployment needs a policy, and that policy gives its rows to no Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(independent =>
    ensures archive_deployment_independent_rule(policies@, independent)
))]
pub fn archive_deployment_independent(policies: &[Option<Policy>]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= policies.len(),
            forall |i: int| 0 <= i < index ==> policies@[i] == Some(Policy::Independent),
        decreases policies.len() - index
    ))]
    while index < policies.len() {
        if !matches!(policies[index], Some(Policy::Independent)) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — An older archive is compared only when every record of the fresh census fits it.
#[cfg_attr(verus_keep_ghost, verus_spec(fit =>
    ensures archive_records_fit_rule(compatible@, fit)
))]
pub fn archive_records_fit(compatible: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= compatible.len(),
            forall |i: int| 0 <= i < index ==> compatible@[i],
        decreases compatible.len() - index
    ))]
    while index < compatible.len() {
        if !compatible[index] {
            return false;
        }
        index += 1;
    }
    true
}
