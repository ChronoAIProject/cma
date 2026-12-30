use layer2_core::sandbox::channel_usage::{channel_mutation_evidence, ChannelMutationEvidence};
use vstd::prelude::*;

verus! {

pub fn check_channel_mutation_evidence(revision: u64, observed: Option<u64>, fence_id: &str, fence_time: &str) {
    let evidence = ChannelMutationEvidence {
        expected_revision: revision,
        agent_created_at: Some(7),
        occurred_at: observed,
        creation_sandbox: "sandbox",
        creation_sandbox_time: "first",
        fence_sandbox: fence_id,
        fence_sandbox_time: fence_time,
    };
    let actual = channel_mutation_evidence(evidence);
    let accepted = channel_mutation_evidence(ChannelMutationEvidence {
        expected_revision: i64::MAX as u64 - 1,
        agent_created_at: Some(7), occurred_at: Some(7),
        creation_sandbox: "sandbox", creation_sandbox_time: "first",
        fence_sandbox: "sandbox", fence_sandbox_time: "first",
    });
    let wrong_time = channel_mutation_evidence(ChannelMutationEvidence {
        expected_revision: 0,
        agent_created_at: Some(7), occurred_at: Some(8),
        creation_sandbox: "sandbox", creation_sandbox_time: "first",
        fence_sandbox: "sandbox", fence_sandbox_time: "other",
    });
    let saturated = channel_mutation_evidence(ChannelMutationEvidence {
        expected_revision: i64::MAX as u64,
        agent_created_at: Some(7), occurred_at: Some(8),
        creation_sandbox: "sandbox", creation_sandbox_time: "first",
        fence_sandbox: "sandbox", fence_sandbox_time: "first",
    });
    assert(actual == (revision < i64::MAX && fence_id@ == "sandbox"@ && fence_time@ == "first"@
        && (observed matches Some(at) && at >= 7))
        && accepted && !wrong_time && !saturated); // checks channel_mutation_evidence_rule with check_channel_mutation_evidence in sandbox::store::memory::agent_admission_tests::channel_usage::channel_mutation_checks_original_actor_and_sandbox_fence
}

}
