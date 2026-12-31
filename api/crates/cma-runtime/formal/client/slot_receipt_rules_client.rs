use cma_runtime::slot_receipt_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_slot_home_directory(home: u64, observed: u64) {
        let same = slot_home_directory(true, true, 4, 4);
        let other = slot_home_directory(true, true, 4, 5);
        assert(same && !other); // checks slot_home_directory_rule with slot_receipt_rules_client::check_slot_home_directory in slot_receipt_rules::slot_inode_contract
        let result = slot_home_directory(true, true, home, observed);
        assert(result ==> home == observed);
    }

    pub fn check_slot_observed_inode(expected: u64) {
        let same = slot_observed_inode(7, Some(7));
        let changed = slot_observed_inode(7, Some(8));
        assert(same && !changed); // checks slot_observed_inode_rule with slot_receipt_rules_client::check_slot_observed_inode in slot_receipt_rules::slot_inode_contract
        let result = slot_observed_inode(expected, None);
        assert(!result);
    }

    pub fn check_owned_slot_path(expected: Option<u64>, observed: Option<u64>) {
        let capture = owned_slot_path(Some(7), Some(7));
        let refuse = owned_slot_path(None, Some(7));
        assert(capture == OwnedSlotPath::Capture && refuse == OwnedSlotPath::Refuse); // checks owned_slot_path_rule with slot_receipt_rules_client::check_owned_slot_path in slot_receipt_rules::slot_inode_contract
        let actual = owned_slot_path(expected, observed);
        assert(actual == OwnedSlotPath::Capture ==> observed.is_some() && observed == expected);
    }

    pub fn check_initial_slot_adoption() {
        let operation: &[u8] = b"op";
        let digest: &[u8] = b"digest";
        let incorrect: &[u8] = b"";
        assert(digest@.len() == 6 && incorrect@.len() == 0);
        let accepted = initial_slot_adoption(false, true, (operation, digest), (operation, digest));
        let refused = initial_slot_adoption(false, true, (operation, digest), (operation, incorrect));
        assert(accepted && !refused); // checks initial_slot_adoption_rule with slot_receipt_rules_client::check_initial_slot_adoption in slot_receipt_rules::initial_adoption_contract
    }

    pub fn check_slot_receipt_file() {
        let accepted = slot_receipt_file(true, 1, 16384);
        let refused = slot_receipt_file(true, 2, 16384);
        assert(accepted && !refused); // checks slot_receipt_file_rule with slot_receipt_rules_client::check_slot_receipt_file in slot_receipt_rules::slot_receipt_bytes_contract
        let large = slot_receipt_file(true, 1, 16385);
        assert(!large);
    }

    pub fn check_slot_receipt_size(size: u64) {
        let accepted = slot_receipt_size(16384);
        let refused = slot_receipt_size(16385);
        assert(accepted && !refused); // checks slot_receipt_size_rule with slot_receipt_rules_client::check_slot_receipt_size in slot_receipt_rules::slot_receipt_bytes_contract
        let fits = slot_receipt_size(size);
        assert(fits ==> size <= 16384);
    }

    pub fn check_slot_receipt_owner() {
        let slot: &[u8] = b"agent";
        let foreign: &[u8] = b"";
        assert(slot@.len() == 5 && foreign@.len() == 0);
        let accepted = slot_receipt_owner(slot, slot);
        let refused = slot_receipt_owner(slot, foreign);
        assert(accepted && !refused); // checks slot_receipt_owner_rule with slot_receipt_rules_client::check_slot_receipt_owner in slot_receipt_rules::slot_receipt_bytes_contract
    }

    pub fn check_pending_slot_receipt(observed: Option<(bool, u64)>) {
        let clean = pending_slot_receipt(Some((true, 1)));
        let refused = pending_slot_receipt(Some((true, 2)));
        assert(clean == PendingReceipt::RemoveThenCreate && refused == PendingReceipt::Refuse); // checks pending_slot_receipt_rule with slot_receipt_rules_client::check_pending_slot_receipt in slot_receipt_rules::pending_receipt_contract
        let result = pending_slot_receipt(observed);
        assert(result == PendingReceipt::RemoveThenCreate ==> observed == Some((true, 1)));
    }

    pub fn check_slot_worktree_operation() {
        let short: &[u8] = b"";
        assert(short@.len() == 0);
        let fallback = slot_worktree_operation(None, short);
        let refused = slot_worktree_operation(Some(short), short);
        assert(fallback == SlotOperation::UseRetainedOperation && refused == SlotOperation::Refuse); // checks slot_worktree_operation_rule with slot_receipt_rules_client::check_slot_worktree_operation in slot_receipt_rules::slot_worktree_contract
    }

    pub fn check_slot_branch_base() {
        let rev: &[u8] = b"123";
        let other: &[u8] = b"12";
        assert(rev@.len() == 3 && other@.len() == 2);
        let accepted = slot_branch_base(rev, rev);
        let refused = slot_branch_base(rev, other);
        assert(accepted && !refused); // checks slot_branch_base_rule with slot_receipt_rules_client::check_slot_branch_base in slot_receipt_rules::slot_worktree_contract
    }

    pub fn check_slot_stage_attempt(attempt: u32) {
        let base = slot_stage_attempt(0);
        let retry = slot_stage_attempt(7);
        assert(base.is_none() && retry == Some(7)); // checks slot_stage_attempt_rule with slot_receipt_rules_client::check_slot_stage_attempt in slot_receipt_rules::slot_worktree_contract
        let chosen = slot_stage_attempt(attempt);
        assert(chosen.is_some() ==> chosen.unwrap() == attempt);
    }
    pub fn check_slot_lineage_field() {
        let exact = slot_lineage_field_matches(
            SlotLineageField::Directory(1, 2), SlotLineageField::Directory(1, 2));
        let moved = slot_lineage_field_matches(
            SlotLineageField::Directory(1, 2), SlotLineageField::Directory(2, 2));
        assert(exact && !moved); // checks slot_lineage_field_rule with slot_receipt_rules_client::check_slot_lineage_field in slot_receipt_rules::slot_lineage_contract
    }

    pub fn check_slot_lineage() {
        let first = [SlotLineageField::Flag(true), SlotLineageField::Number(7)];
        let changed = [SlotLineageField::Flag(false), SlotLineageField::Number(7)];
        let exact = slot_lineage_matches(&first, &first);
        let different = slot_lineage_matches(&first, &changed);
        assert(exact && !different); // checks slot_lineage_rule with slot_receipt_rules_client::check_slot_lineage in slot_receipt_rules::slot_lineage_contract
    }

    pub fn check_slot_registration_link() {
        let exact = slot_registration_link_offset(b"gitdir: ");
        let refused = slot_registration_link_offset(b"");
        assert(exact == Some(8) && refused.is_none()); // checks slot_registration_link_rule with slot_receipt_rules_client::check_slot_registration_link in slot_receipt_rules::slot_registration_contract
    }

    pub fn check_slot_registration_name() {
        let exact = slot_registration_name(1, Some("tree"));
        let two = slot_registration_name(2, Some("tree"));
        assert(exact == Some("tree") && two.is_none()); // checks slot_registration_name_rule with slot_receipt_rules_client::check_slot_registration_name in slot_receipt_rules::slot_registration_contract
    }

    pub fn check_slot_reverse_link() {
        use cma_runtime::filesystem_rules::PathPart;
        let parent = [PathPart::Root];
        let child = [PathPart::Root, PathPart::Normal(b"child")];
        let exact = slot_reverse_link_matches(&parent, &parent);
        let other = slot_reverse_link_matches(&parent, &child);
        assert(exact && !other); // checks slot_reverse_link_rule with slot_receipt_rules_client::check_slot_reverse_link in slot_receipt_rules::slot_registration_contract
    }

    pub fn check_slot_registration_lock() {
        assert(b"operation"@.len() == 9 && b""@.len() == 0);
        let exact = slot_registration_lock_matches(b"operation", b"operation");
        let other = slot_registration_lock_matches(b"", b"operation");
        assert(exact && !other); // checks slot_registration_lock_rule with slot_receipt_rules_client::check_slot_registration_lock in slot_receipt_rules::slot_registration_contract
    }

    pub fn check_slot_prior_home() {
        let ready = slot_prior_home(true, Some(7u8));
        let partial = slot_prior_home(false, Some(7u8));
        assert(ready == Some(7u8) && partial.is_none()); // checks slot_prior_home_rule with slot_receipt_rules_client::check_slot_prior_home in slot_receipt_rules::slot_home_publication_contract
    }

    pub fn check_slot_initial_home_stage() {
        let missing = slot_initial_home_uses_stage::<u8>(None);
        let present = slot_initial_home_uses_stage(Some(7u8));
        assert(missing && !present); // checks slot_initial_home_stage_rule with slot_receipt_rules_client::check_slot_initial_home_stage in slot_receipt_rules::slot_home_publication_contract
    }

    pub fn check_slot_publication_writer() {
        let replacement = slot_publication_writer(Some(7u8), Some(3u8));
        let retained = slot_publication_writer(Some(7u8), None);
        assert(replacement == Some(3u8) && retained == Some(7u8)); // checks slot_publication_writer_rule with slot_receipt_rules_client::check_slot_publication_writer in slot_receipt_rules::slot_home_publication_contract
    }
    pub fn check_slot_branch_workspace() {
        let original = slot_branch_workspace(SlotBranchWorkspace::Original);
        let successor = slot_branch_workspace(SlotBranchWorkspace::Successor);
        let absent = slot_branch_workspace(SlotBranchWorkspace::Absent);
        assert(original && !successor && !absent); // checks slot_branch_workspace_rule with slot_receipt_rules_client::check_slot_branch_workspace in slot_receipt_rules::slot_branch_deletion_keeps_the_original_workspace_and_expected_ref_value
    }

    pub fn check_slot_branch_delete(reference: &str, commit: &str) {
        let yes = slot_branch_delete(reference, commit, true);
        let no = slot_branch_delete("refs/heads/slot", "old", false);
        assert(yes.is_some() && yes.unwrap()@[3] == reference && yes.unwrap()@[4] == commit && no.is_none()); // checks slot_branch_delete_rule with slot_receipt_rules_client::check_slot_branch_delete in slot_receipt_rules::slot_branch_deletion_keeps_the_original_workspace_and_expected_ref_value
    }
}
