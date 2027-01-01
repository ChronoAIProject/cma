use cma_sandbox_domain::backup_retention::*;
use vstd::prelude::*;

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

pub fn check_backup_counter_successor(value: u64) {
    let next = backup_counter_successor(value);
    assert(next is Some <==> value < i64::MAX as u64);
    assert(next is Some ==> next->0 as int == value as int + 1); // checks backup_counter_successor_rule as backup-counter with check_backup_counter_successor in backup_counter_successor_refuses_past_the_signed_store_bound
    let last = backup_counter_successor(9_223_372_036_854_775_806);
    let exhausted = backup_counter_successor(9_223_372_036_854_775_807);
    assert(last == Some(9_223_372_036_854_775_807u64) && exhausted is None);
}

pub fn check_backup_claim_authority(
    eligible: bool, restore_pins: u32, previous_live: bool, next_fence: u64, lease_fence: u64,
) {
    let claim = backup_claim_authority(eligible, restore_pins, previous_live, next_fence, lease_fence);
    assert(claim <==> eligible && restore_pins == 0 && !previous_live && next_fence == lease_fence);
    let admissible = backup_claim_authority(true, 0, false, 8, 8);
    assert(admissible); // checks backup_claim_authority_rule as backup-claim-authority with check_backup_claim_authority in home_backup_cases::deletion_claim_refusal_precedence_and_independent_counter_limits
    let live = backup_claim_authority(true, 0, true, 8, 8);
    let wrong_fence = backup_claim_authority(true, 0, false, 8, 7);
    let pinned = backup_claim_authority(true, 1, false, 8, 8);
    assert(!live && !wrong_fence && !pinned);
}

} // verus!
