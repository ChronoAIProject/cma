verus! {

pub open spec fn retention_due_rule(expires_at: u64, now: u64, due: bool) -> bool {
    due == (now >= expires_at)
}

pub open spec fn orphan_disposition_rule(
    catalog: OrphanCatalogStatus, tombstoned: bool, complete: bool,
    decision: HomeBackupOrphanDecision,
) -> bool {
    match decision {
        HomeBackupOrphanDecision::AdmitDeletion => tombstoned || catalog is Deleting,
        HomeBackupOrphanDecision::Catalogued => !tombstoned && catalog is Recorded,
        HomeBackupOrphanDecision::AwaitEvidence => !tombstoned && catalog is Missing && !complete,
        HomeBackupOrphanDecision::ImportByCreationTime => !tombstoned && catalog is Missing && complete,
    }
}

} // verus!
