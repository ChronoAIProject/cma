use cma_runtime::skill_recovery::*;

#[test]
fn skill_recovery_boundaries() {
    assert_eq!(predecessor_origin(Err(()), None), Recovery::Conflict);
    assert_eq!(predecessor_origin(Ok(None), None), Recovery::Unrecorded);
    assert_eq!(predecessor_origin(Ok(Some((false, false, false, true))), None), Recovery::Current);
    assert!(!legacy_search(true, None));
    assert!(!reclaim_permitted(true, Some(2)));
    assert!(!retired_source(true, Some(()), true, true));
    assert!(!extraction_queued(true, Some(false)));
    assert!(extraction_queued(false, None));
    assert!(!settled_empty(Some(1)));
    assert_eq!(legacy_search(false, Some(false)), true);
    assert_eq!(legacy_search(false, None), false);
    assert_eq!(predecessor_origin(Ok(Some((false,false,false,false))), Some(())), Recovery::Recorded);
    assert_eq!(predecessor_origin(Ok(None), Some(())), Recovery::Conflict);
    assert_eq!(probe_unrecorded(1), true);
    assert_eq!(probe_unrecorded(0), false);
    assert_eq!(reclaim_permitted(false, Some(2)), true);
    assert_eq!(reclaim_permitted(false, None), false);
    assert_eq!(stage_width(2), true);
    assert_eq!(stage_width(1), false);
    assert_eq!(stage_member("previous"), true);
    assert_eq!(stage_member("newer"), false);
    assert_eq!(resume_isolation(true, None), true);
    assert_eq!(resume_isolation(true, Some(())), false);
    assert_eq!(new_isolation(None, Some(())), true);
    assert_eq!(new_isolation(Some(()), Some(())), false);
    assert_eq!(isolation_commit(false, Some(())), true);
    assert_eq!(isolation_commit(false, None), false);
    assert_eq!(retired_source(false, None, true, true), true);
    assert_eq!(retired_source(false, None, true, false), false);
    assert_eq!(settled_empty(Some(0)), true);
    assert_eq!(settled_empty(None), false);
    assert_eq!(extraction_queued(true, Some(true)), true);
    assert_eq!(extraction_queued(true, None), false);
    assert_eq!(unlinked(0), true);
    assert_eq!(unlinked(-1), false);
    assert_eq!(allocation_retry(Some(17), 17), true);
    assert_eq!(allocation_retry(Some(13), 17), false);
}
