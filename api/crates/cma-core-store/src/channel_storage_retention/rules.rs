//! Select the exact stored evidence that protects a Channel root.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RootFields {
    pub alternatives: &'static str,
    pub creates_sandbox: (&'static str, bool),
    pub placement_kind: &'static str,
    pub excluded: &'static str,
    pub reuse_parent: &'static str,
    pub existing_agent: &'static str,
    pub sandbox_admission: &'static str,
    pub present: (&'static str, bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationLookup<'a> {
    pub alternatives: &'static str,
    pub admission_id: &'static str,
    pub placement_id: &'static str,
    pub sandbox_id: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures channel_root_fields_rule(fields)))]
pub fn root_fields() -> RootFields {
    RootFields {
        alternatives: "$or",
        creates_sandbox: ("creates_sandbox", true),
        placement_kind: "record.placement.kind",
        excluded: "$nin",
        reuse_parent: "reuse_parent",
        existing_agent: "existing_agent",
        sandbox_admission: "sandbox_admission",
        present: ("$exists", true),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures channel_retained_allocation_rule(marked, sandbox_id, result),
))]
pub fn allocation_lookup(marked: bool, sandbox_id: &str) -> Option<AllocationLookup<'_>> {
    if marked {
        return None;
    }
    Some(AllocationLookup {
        alternatives: "$or",
        admission_id: "sandbox_admission.sandbox_id",
        placement_id: "record.placement.target.sandbox_id",
        sandbox_id,
    })
}
