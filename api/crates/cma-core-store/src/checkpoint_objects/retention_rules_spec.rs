verus! {

pub open spec fn checkpoint_archive_scope_rule(
    stored_sandbox: &str, stored_reference: &str, sandbox: &str, reference: &str, valid: bool,
) -> bool {
    valid == (stored_sandbox@ == sandbox@ && stored_reference@ == reference@)
}

pub open spec fn checkpoint_archive_eviction_rule(
    stored: Option<CheckpointArchiveEvidence<'_>>, sandbox: &str, reference: &str, sha256: &str,
    decision: CheckpointArchiveEviction<'_>,
) -> bool {
    match stored {
        None => decision matches CheckpointArchiveEviction::Absent,
        Some(row) => if row.sandbox_id@ == sandbox@
            && row.object_reference@ == reference@
            && row.sha256@ == sha256@
        {
            decision matches CheckpointArchiveEviction::Retire(change)
                && change.id@ == row.id@
                && change.from@ == "published"@
                && change.to@ == "deleting"@
        } else {
            decision matches CheckpointArchiveEviction::Foreign
        },
    }
}

pub open spec fn checkpoint_archive_retired_rule(matched: u64, valid: bool) -> bool {
    valid == (matched == 1)
}

}
