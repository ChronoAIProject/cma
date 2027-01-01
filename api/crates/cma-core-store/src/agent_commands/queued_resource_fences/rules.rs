//! Exact order, identities and envelope versions of the two resource fences.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RowKind {
    Agent,
    Sandbox,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SchemaVersion {
    Exact(i64),
    Either([i64; 2]),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Resource<'a> {
    pub id: &'a str,
    pub revision: u64,
    pub created_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FenceStep<'a, Update> {
    pub row: RowKind,
    pub resource: Resource<'a>,
    pub schema: SchemaVersion,
    pub prepared_update: Option<Update>,
}

// Rule — Fence the supplied Agent first, with its two retained envelope versions and optional edit. Then increment the original Sandbox under its own schema.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures queued_resource_fence_order(agent, parent, agent_update, schema_version, plan)))]
pub fn fence_plan<'a, Update>(
    agent: Resource<'a>,
    parent: Resource<'a>,
    agent_update: Option<Update>,
    schema_version: i64,
) -> [FenceStep<'a, Update>; 2] {
    [
        FenceStep {
            row: RowKind::Agent,
            resource: agent,
            schema: SchemaVersion::Either([1, 2]),
            prepared_update: agent_update,
        },
        FenceStep {
            row: RowKind::Sandbox,
            resource: parent,
            schema: SchemaVersion::Exact(schema_version),
            prepared_update: None,
        },
    ]
}

// Rule — A guarded write proceeds only when it matches exactly one retained row.
#[cfg_attr(verus_keep_ghost, verus_spec(proceed => ensures queued_resource_fence_matches(matched, proceed)))]
pub fn matched_resource(matched: u64) -> bool {
    matched == 1
}
