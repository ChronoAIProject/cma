use cma_operation_runner::fenced_timeout::start_agent_registry::*;
use cma_operation_runner::ownership::OwnerIdentity;
use vstd::prelude::*;

verus! {

pub fn check_registry_watermark() {
    let accepted = registry_watermark_admits(3, 7, Some(RegistryWatermark { generation: 3, fence: 7, fenced: false }));
    let closed = registry_watermark_admits(3, 7, Some(RegistryWatermark { generation: 3, fence: 7, fenced: true }));
    let next = registry_watermark_admits(4, 1, Some(RegistryWatermark { generation: 3, fence: 7, fenced: true }));
    assert(accepted && !closed && next); // checks registry_watermark_result with start_agent_staged_client::check_registry_watermark in start_agent_staged::staged_registry_refuses_older_or_equal_fenced_authority
}

pub fn check_registry_replacement(expected: RegistryAttachmentTarget<'_>, observed: RegistryAttachmentTarget<'_>) {
    let result = registry_replacement(observed, expected);
    let ghost higher = observed.generation > expected.generation
        || (observed.generation == expected.generation && observed.fence > expected.fence);
    let ghost same_fence = (observed.generation, observed.fence) == (expected.generation, expected.fence);
    let ghost changed = observed.generation == expected.generation && observed.conversation@ != expected.conversation@;
    assert((result is Exact) == (same_fence && !changed)); // checks registry_replacement_result with start_agent_staged_client::check_registry_replacement in start_agent_staged::staged_registry_checks_fence_then_conversation_and_activation_nonce
    assert((result is Stale) == higher);
    assert((result is DifferentConversation) == (!higher && changed));
    assert((result is Earlier) == (!higher && !changed && !same_fence));
}

pub fn check_registry_recording(owner: OwnerIdentity<'_>) {
    let pair = RegistryRecording { existing: Some(owner), incoming: Some(owner), incoming_current: None,
        existing_current: None, same_instance: true, reuse_allowed: true, recording: Some((true, true)) };
    let read = registry_recording_action(pair);
    let live = registry_recording_action(RegistryRecording { incoming_current: Some(true), ..pair });
    let stopped = registry_recording_action(RegistryRecording { incoming_current: Some(true), recording: Some((false, true)), ..pair });
    let foreign = registry_recording_action(RegistryRecording { incoming_current: Some(true), same_instance: false, ..pair });
    let sample = registry_recording_action(RegistryRecording { incoming_current: Some(true), recording: None, ..pair });
    assert(read is ReadIncoming && sample is ReadRecording && live is Reuse && stopped is Continue && foreign is ReadExisting); // checks registry_recording_result with start_agent_staged_client::check_registry_recording in start_agent_staged::staged_registry_checks_incoming_then_old_authority_before_reusing
}

pub fn check_registry_attach_owner() {
    let owner = OwnerIdentity { agent_id: "agent", instance_id: "member", epoch: 1, protocol: 1 };
    let empty = registry_attach_owner(None, "agent", None, None, None);
    let read = registry_attach_owner(Some("member"), "agent", None, None, None);
    let live = registry_attach_owner(Some("member"), "agent", Some(Some(owner)), None, None);
    let coordinator = registry_attach_owner(Some("member"), "agent", Some(Some(owner)), Some(true), None);
    let admitted = registry_attach_owner(Some("member"), "agent", Some(Some(owner)), Some(true), Some(true));
    assert(empty is Unowned && read is ReadAuthority && live is ReadCurrent && coordinator is ReadCoordinator && admitted is Owned); // checks registry_attach_owner_result with start_agent_staged_client::check_registry_attach_owner in start_agent_staged::staged_registry_requires_the_exact_live_local_owner_before_coordinator_readiness
}

pub fn check_registry_attachment(expected: RegistryAttachmentTarget<'_>, observed: RegistryAttachmentTarget<'_>, want: u64, have: u64) {
    let matches = registry_attachment_matches(expected, observed, want, have);
    let ghost exact = want == have && expected.conversation@ == observed.conversation@
        && expected.generation == observed.generation && expected.fence == observed.fence;
    assert(matches == exact); // checks registry_attachment_result with start_agent_staged_client::check_registry_attachment in start_agent_staged::staged_registry_checks_fence_then_conversation_and_activation_nonce
}

}
