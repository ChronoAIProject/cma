use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::skill_destination::FileFault;
use cma_runtime::skill_exchange::*;

#[test]
fn skill_exchange_boundaries() {
    assert!(!exchange_identity(Some((7, 9)), None));
    assert!(exchange_identity(None, None));
    assert!(!failed_stage_cleanup(None, Some(FileFault::Absent)));
    assert!(!retry_exhausted(false, Some(true), Some((5,5))));
    assert!(!sealed_attempt(None, Some(false), 1, Some(false), None));
    assert!(!resume_unrecorded(None, Some(false), 1, None));
    assert!(!private_allocation(1, 1, 1));
    assert_eq!(journal_conflict(Some(false), Some(Ok(()))), true);
    assert_eq!(journal_conflict(Some(false), Some(Err(()))), false);
    assert_eq!(failed_stage_cleanup(Some(true), Some(FileFault::Absent)), true);
    assert_eq!(failed_stage_cleanup(Some(false), Some(FileFault::Other)), false);
    assert_eq!(retry_exhausted(true, Some(true), Some((5,5))), true);
    assert_eq!(retry_exhausted(true, Some(true), Some((4,5))), false);
    assert_eq!(exchange_identity(Some((3,4)), Some((8,4))), true);
    assert_eq!(exchange_identity(Some((3,4)), Some((3,5))), false);
    assert_eq!(allow_comparison_cleanup(Some((1,2)), Some("t")), true);
    assert_eq!(allow_comparison_cleanup(Some((1,2)), None), false);
    assert_eq!(sync_evidence_parent(None), true);
    assert_eq!(sync_evidence_parent(Some(FileFault::Occupied)), false);
    assert_eq!(resume_unrecorded(None, Some(false), 1, Some(true)), true);
    assert_eq!(resume_unrecorded(None, Some(false), 0, Some(true)), false);
    assert_eq!(sealed_attempt(Some(()), None, 1, None, None), true);
    assert_eq!(sealed_attempt(Some(()), None, 1, None, Some(())), false);
    assert_eq!(reclaim_recorded(Some(false)), true);
    assert_eq!(reclaim_recorded(None), false);
    assert_eq!(isolation_candidate(Some("file_not_found")), true);
    assert_eq!(isolation_candidate(None), false);
    assert_eq!(skip_current(&[], &[]), true);
    assert_eq!(skip_current(&[], &[PathPart::Root]), false);
    assert_eq!(private_allocation(1,1,0), true);
    assert_eq!(private_allocation(1,2,0), false);
    assert_eq!(attempt_gap(false, Some(())), true);
    assert_eq!(attempt_gap(false, None), false);
    assert_eq!(first_free_attempt(0, 1), true);
    assert_eq!(first_free_attempt(2, 4), false);
}
