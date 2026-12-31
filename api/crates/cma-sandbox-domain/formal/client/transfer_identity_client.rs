use cma_sandbox_domain::binding::conversation_identity::{BindingConversation, BindingConversationState};
use cma_sandbox_domain::binding::model::ProviderBinding;
use cma_sandbox_domain::binding::transfer_identity::{
    profile_transfer_authorized,
    same_transfer_receipt, same_transfer_request, transfer_receipt_matches_source, valid_transfer_request,
    ProfileTransferReceipt, ProfileTransferRequest,
};
use cma_types::{resource_access::ResourceOwner, AgentId, SubjectId, WorktreeId};
use vstd::prelude::*;

verus! {

fn transfer_request_fixture() -> ProfileTransferRequest {
    ProfileTransferRequest {
        source_binding_id: "source".to_owned(),
        destination_binding_id: "destination".to_owned(),
        conversation_id: "conversation".to_owned(),
        expected_agent_id: AgentId("original".to_owned()),
        expected_generation: 2,
        expected_destination_generation: 3,
        expected_incarnation: 7,
        owner: ResourceOwner::Person { subject: SubjectId("owner".to_owned()) },
        manager: SubjectId("manager".to_owned()),
        operation_id: "operation".to_owned(),
        request_digest: "digest".to_owned(),
    }
}

pub fn check_transfer_request_equality(left: &ProfileTransferRequest, right: &ProfileTransferRequest) {
    let equal = same_transfer_request(left, right);
    assert(equal ==> left.expected_incarnation == right.expected_incarnation); // checks transfer_request_equality_rule with transfer_identity_client::check_transfer_request_equality in binding_transfer_identity::transfer_equality_includes_exact_owner_scope_and_generations
    assert(equal ==> left.request_digest@ == right.request_digest@);
    assert(equal ==> match (&left.owner, &right.owner) {
        (ResourceOwner::Person { subject: left }, ResourceOwner::Person { subject: right })
        | (ResourceOwner::Organization { subject: left }, ResourceOwner::Organization { subject: right }) => left.0@ == right.0@,
        _ => false,
    });
    let mut retained = transfer_request_fixture();
    retained.expected_incarnation = 7;
    let mut changed = transfer_request_fixture();
    let same = same_transfer_request(&retained, &retained);
    assert(same);
    changed.expected_incarnation = 8;
    let differs = same_transfer_request(&retained, &changed);
    assert(!differs);
}

pub fn check_transfer_receipt_equality(left: &ProfileTransferReceipt, right: &ProfileTransferReceipt) {
    let equal = same_transfer_receipt(left, right);
    assert(equal ==> left.destination_generation == right.destination_generation); // checks transfer_receipt_equality_rule with transfer_identity_client::check_transfer_receipt_equality in binding_transfer_identity::transfer_equality_includes_exact_owner_scope_and_generations
    assert(equal ==> left.destination_agent_id.0@ == right.destination_agent_id.0@);
    let retained = ProfileTransferReceipt {
        request: transfer_request_fixture(),
        source_conversation_id: "old".to_owned(),
        destination_generation: 3,
        destination_agent_id: AgentId("next".to_owned()),
        destination_worktree_id: WorktreeId("tree".to_owned()),
    };
    let changed = ProfileTransferReceipt {
        request: transfer_request_fixture(),
        source_conversation_id: "old".to_owned(),
        destination_generation: 4,
        destination_agent_id: AgentId("next".to_owned()),
        destination_worktree_id: WorktreeId("tree".to_owned()),
    };
    let same = same_transfer_receipt(&retained, &retained);
    let differs = same_transfer_receipt(&retained, &changed);
    assert(same && !differs);
}

pub fn check_retained_transfer_request(request: &ProfileTransferRequest) {
    let valid = valid_transfer_request(request);
    assert(valid ==> request.expected_generation > 0 && request.expected_destination_generation > 0); // checks retained_transfer_request_rule with transfer_identity_client::check_retained_transfer_request in binding_transfer_identity::conversation_validation_preserves_transfer_refusal_order
    assert(valid ==> request.source_binding_id@ != request.destination_binding_id@);
}

pub fn check_retained_transfer_source(receipt: &ProfileTransferReceipt, source: &BindingConversation) {
    let valid = transfer_receipt_matches_source(receipt, source);
    assert(valid ==> receipt.destination_generation == receipt.request.expected_destination_generation); // checks retained_transfer_source_rule with transfer_identity_client::check_retained_transfer_source in binding_transfer_identity::conversation_validation_preserves_transfer_refusal_order
    assert(valid ==> source.state == BindingConversationState::Retired
        && receipt.destination_agent_id.0@ != source.agent_id.0@);
}

pub fn check_retained_transfer_authority(
    request: &ProfileTransferRequest, source: &ProviderBinding, destination: &ProviderBinding,
) {
    let allowed = profile_transfer_authorized(request, source, destination);
    assert(allowed ==> destination.manager.0@ == request.manager.0@); // checks retained_transfer_authority_rule with transfer_identity_client::check_retained_transfer_authority in binding_provider_equality::profile_transfer_requires_exact_typed_owners
    assert(allowed ==> source.binding_id@ == request.source_binding_id@
        && destination.binding_id@ == request.destination_binding_id@);
    assert(allowed ==> source.profile.organization_owned == destination.profile.organization_owned);
}

}
