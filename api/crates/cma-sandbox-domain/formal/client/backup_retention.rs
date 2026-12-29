#![feature(proc_macro_hygiene)]

#[path = "../../src/backup_retention.rs"]
mod rules;

use rules::*;
use vstd::prelude::*;

verus! {

pub fn check_retention_due() {
    let too_early = retention_is_due(100, 99);
    let due = retention_is_due(100, 100);
    let overdue = retention_is_due(100, 101);
    assert(!too_early && due && overdue);
}

pub fn check_orphan_disposition() {
    let missing = orphan_disposition(OrphanCatalogStatus::Missing, false, false);
    let complete = orphan_disposition(OrphanCatalogStatus::Missing, false, true);
    let tombstoned = orphan_disposition(OrphanCatalogStatus::Missing, true, false);
    let recorded = orphan_disposition(OrphanCatalogStatus::Recorded, false, true);
    assert(missing is AwaitEvidence && complete is ImportByCreationTime
        && tombstoned is AdmitDeletion && recorded is Catalogued);
}

} // verus!
