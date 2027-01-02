verus! {

pub open spec fn retention_due_rule(expires_at: u64, now: u64, due: bool) -> bool {
    due == (now >= expires_at)
}

pub(crate) open spec fn backup_counter_successor_rule(value: u64, next: Option<u64>) -> bool {
    match next {
        Some(successor) => (value as int) < (i64::MAX as int) && successor as int - value as int == 1,
        None => (value as int) >= (i64::MAX as int),
    }
}

pub(crate) open spec fn backup_claim_authority_rule(
    eligible: bool, restore_pins: u32, previous_live: bool, next_fence: u64, lease_fence: u64,
    allowed: bool,
) -> bool {
    allowed == (eligible && next_fence == lease_fence && !previous_live && restore_pins == 0)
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

#[path = "backup_retention_review_client.rs"]
mod backup_retention_review_client;
