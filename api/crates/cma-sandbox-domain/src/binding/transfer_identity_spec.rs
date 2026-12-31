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

}
