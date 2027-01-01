verus! {

pub open spec fn checkpoint_archive_held_rule(pending: Option<bool>, held: bool) -> bool {
    held == (pending == Some(true))
}

pub open spec fn checkpoint_cleanup_start_rule(
    pending: Option<bool>, state: u8, id: &str, claim: Option<CheckpointCleanupClaim<'_>>,
) -> bool {
    match claim {
        None => pending == Some(true) || state == CHECKPOINT_ARCHIVE_PUBLISHED,
        Some(claim) => {
            &&& pending != Some(true) && state != CHECKPOINT_ARCHIVE_PUBLISHED
            &&& claim.id@ == id@
            &&& claim.from@[0]@ == "uploading"@ && claim.from@[1]@ == "deleting"@
            &&& claim.to@ == "deleting"@
        },
    }
}

pub open spec fn checkpoint_retirement_allowed_rule(sandbox: RetiredSandbox<'_>, requested: &str, allowed: bool) -> bool {
    allowed == {
        &&& !sandbox.archive_pending
        &&& sandbox.id@ == requested@
        &&& sandbox.status is Retired
        &&& !sandbox.runtime
        &&& !sandbox.provision
        &&& sandbox.operation matches Some(kind) ==> kind is RetireSandbox
        &&& !sandbox.capture
    }
}

pub open spec fn checkpoint_cleanup_end_rule(snapshot: bool, confirmed: bool, permanent: bool, end: CheckpointCleanupEnd) -> bool {
    match end {
        CheckpointCleanupEnd::Fence => snapshot || (!confirmed && !permanent),
        CheckpointCleanupEnd::Remove => !snapshot && (confirmed || permanent),
    }
}

pub open spec fn checkpoint_fence_settles_rule(retained: bool, permanent: bool, settles: bool) -> bool {
    settles == (retained && permanent)
}

pub open spec fn checkpoint_sandbox_retirement_rule(change: SandboxArchiveRetirement) -> bool {
    &&& change.receipt@ == "shared_receipt"@
    &&& change.published@ == "published"@
    &&& change.uploading@ == "uploading"@
    &&& change.to@ == "deleting"@
}

pub open spec fn checkpoint_archive_page_rule(page: CheckpointArchivePage) -> bool {
    &&& page.order@[0].0@ == "cleanup_after"@ && page.order@[0].1 == 1
    &&& page.order@[1].0@ == "_id"@ && page.order@[1].1 == 1
    &&& page.limit == 64
}

pub open spec fn due_checkpoint_cleanup_rule<T>(now: T, due: DueCheckpointCleanup<T>) -> bool {
    &&& due.states@[0]@ == "uploading"@ && due.states@[1]@ == "deleting"@
    &&& due.comparison@ == "$lte"@
    &&& due.through == now
}

pub open spec fn checkpoint_purge_owner_rule(stored: &str, sandbox: &str, own: bool) -> bool {
    own == (stored@ == sandbox@)
}

pub open spec fn checkpoint_purge_complete_rule(manifest_left: bool, complete: bool) -> bool {
    complete == !manifest_left
}

}
