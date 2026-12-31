use cma_runtime::slot_receipt_rules::*;

#[test]
fn slot_registration_contract() {
    use cma_runtime::filesystem_rules::PathPart;
    assert_eq!(slot_registration_link_offset(b"gitdir: /tree"), Some(8));
    assert_eq!(slot_registration_link_offset(b"gitdir:/tree"), None);
    assert_eq!(slot_registration_name(1, Some("tree")), Some("tree"));
    assert_eq!(slot_registration_name(2, Some("tree")), None);
    assert_eq!(slot_registration_name(1, None), None);
    let link = [PathPart::Root, PathPart::Normal(b".git")];
    let other = [PathPart::Root, PathPart::Normal(b"repo")];
    assert!(slot_reverse_link_matches(&link, &link));
    assert!(!slot_reverse_link_matches(&link, &other));
    assert!(slot_registration_lock_matches(b"operation", b"operation"));
    assert!(!slot_registration_lock_matches(b"other", b"operation"));
}

#[test]
fn slot_home_publication_contract() {
    assert_eq!(slot_prior_home(true, Some(7)), Some(7));
    assert_eq!(slot_prior_home(false, Some(7)), None);
    assert_eq!(slot_prior_home::<u8>(true, None), None);
    assert!(slot_initial_home_uses_stage::<u8>(None));
    assert!(!slot_initial_home_uses_stage(Some(7u8)));
    assert_eq!(slot_publication_writer(Some(7), Some(3)), Some(3));
    assert_eq!(slot_publication_writer(Some(7), None), Some(7));
    assert_eq!(slot_publication_writer(None, Some(3)), Some(3));
}

#[test]
fn slot_inode_contract() {
    assert!(slot_home_directory(true, true, 2, 2));
    assert!(!slot_home_directory(true, true, 2, 3));
    assert!(!slot_home_directory(false, true, 2, 2));
    assert!(!slot_home_directory(true, false, 2, 2));
    assert!(slot_observed_inode(7, Some(7)));
    assert!(!slot_observed_inode(7, Some(8)));
    assert!(!slot_observed_inode(7, None));
    assert_eq!(owned_slot_path(Some(7), Some(7)), OwnedSlotPath::Capture);
    assert_eq!(owned_slot_path(Some(7), Some(8)), OwnedSlotPath::Refuse);
    assert_eq!(owned_slot_path(None, Some(7)), OwnedSlotPath::Refuse);
    assert_eq!(owned_slot_path(Some(7), None), OwnedSlotPath::Absent);
}

#[test]
fn initial_adoption_contract() {
    let saved = (b"operation".as_slice(), b"request".as_slice());
    assert!(initial_slot_adoption(false, true, saved, saved));
    assert!(!initial_slot_adoption(true, true, saved, saved));
    assert!(!initial_slot_adoption(false, false, saved, saved));
    assert!(!initial_slot_adoption(
        false,
        true,
        saved,
        (b"other", b"request")
    ));
    assert!(!initial_slot_adoption(
        false,
        true,
        saved,
        (b"operation", b"other")
    ));
}

#[test]
fn slot_receipt_bytes_contract() {
    assert!(slot_receipt_file(true, 1, 16_384));
    assert!(!slot_receipt_file(true, 1, 16_385));
    assert!(!slot_receipt_file(true, 2, 16_384));
    assert!(!slot_receipt_file(false, 1, 0));
    assert!(slot_receipt_size(16_384));
    assert!(!slot_receipt_size(16_385));
    assert!(slot_receipt_owner(b"same-slot", b"same-slot"));
    assert!(!slot_receipt_owner(b"same-slot", b"some-slot"));
}

#[test]
fn pending_receipt_contract() {
    assert_eq!(pending_slot_receipt(None), PendingReceipt::Create);
    assert_eq!(
        pending_slot_receipt(Some((true, 1))),
        PendingReceipt::RemoveThenCreate
    );
    assert_eq!(
        pending_slot_receipt(Some((true, 2))),
        PendingReceipt::Refuse
    );
    assert_eq!(
        pending_slot_receipt(Some((false, 1))),
        PendingReceipt::Refuse
    );
}

#[test]
fn slot_worktree_contract() {
    let branch = format!("slot/agent-{}", "a2".repeat(32));
    assert_eq!(
        slot_worktree_operation(None, b"slot/agent-"),
        SlotOperation::UseRetainedOperation
    );
    assert_eq!(
        slot_worktree_operation(Some(branch.as_bytes()), b"slot/agent-"),
        SlotOperation::UseBranchSuffix(11)
    );
    assert_eq!(
        slot_worktree_operation(Some(branch.as_bytes()), b"slot/other-"),
        SlotOperation::Refuse
    );
    assert_eq!(
        slot_worktree_operation(Some(&branch.as_bytes()[..74]), b"slot/agent-"),
        SlotOperation::Refuse
    );
    let upper = format!("slot/agent-{}", "A2".repeat(32));
    assert_eq!(
        slot_worktree_operation(Some(upper.as_bytes()), b"slot/agent-"),
        SlotOperation::Refuse
    );
    assert!(slot_branch_base(b"base", b"base"));
    assert!(!slot_branch_base(b"base", b"else"));
    assert_eq!(slot_stage_attempt(0), None);
    assert_eq!(slot_stage_attempt(1), Some(1));
    assert_eq!(slot_stage_attempt(4294967295), Some(4294967295));
}

#[test]
fn slot_lineage_contract() {
    use SlotLineageField::*;
    let lineage = [
        Text(b"slot"),
        Text(b"workspace"),
        Present,
        Number(41),
        Directory(1, 2),
    ];
    assert!(slot_lineage_matches(&lineage, &lineage));
    assert!(!slot_lineage_matches(&lineage, &lineage[..4]));
    for (index, different) in [
        (0, Text(b"other-slot")),
        (1, Text(b"other-workspace")),
        (2, Absent),
        (3, Number(42)),
        (4, Directory(2, 2)),
        (4, Directory(1, 3)),
    ] {
        let mut changed = lineage;
        changed[index] = different;
        assert!(!slot_lineage_matches(&lineage, &changed));
    }
    assert!(slot_lineage_field_matches(Flag(true), Flag(true)));
    assert!(!slot_lineage_field_matches(Flag(true), Number(1)));
    assert!(!slot_lineage_field_matches(Present, Absent));
}

#[test]
fn slot_branch_deletion_keeps_the_original_workspace_and_expected_ref_value() {
    use cma_runtime::slot_receipt_rules::{slot_branch_delete, slot_branch_workspace, SlotBranchWorkspace};

    assert!(slot_branch_workspace(SlotBranchWorkspace::Original));
    assert!(!slot_branch_workspace(SlotBranchWorkspace::Successor));
    assert!(!slot_branch_workspace(SlotBranchWorkspace::Absent));
    assert_eq!(slot_branch_delete("refs/heads/slot", "retained", false), None);
    assert_eq!(
        slot_branch_delete("refs/heads/slot", "retained", true),
        Some(["update-ref", "--no-deref", "-d", "refs/heads/slot", "retained"])
    );
}
