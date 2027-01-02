use cma_conversation_service::command_status_rules::*;
use cma_types::{SubjectId, resource_access::ResourceOwner};

#[test]
fn status_requires_the_exact_receipt_id() {
    assert!(command_receipt_identity("response", Some("response")));
    assert!(!command_receipt_identity("response", Some("other")));
    assert!(!command_receipt_identity("response", None));
}

#[test]
fn review_bit_is_only_for_the_original_personal_owner() {
    let caller = SubjectId::new("caller");
    let owner = ResourceOwner::Person { subject: caller.clone() };
    let organization = ResourceOwner::Organization { subject: caller.clone() };
    assert!(personal_command_review(&owner, &caller, true));
    assert!(!personal_command_review(&owner, &caller, false));
    assert!(!personal_command_review(&organization, &caller, true));
    assert!(!personal_command_review(&owner, &SubjectId::new("other"), true));
}

#[test]
fn readback_binds_the_entire_receipt_digest_and_turn() {
    let original = || ImmutableCommandReceipt { record: &71u64, key: "key", turn: Some(9) };
    let equal = |left: &u64, right: &u64| left == right;
    assert!(immutable_command_receipt(original(), original(), equal));
    assert!(!immutable_command_receipt(
        original(), ImmutableCommandReceipt { record: &91u64, ..original() }, equal,
    ));
    assert!(!immutable_command_receipt(
        original(), ImmutableCommandReceipt { key: "different", ..original() }, equal,
    ));
    assert!(!immutable_command_receipt(
        original(), ImmutableCommandReceipt { turn: None, ..original() }, equal,
    ));
}

#[test]
fn concealment_keeps_the_only_registered_stage() {
    assert_eq!(concealed_command_read_stage(CommandReadFailure::Absent), None);
    assert_eq!(concealed_command_read_stage(CommandReadFailure::Forbidden), None);
    assert_eq!(concealed_command_read_stage(CommandReadFailure::Membership), Some("membership"));
    assert_eq!(concealed_command_read_stage(CommandReadFailure::OtherAccess), Some("resource_access"));
    assert_eq!(concealed_command_read_stage(CommandReadFailure::OtherCommand), Some("command_read"));
}

#[test]
fn receipt_owner_requires_the_same_kind_and_same_subject() {
    let subject = SubjectId::new("owner");
    let owner = ResourceOwner::Person { subject: subject.clone() };
    let organization = ResourceOwner::Organization { subject };
    let other = ResourceOwner::Person { subject: SubjectId::new("another") };
    assert!(command_status_owner(&owner, &owner));
    assert!(command_status_owner(&organization, &organization));
    assert!(!command_status_owner(&owner, &organization));
    assert!(!command_status_owner(&owner, &other));
}
