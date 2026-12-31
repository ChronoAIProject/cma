use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::fs_durability_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_durability_mount(observed: u64) {
        assert((0x1000u32 & 4096u32) != 0 && (0x0800u32 & 4096u32) == 0
            && (0x1800u32 & 4096u32) != 0) by (bit_vector);
        let present = durability_mount(0x1000, 123);
        let missing = durability_mount(0x0800, 123);
        assert(present == Some(123) && missing.is_none()); // checks durability_mount_rule with fs_durability_rules_client::check_durability_mount in fs_durability_rules::durability_entry_contract
        let result = durability_mount(0x1800, observed);
        assert(result == Some(observed));
    }

    pub fn check_sync_new_entry() {
        let new = sync_new_entry(false);
        let existing = sync_new_entry(true);
        assert(new && !existing); // checks sync_new_entry_rule with fs_durability_rules_client::check_sync_new_entry in fs_durability_rules::durability_entry_contract
    }

    pub fn check_durability_tree() {
        let file = durability_tree_entry(true, false, true, false);
        let root_link = durability_tree_entry(true, false, false, true);
        assert(file == TreeEntry::File && root_link == TreeEntry::Refuse); // checks durability_tree_rule with fs_durability_rules_client::check_durability_tree in fs_durability_rules::durability_entry_contract
        let child_link = durability_tree_entry(false, false, false, true);
        assert(child_link == TreeEntry::IgnoreSymlink);
    }

    pub fn check_durability_chunk(items: usize) {
        let inline = durability_chunk_size(1);
        let split = durability_chunk_size(5);
        assert(inline.is_none() && split == Some(2)); // checks durability_chunk_rule with fs_durability_rules_client::check_durability_chunk in fs_durability_rules::durability_sync_contract
        let result = durability_chunk_size(items);
        assert(result.is_some() ==> 0 < result.unwrap() <= items);
    }

    pub fn check_durability_worker_failure() {
        let first = durability_worker_failure(None, SyncWorker::Failed(39u32));
        let kept = durability_worker_failure(Some(SyncFailure::Error(39u32)), SyncWorker::Failed(41u32));
        assert(first == Some(SyncFailure::Error(39u32)) && kept == Some(SyncFailure::Error(39u32))); // checks durability_worker_failure_rule with fs_durability_rules_client::check_durability_worker_failure in fs_durability_rules::durability_sync_contract
        let none = durability_worker_failure::<u32>(None, SyncWorker::Completed);
        assert(none.is_none());
    }

    pub fn check_distinct_parents() {
        let root = [PathPart::Root];
        let child = [PathPart::Root, PathPart::Normal(b"child")];
        let common = durability_distinct_parents(&root, &root);
        let separate = durability_distinct_parents(&root, &child);
        assert(!common && separate); // checks durability_distinct_parents_rule with fs_durability_rules_client::check_distinct_parents in fs_durability_rules::durability_sync_contract
    }

    pub fn check_parent_result() {
        let refused = durability_parent_result(Err(39u32), Err(41u32));
        let completed = durability_parent_result::<u32>(Ok(()), Ok(()));
        assert(refused == Err(39u32) && completed == Ok(())); // checks durability_parent_result_rule with fs_durability_rules_client::check_parent_result in fs_durability_rules::durability_sync_contract
        let destination = durability_parent_result(Ok(()), Err(41u32));
        assert(destination == Err(41u32));
    }

    pub fn check_durable_rename_result(status: i64) {
        let succeeded = durable_rename_succeeded(0);
        let refused = durable_rename_succeeded(-1);
        assert(succeeded && !refused); // checks durable_rename_result_rule with fs_durability_rules_client::check_durable_rename_result in fs_durability_rules::durability_entry_contract
        let result = durable_rename_succeeded(status);
        assert(result ==> status == 0);
    }

    pub fn check_durability_stage_retry() {
        let next = durability_stage_retry::<u32>(254, StageOpenFailure::Collision);
        let final_collision = durability_stage_retry::<u32>(255, StageOpenFailure::Collision);
        assert(next == StageRetry::Try(255u16) && final_collision is Exhausted); // checks durability_stage_retry_rule with fs_durability_rules_client::check_durability_stage_retry in fs_durability_rules::durability_entry_contract
        let permission = durability_stage_retry(0, StageOpenFailure::Other(12u32));
        assert(permission == StageRetry::Report(12u32));
    }
    pub fn check_durability_sync_target() {
        let regular = durability_sync_target(SyncTarget::File, true, false);
        let directory = durability_sync_target(SyncTarget::File, false, true);
        assert(regular && !directory); // checks durability_sync_target_rule with fs_durability_rules_client::check_durability_sync_target in fs_durability_rules::durability_entry_contract
    }

    pub fn check_durability_sync_order(remaining: usize) {
        let outermost = durability_sync_order(3);
        let done = durability_sync_order(0);
        assert(outermost == Some(2) && done.is_none()); // checks durability_sync_order_rule with fs_durability_rules_client::check_durability_sync_order in fs_durability_rules::durability_creation_contract
        let next = durability_sync_order(remaining);
        assert(next.is_some() ==> next.unwrap() < remaining);
    }

    pub fn check_directory_creation() {
        let mkdir = durability_directory_creation::<u8>(DirectoryProbe::Observed, None);
        let path = durability_directory_creation(DirectoryProbe::Missing, Some(17u8));
        let missing = durability_directory_creation::<u8>(DirectoryProbe::Missing, None);
        assert(mkdir is Create && path == DirectoryCreation::CollectParent(17u8) && missing is MissingParent); // checks durability_directory_creation_rule with fs_durability_rules_client::check_directory_creation in fs_durability_rules::durability_creation_contract
    }

    pub fn check_durability_file_only() {
        let single = durability_file_only(0);
        let batch = durability_file_only(1);
        assert(single && !batch); // checks durability_file_only_rule with fs_durability_rules_client::check_durability_file_only in fs_durability_rules::durability_creation_contract
    }

    pub fn check_observed_mount_identity() {
        assert((0u32 & 4096u32) == 0 && (4096u32 & 4096u32) != 0) by (bit_vector);
        let device = observed_mount_identity(MountEvidence::Device(7));
        let absent = observed_mount_identity(MountEvidence::MountId { mask: 0, id: 9 });
        let present = observed_mount_identity(MountEvidence::MountId { mask: 4096, id: 9 });
        assert(device == Some(7) && absent.is_none() && present == Some(9)); // checks observed_mount_identity_rule with fs_durability_rules_client::check_observed_mount_identity in fs_durability_rules::durability_creation_contract
    }
}
