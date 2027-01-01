verus! {

pub open spec fn recovery_agent_fence_rule(
    id: &str, owner: &str, sandbox: &str, revision: i64, last_sequence: i64,
    plan: RecoveryAgentFence,
) -> bool {
    let coordinates = (
        plan.id.0@, plan.id.1@, plan.owner.0@, plan.owner.1@, plan.sandbox.0@, plan.sandbox.1@,
        plan.revision.0@, plan.revision.1, plan.last_sequence.0@, plan.last_sequence.1,
    );
    coordinates == ("_id"@, id@, "owner"@, owner@, "sandbox_id"@, sandbox@,
        "revision"@, revision, "last_seq"@, last_sequence)
        && plan.envelope_fields@[0]@ == "document_schema_version"@
        && plan.envelope_fields@[1]@ == "agent_log_format"@
        && plan.envelope_fields@[2]@ == "agent_log_incarnation"@
        && plan.envelope_fields@[3]@ == "agent_log_head_revision"@
}

}
