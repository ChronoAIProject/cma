verus! {

pub open spec fn erasure_fence_plan_rule(cohort: Seq<&str>, result: ErasureFencePlan<'_>) -> bool {
    &&& result.collections@ =~= seq![
        "agent_profiles", "workspace_profiles", "sandbox_profiles",
        "trigger_definitions", "trigger_definition_revisions",
    ]
    &&& result.owner_field@ == "owner"@
    &&& result.owner_expression@ == "$owner"@
    &&& result.owner_type@ == "string"@
    &&& result.collation@ == "simple"@
    &&& result.cohort@ =~= cohort
}

}
