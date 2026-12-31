use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::fs_durability_rules::*;

#[test]
fn durability_creation_contract() {
    assert_eq!(durability_sync_order(0), None);
    assert_eq!(durability_sync_order(1), Some(0));
    assert_eq!(durability_sync_order(5), Some(4));
    assert!(matches!(
        durability_directory_creation(DirectoryProbe::Missing, Some("/home")),
        DirectoryCreation::CollectParent("/home"),
    ));
    assert!(matches!(
        durability_directory_creation::<&str>(DirectoryProbe::Missing, None),
        DirectoryCreation::MissingParent,
    ));
    assert!(matches!(
        durability_directory_creation(DirectoryProbe::Observed, Some("/home")),
        DirectoryCreation::Create,
    ));
    assert!(durability_file_only(0));
    assert!(!durability_file_only(1));
    assert_eq!(observed_mount_identity(MountEvidence::Device(7)), Some(7));
    assert_eq!(
        observed_mount_identity(MountEvidence::MountId { mask: 0, id: 9 }),
        None,
    );
    assert_eq!(
        observed_mount_identity(MountEvidence::MountId { mask: 4096, id: 9 }),
        Some(9),
    );
}

#[test]
fn durability_entry_contract() {
    assert_eq!(durability_mount(0x1000, 123), Some(123));
    assert_eq!(durability_mount(0x1800, 0), Some(0));
    assert_eq!(durability_mount(0x0800, 123), None);
    assert!(sync_new_entry(false));
    assert!(!sync_new_entry(true));
    assert_eq!(
        durability_tree_entry(true, false, true, false),
        TreeEntry::File
    );
    assert_eq!(
        durability_tree_entry(true, true, false, false),
        TreeEntry::Directory
    );
    assert_eq!(
        durability_tree_entry(false, false, false, true),
        TreeEntry::IgnoreSymlink
    );
    assert_eq!(
        durability_tree_entry(true, false, false, true),
        TreeEntry::Refuse
    );
    assert_eq!(
        durability_tree_entry(false, false, false, false),
        TreeEntry::Refuse
    );
    assert!(durability_sync_target(SyncTarget::File, true, false));
    assert!(!durability_sync_target(SyncTarget::File, false, true));
    assert!(durability_sync_target(SyncTarget::Directory, false, true));
    assert!(!durability_sync_target(SyncTarget::Directory, true, false));
    assert!(durable_rename_succeeded(0));
    assert!(!durable_rename_succeeded(-1));
    assert!(!durable_rename_succeeded(1));
    assert!(matches!(
        durability_stage_retry::<u32>(254, StageOpenFailure::Collision),
        StageRetry::Try(255),
    ));
    assert!(matches!(
        durability_stage_retry::<u32>(255, StageOpenFailure::Collision),
        StageRetry::Exhausted,
    ));
    assert!(matches!(
        durability_stage_retry(0, StageOpenFailure::Other(12u32)),
        StageRetry::Report(12),
    ));
}

#[test]
fn durability_sync_contract() {
    assert_eq!(durability_chunk_size(0), None);
    assert_eq!(durability_chunk_size(1), None);
    assert_eq!(durability_chunk_size(2), Some(1));
    assert_eq!(durability_chunk_size(4), Some(1));
    assert_eq!(durability_chunk_size(5), Some(2));
    assert_eq!(durability_chunk_size(9), Some(3));
    assert_eq!(durability_chunk_size(4_294_967_295), Some(1_073_741_824));
    assert!(matches!(
        durability_worker_failure::<u32>(None, SyncWorker::Completed),
        None,
    ));
    assert!(matches!(
        durability_worker_failure::<u32>(None, SyncWorker::Panicked),
        Some(SyncFailure::Panicked),
    ));
    assert!(matches!(
        durability_worker_failure(Some(SyncFailure::Error(39u32)), SyncWorker::Failed(41)),
        Some(SyncFailure::Error(39)),
    ));
    assert!(matches!(
        durability_worker_failure(Some(SyncFailure::Panicked), SyncWorker::Failed(41u32)),
        Some(SyncFailure::Panicked),
    ));
    let left = [PathPart::Root, PathPart::Normal(b"left")];
    let right = [PathPart::Root, PathPart::Normal(b"right")];
    assert!(!durability_distinct_parents(&left, &left));
    assert!(durability_distinct_parents(&left, &right));
    assert!(durability_distinct_parents(&left, &right[..1]));
    assert_eq!(durability_parent_result(Err(39u32), Err(41u32)), Err(39));
    assert_eq!(durability_parent_result(Ok(()), Err(41u32)), Err(41));
    assert_eq!(durability_parent_result::<u32>(Ok(()), Ok(())), Ok(()));
}
