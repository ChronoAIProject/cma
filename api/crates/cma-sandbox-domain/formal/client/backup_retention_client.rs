use cma_sandbox_domain::backup_retention::*;

verus! {

pub fn check_retention_due(deadline: u64, now: u64) {
    let due = retention_is_due(deadline, now);
    assert(due ==> now >= deadline);
    let too_early = retention_is_due(100, 99);
    let due = retention_is_due(100, 100);
    let overdue = retention_is_due(100, 101);
    assert(!too_early && due && overdue); // checks retention_due_rule as backup-retention with check_retention_due in backup_expiry_uses_an_inclusive_deadline
}

pub fn check_orphan_disposition(catalog: OrphanCatalogStatus, tombstoned: bool, complete: bool) {
    let result = orphan_disposition(catalog, tombstoned, complete);
    assert(result is ImportByCreationTime ==> complete && catalog is Missing && !tombstoned);
    let missing = orphan_disposition(OrphanCatalogStatus::Missing, false, false);
    let complete = orphan_disposition(OrphanCatalogStatus::Missing, false, true);
    let tombstoned = orphan_disposition(OrphanCatalogStatus::Missing, true, false);
    let recorded = orphan_disposition(OrphanCatalogStatus::Recorded, false, true);
    assert(missing is AwaitEvidence && complete is ImportByCreationTime && tombstoned is AdmitDeletion && recorded is Catalogued); // checks orphan_disposition_rule as orphan-disposition with check_orphan_disposition in orphan_import_needs_complete_evidence_and_preserves_existing_authority
}

} // verus!
