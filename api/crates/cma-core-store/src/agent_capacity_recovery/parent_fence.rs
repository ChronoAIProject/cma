//! Exact write shape for a captured capacity recovery parent.

use mongodb::bson::{doc, Document};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("parent_fence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RecoveryParentFencePlan<'a> {
    pub id: (&'static str, &'a str),
    pub schema: (&'static str, i64),
    pub revision: (&'static str, i64),
    pub nested_revision: (&'static str, i64),
    pub owner: (&'static str, &'a str),
    pub increment: (&'static str, &'static str, i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures recovery_parent_fence_rule(id, schema, revision, owner, plan)))]
pub fn recovery_parent_fence_plan<'a>(
    id: &'a str,
    schema: i64,
    revision: i64,
    owner: &'a str,
) -> RecoveryParentFencePlan<'a> {
    RecoveryParentFencePlan {
        id: ("_id", id),
        schema: ("document_schema_version", schema),
        revision: ("revision", revision),
        nested_revision: ("record.revision", revision),
        owner: ("owner", owner),
        increment: ("$inc", "capacity_recovery_fence", 1),
    }
}

// formal: core — Render the exact signed parent fence and update. | BSON | Use the proved original field names and observed values. | agent_capacity_recovery::parent_fence::recovery_parent_fence_plan
pub fn recovery_parent_fence_write(
    id: &str,
    schema: i64,
    revision: i64,
    owner: &str,
) -> (Document, Document) {
    let plan = recovery_parent_fence_plan(id, schema, revision, owner);
    let (operator, field, delta) = plan.increment;
    (
        doc! {
            (plan.id.0): plan.id.1,
            (plan.schema.0): plan.schema.1,
            (plan.revision.0): plan.revision.1,
            (plan.nested_revision.0): plan.nested_revision.1,
            (plan.owner.0): plan.owner.1,
        },
        doc! { (operator): { (field): delta }},
    )
}
