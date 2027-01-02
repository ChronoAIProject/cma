use cma_conversation_service::command_status_rules::*;
use cma_types::{SubjectId, resource_access::ResourceOwner};
use vstd::prelude::*;

verus! {

pub fn status_requires_the_exact_receipt_id() {
    proof { reveal_strlit("response"); reveal_strlit("other"); }
    let exact = command_receipt_identity("response", Some("response"));
    let wrong = command_receipt_identity("response", Some("other"));
    let missing = command_receipt_identity("response", None);
    assert(exact && !wrong && !missing); // checks command_receipt_identity_rule with status_requires_the_exact_receipt_id in command_status_rules::status_requires_the_exact_receipt_id
}

pub fn review_bit_is_only_for_the_original_personal_owner(subject: SubjectId, org_subject: SubjectId) {
    let owner = ResourceOwner::Person { subject };
    let ResourceOwner::Person { subject: caller } = &owner else { return; };
    let visible = personal_command_review(&owner, caller, true);
    let clear = personal_command_review(&owner, caller, false);
    let organization = ResourceOwner::Organization { subject: org_subject };
    let org_review = personal_command_review(&organization, caller, true);
    assert(visible && !clear && !org_review); // checks personal_command_review_rule with review_bit_is_only_for_the_original_personal_owner in command_status_rules::review_bit_is_only_for_the_original_personal_owner
}

pub fn readback_binds_the_entire_receipt_digest_and_turn() {
    proof { reveal_strlit("key"); reveal_strlit("different"); }
    let retained = ImmutableCommandReceipt { record: &71u64, key: "key", turn: Some(9) };
    let changed_receipt = immutable_command_receipt(
        retained,
        ImmutableCommandReceipt { record: &91u64, key: "key", turn: Some(9) },
        |left: &u64, right: &u64| -> (same: bool) ensures same == (*left == *right) { *left == *right },
    );
    let changed_key = immutable_command_receipt(
        ImmutableCommandReceipt { record: &71u64, key: "key", turn: Some(9) },
        ImmutableCommandReceipt { record: &71u64, key: "different", turn: Some(9) },
        |left: &u64, right: &u64| -> (same: bool) ensures same == (*left == *right) { *left == *right },
    );
    let exact = immutable_command_receipt(
        ImmutableCommandReceipt { record: &71u64, key: "key", turn: None },
        ImmutableCommandReceipt { record: &71u64, key: "key", turn: None },
        |left: &u64, right: &u64| -> (same: bool) ensures same == (*left == *right) { *left == *right },
    );
    let changed_turn = immutable_command_receipt(
        ImmutableCommandReceipt { record: &71u64, key: "key", turn: Some(9) },
        ImmutableCommandReceipt { record: &71u64, key: "key", turn: None },
        |left: &u64, right: &u64| -> (same: bool) ensures same == (*left == *right) { *left == *right },
    );
    assert(!changed_receipt && !changed_key && !changed_turn && exact); // checks immutable_command_receipt_rule with readback_binds_the_entire_receipt_digest_and_turn in command_status_rules::readback_binds_the_entire_receipt_digest_and_turn
}

pub proof fn receipt_comparison_has_one_answer<'a, Receipt, Compare>(
    left: &'a Receipt,
    right: &'a Receipt,
    compare: Compare,
    first: bool,
    second: bool,
)
    where Compare: FnOnce(&'a Receipt, &'a Receipt) -> bool
    requires
        cma_conversation_service::environment_release_rules::exact_record_comparison(compare, left, right),
        compare.ensures((left, right), first),
        compare.ensures((left, right), second),
    ensures first == second,
{
}

pub fn concealment_keeps_the_only_registered_stage() {
    proof { reveal_strlit("membership"); reveal_strlit("command_read"); }
    let absent = concealed_command_read_stage(CommandReadFailure::Absent);
    let refused = concealed_command_read_stage(CommandReadFailure::Forbidden);
    let membership = concealed_command_read_stage(CommandReadFailure::Membership);
    let ledger = concealed_command_read_stage(CommandReadFailure::OtherCommand);
    assert(absent is None && refused is None && (membership matches Some(label) && label@ == "membership"@) && (ledger matches Some(label) && label@ == "command_read"@)); // checks concealed_command_read_stage_rule with concealment_keeps_the_only_registered_stage in command_status_rules::concealment_keeps_the_only_registered_stage
}

pub fn receipt_owner_requires_the_same_kind_and_same_subject(
    owner: &ResourceOwner, observed: &ResourceOwner,
) {
    let exact = command_status_owner(owner, owner);
    let agrees = command_status_owner(owner, observed);
    let ghost cross_kind = (owner is Person && observed is Organization)
        || (owner is Organization && observed is Person);
    assert(exact && (cross_kind ==> !agrees)); // checks command_status_owner_rule with receipt_owner_requires_the_same_kind_and_same_subject in command_status_rules::receipt_owner_requires_the_same_kind_and_same_subject
}

}
