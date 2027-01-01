use super::validation::{binding_digest_byte, binding_id_byte};
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn transfer_request_identity(value: &ProfileTransferRequest)
    -> ((Seq<char>, Seq<char>, Seq<char>, Seq<char>), (u64, u64, u64), (bool, Seq<char>),
        (Seq<char>, Seq<char>, Seq<char>))
{
    (
        (value.source_binding_id@, value.destination_binding_id@, value.conversation_id@, value.expected_agent_id.0@),
        (value.expected_generation, value.expected_destination_generation, value.expected_incarnation),
        match &value.owner {
            ResourceOwner::Person { subject } => (false, subject.0@),
            ResourceOwner::Organization { subject } => (true, subject.0@),
        },
        (value.manager.0@, value.operation_id@, value.request_digest@),
    )
}

pub open spec fn transfer_request_equality_rule(
    left: &ProfileTransferRequest, right: &ProfileTransferRequest, equal: bool,
) -> bool {
    equal == (transfer_request_identity(left) == transfer_request_identity(right))
}

pub open spec fn transfer_receipt_identity(value: &ProfileTransferReceipt)
    -> (Seq<char>, u64, Seq<char>, Seq<char>)
{
    (value.source_conversation_id@, value.destination_generation,
     value.destination_agent_id.0@, value.destination_worktree_id.0@)
}

pub open spec fn transfer_receipt_equality_rule(
    left: &ProfileTransferReceipt, right: &ProfileTransferReceipt, equal: bool,
) -> bool {
    equal == (transfer_request_identity(&left.request) == transfer_request_identity(&right.request)
        && transfer_receipt_identity(left) == transfer_receipt_identity(right))
}

pub open spec fn transfer_id(text: Seq<char>, minimum: nat) -> bool {
    let bytes = encode_utf8(text);
    minimum <= bytes.len() <= 128
        && (forall|i: int| 0 <= i < bytes.len() ==> binding_id_byte(#[trigger] bytes[i]))
}

pub open spec fn transfer_digest(text: Seq<char>) -> bool {
    let bytes = encode_utf8(text);
    bytes.len() == 64
        && (forall|i: int| 0 <= i < bytes.len() ==> binding_digest_byte(#[trigger] bytes[i]))
}

pub open spec fn retained_transfer_request_rule(request: &ProfileTransferRequest, valid: bool) -> bool {
    let ids = transfer_id(request.source_binding_id@, 1)
        && transfer_id(request.destination_binding_id@, 1)
        && transfer_id(request.conversation_id@, 8)
        && request.source_binding_id@ != request.destination_binding_id@;
    let agent_len = encode_utf8(request.expected_agent_id.0@).len();
    valid == (ids
        && 0 < request.expected_generation
        && 0 < request.expected_destination_generation
        && 1 <= agent_len <= 128
        && request.manager.0@.len() > 0
        && transfer_digest(request.operation_id@)
        && transfer_digest(request.request_digest@))
}

pub open spec fn retained_transfer_source_rule(
    receipt: &ProfileTransferReceipt, source: &BindingConversation, valid: bool,
) -> bool {
    let owner = match &receipt.request.owner {
        ResourceOwner::Person { subject } => subject.0@,
        ResourceOwner::Organization { subject } => subject.0@,
    };
    let source_identity = (
        receipt.request.source_binding_id@, receipt.request.expected_generation,
        receipt.request.expected_agent_id.0@, receipt.source_conversation_id@, owner,
    ) == (source.binding_id@, source.generation, source.agent_id.0@, source.conversation_id@, source.owner.0@);
    valid == (source_identity && source.state is Retired
        && receipt.destination_generation == receipt.request.expected_destination_generation
        && receipt.destination_agent_id.0@ != source.agent_id.0@
        && receipt.destination_agent_id.0@.len() > 0
        && receipt.destination_worktree_id.0@.len() > 0)
}

pub open spec fn retained_transfer_authority_rule(
    request: &ProfileTransferRequest,
    source: &ProviderBinding,
    destination: &ProviderBinding,
    allowed: bool,
) -> bool {
    let authority = match &request.owner {
        ResourceOwner::Person { subject } => (false, subject.0@, request.manager.0@),
        ResourceOwner::Organization { subject } => (true, subject.0@, request.manager.0@),
    };
    let addresses = (source.binding_id@, destination.binding_id@)
        == (request.source_binding_id@, request.destination_binding_id@);
    allowed == (addresses
        && (source.profile.organization_owned, source.owner.0@, source.manager.0@) == authority
        && (destination.profile.organization_owned, destination.owner.0@, destination.manager.0@) == authority)
}

}
