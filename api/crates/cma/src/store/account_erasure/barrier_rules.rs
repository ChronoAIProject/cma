//! Select the exact catalog and owner boundary for the Account erasure fence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("barrier_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ErasureFencePlan<'a> {
    pub collections: [&'static str; 5],
    pub owner_field: &'static str,
    pub owner_expression: &'static str,
    pub owner_type: &'static str,
    pub collation: &'static str,
    pub cohort: &'a [&'a str],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures erasure_fence_plan_rule(cohort@, result),
))]
pub fn erasure_fence_plan<'a>(cohort: &'a [&'a str]) -> ErasureFencePlan<'a> {
    ErasureFencePlan {
        collections: [
            "agent_profiles",
            "workspace_profiles",
            "sandbox_profiles",
            "trigger_definitions",
            "trigger_definition_revisions",
        ],
        owner_field: "owner",
        owner_expression: "$owner",
        owner_type: "string",
        collation: "simple",
        cohort,
    }
}
