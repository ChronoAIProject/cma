verus! {

pub open spec fn channel_mutation_evidence_rule(evidence: ChannelMutationEvidence, result: bool) -> bool {
    let sandbox = (evidence.creation_sandbox@, evidence.creation_sandbox_time@);
    let fenced = (evidence.fence_sandbox@, evidence.fence_sandbox_time@);
    let chronological = exists |created: u64, at: u64|
        evidence.agent_created_at == Some(created) && evidence.occurred_at == Some(at) && created <= at;
    result == (sandbox == fenced && evidence.expected_revision < i64::MAX && chronological)
}

}
