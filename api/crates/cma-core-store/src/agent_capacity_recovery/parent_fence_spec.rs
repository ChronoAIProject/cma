verus! {

pub open spec fn recovery_parent_fence_rule(
    id: &str, schema: i64, revision: i64, owner: &str, plan: RecoveryParentFencePlan,
) -> bool {
    let identity = (plan.id.0@, plan.id.1@, plan.owner.0@, plan.owner.1@);
    let revisions = (plan.schema.0@, plan.schema.1, plan.revision.0@, plan.revision.1,
        plan.nested_revision.0@, plan.nested_revision.1);
    identity == ("_id"@, id@, "owner"@, owner@)
        && revisions == ("document_schema_version"@, schema, "revision"@, revision, "record.revision"@, revision)
        && (plan.increment.0@, plan.increment.1@, plan.increment.2)
            == ("$inc"@, "capacity_recovery_fence"@, 1)
}

}
