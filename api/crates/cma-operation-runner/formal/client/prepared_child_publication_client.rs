use cma_operation_runner::fenced_timeout::prepared_child_publication_rules::{
    prepared_agent_profile, prepared_agent_profile_one_answer, prepared_agent_profile_result,
    prepared_attachment, PreparedAgentProfile, PreparedAgentProfileStep, PreparedAttachmentInput,
};
use vstd::prelude::*;

verus! {

/// The same observed profile inputs have one answer.
proof fn prepared_agent_profile_has_one_answer<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observed: PreparedAgentProfile<'a, P>, same: F, one: PreparedAgentProfileStep, other: PreparedAgentProfileStep,
)
    requires
        prepared_agent_profile_one_answer(observed, same),
        prepared_agent_profile_result(observed, same, one),
        prepared_agent_profile_result(observed, same, other),
    ensures
        one == other,
{
}

pub fn check_prepared_attachment(attachment: PreparedAttachmentInput<'_, u128>, generation: Option<u64>) {
    let ghost original = attachment;
    let result = prepared_attachment(Some(attachment), generation);
    let missing_runtime = prepared_attachment::<u128>(None, generation);
    let stream = 19u128;
    let boundary = prepared_attachment(Some(PreparedAttachmentInput {
        runtime: "runtime", bound_generation: Some(i64::MAX as u64), boot: Some("boot"),
        operation: "original", authority: i64::MAX as u64, conversation: "conversation", stream: &stream,
    }), Some(i64::MAX as u64));
    let overflow = prepared_attachment(Some(PreparedAttachmentInput {
        runtime: "runtime", bound_generation: Some(7), boot: Some("boot"),
        operation: "original", authority: i64::MAX as u64 + 1, conversation: "conversation", stream: &stream,
    }), Some(7));
    let ghost allowed = generation matches Some(number) && 0 < number <= i64::MAX as u64
        && original.bound_generation == Some(number) && original.boot is Some
        && original.authority <= i64::MAX as u64;
    assert((result is Some <==> allowed) && (result matches Some(plan) ==> plan.runtime@ == original.runtime@ && plan.operation@ == original.operation@ && plan.conversation@ == original.conversation@ && plan.authority as int == original.authority as int && plan.stream == original.stream) && missing_runtime is None && (boundary matches Some(plan) && plan.generation == i64::MAX && plan.authority == i64::MAX && *plan.stream == 19) && overflow is None); // checks prepared_attachment_result with prepared_child_publication_client::check_prepared_attachment in fenced_timeout::prepared_child_publication::prepared_attachment_keeps_original_receiver_fields_and_signed_widths
}

pub fn check_prepared_agent_profile(admitted: &u64, retained: &u64, digest: &str, computed: &str) {
    let same = |left: &u64, right: &u64| -> (equal: bool) ensures equal == (*left == *right) {
        *left == *right
    };
    proof {
        assert(same.ensures((admitted, retained), *admitted == *retained));
        assert(same.ensures((admitted, admitted), *admitted == *admitted));
    }
    let profile = prepared_agent_profile(PreparedAgentProfile::Snapshot { admitted, retained }, same);
    let exact = prepared_agent_profile(PreparedAgentProfile::Snapshot { admitted, retained: admitted }, same);
    let replacement = prepared_agent_profile(PreparedAgentProfile::Digest { recorded: digest, computed: digest }, same);
    let observed = prepared_agent_profile(PreparedAgentProfile::Digest { recorded: digest, computed }, same);
    assert((profile is ReadAgent <==> *admitted == *retained) && (profile is CheckDigest <==> *admitted != *retained) && exact is ReadAgent && replacement is Conflict && (observed is Corrupt <==> digest@ != computed@)); // checks prepared_agent_profile_result with prepared_child_publication_client::check_prepared_agent_profile in fenced_timeout::prepared_child_publication::prepared_agent_profile_checks_a_replacements_digest_before_refusal
}

}
