use crate::filesystem_rules::path_window;
use vstd::prelude::*;

verus! {
    pub open spec fn durability_mount_rule(mask: u32, mount: u64, result: Option<u64>) -> bool {
        result == if (mask & 4096u32) != 0 { Some(mount) } else { None }
    }

    pub open spec fn sync_new_entry_rule(existed: bool, result: bool) -> bool {
        result != existed
    }

    pub open spec fn durability_tree_rule(root: bool, directory: bool, regular: bool, symlink: bool, result: TreeEntry) -> bool {
        &&& (result == TreeEntry::File <==> !symlink && regular && (root || !directory))
        &&& (result == TreeEntry::Directory <==> !symlink && directory && (!root || !regular))
        &&& (result == TreeEntry::IgnoreSymlink <==> !root && symlink)
        &&& (result == TreeEntry::Refuse <==> (root && symlink) || (!symlink && !directory && !regular))
    }

    pub open spec fn durability_sync_target_rule(target: SyncTarget, regular: bool, directory: bool, result: bool) -> bool {
        result <==> (target == SyncTarget::File && regular) || (target == SyncTarget::Directory && directory)
    }

    pub open spec fn durability_chunk_rule(items: usize, result: Option<usize>) -> bool {
        let workers: int = if items < 4 { items as int } else { 4 };
        &&& (result.is_none() <==> items <= 1)
        &&& (result.is_some() ==> 1 <= result.unwrap() <= items)
        &&& (result.is_some() ==> (result.unwrap() - 1) * workers < items
            && items <= result.unwrap() * workers)
    }

    pub open spec fn durability_worker_failure_rule<E>(
        previous: Option<SyncFailure<E>>, observed: SyncWorker<E>, result: Option<SyncFailure<E>>,
    ) -> bool {
        &&& (previous.is_some() ==> result == previous)
        &&& (previous.is_none() && observed is Completed ==> result.is_none())
        &&& (previous.is_none() && observed is Panicked ==> result == Some(SyncFailure::Panicked))
        &&& match observed {
            SyncWorker::Failed(error) if previous.is_none() => result == Some(SyncFailure::Error(error)),
            _ => true,
        }
    }

    pub open spec fn durability_distinct_parents_rule(left: Seq<PathPart>, right: Seq<PathPart>, result: bool) -> bool {
        result <==> left.len() != right.len()
            || !path_window(left, 0, right, 0, left.len() as int)
    }

    pub open spec fn durability_parent_result_rule<E>(
        source: Result<(), E>, destination: Result<(), E>, result: Result<(), E>,
    ) -> bool {
        &&& (source.is_err() ==> result == source)
        &&& (source.is_ok() ==> result == destination)
    }

    pub open spec fn durable_rename_result_rule(status: i64, result: bool) -> bool {
        result <==> status == 0
    }

    pub open spec fn durability_stage_retry_rule<E>(index: u16, failure: StageOpenFailure<E>, result: StageRetry<E>) -> bool {
        &&& (result is Report <==> failure is Other)
        &&& match failure {
            StageOpenFailure::Other(error) => result == StageRetry::Report(error),
            _ => true,
        }
        &&& (result is Try <==> failure is Collision && index < 255)
        &&& match result {
            StageRetry::Try(next) => next == index + 1,
            _ => true,
        }
        &&& (result is Exhausted <==> failure is Collision && index >= 255)
    }

    pub open spec fn durability_sync_order_rule(cursor: usize, result: Option<usize>) -> bool {
        &&& (result.is_none() <==> cursor == 0)
        &&& (result.is_some() ==> result.unwrap() + 1 == cursor)
    }

    pub open spec fn durability_directory_creation_rule<P>(probe: DirectoryProbe, parent: Option<P>, result: DirectoryCreation<P>) -> bool {
        &&& (result is Create <==> probe is Observed)
        &&& (result is MissingParent <==> probe is Missing && parent.is_none())
        &&& match result {
            DirectoryCreation::CollectParent(actual) => probe is Missing && parent == Some(actual),
            _ => true,
        }
    }

    pub open spec fn durability_file_only_rule(directories: usize, result: bool) -> bool {
        result <==> directories == 0
    }

    pub open spec fn observed_mount_identity_rule(evidence: MountEvidence, result: Option<u64>) -> bool {
        match evidence {
            MountEvidence::MountId { mask, id } => durability_mount_rule(mask, id, result),
            MountEvidence::Device(device) => result == Some(device),
        }
    }
}
