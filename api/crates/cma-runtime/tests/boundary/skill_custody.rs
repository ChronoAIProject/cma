use cma_runtime::skill_custody::*;

#[test]
fn directory_custody_boundaries() {
    assert!(same_device(13, 13));
    assert!(!same_device(13, 14));
    assert!(volume_directory(true, true, 13, 13));
    assert!(!volume_directory(true, false, 13, 13));
    assert!(!volume_directory(true, true, 13, 14));
    assert!(recorded_inode(17, 17));
    assert!(!recorded_inode(17, 18));
    assert!(held_directory((13, 17), (13, 17)));
    assert!(!held_directory((14, 17), (13, 17)));
    assert!(isolation_intact(Some((13, 17)), (13, 17)));
    assert!(!isolation_intact(None, (13, 17)));
    assert!(!isolation_intact(Some((14, 17)), (13, 17)));

    assert_eq!(pending_displacement(None), (false, None));
    assert_eq!(
        pending_displacement(Some((false, Some((13, 17))))),
        (true, Some((13, 17)))
    );
    assert_eq!(
        pending_displacement(Some((true, Some((13, 17))))),
        (true, None)
    );
    assert!(exchange_owned(Some((17, 17))));
    assert!(!exchange_owned(Some((17, 18))));
    assert!(!exchange_owned(None));
    assert!(state_volume("extract"));
    assert!(!state_volume("extract-old"));
    assert!(allocation_name("candidate", "candidate"));
    assert!(!allocation_name("candidate", "Candidate"));
    assert!(vacant_directory(0));
    assert!(!vacant_directory(1));

    assert!(stage_record(true, 1, 1024));
    assert!(!stage_record(true, 1, 1025));
    assert!(receipt_file(true, 1, 4096));
    assert!(!receipt_file(true, 2, 4096));
    assert!(!receipt_file(true, 1, 4097));
    assert!(missing_entry("file_not_found"));
    assert!(!missing_entry("file_not_found "));
    assert!(receipt_read(4096));
    assert!(!receipt_read(4097));
}
