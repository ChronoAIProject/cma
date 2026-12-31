use cma_runtime::skill_destination::*;

#[test]
fn skill_destination_boundaries() {
    use cma_runtime::filesystem_rules::PathPart;
    assert_eq!(resume_publication(false, Some(false)), true);
    assert_eq!(resume_publication(false, Some(true)), false);
    assert_eq!(pending_record(true, 1), true);
    assert_eq!(pending_record(true, 2), false);
    assert_eq!(marker_conflict(FileFault::Occupied), true);
    assert_eq!(marker_conflict(FileFault::Other), false);
    assert_eq!(pending_upgrade(Some(0)), true);
    assert_eq!(pending_upgrade(None), false);
    assert_eq!(commit_status(0), true);
    assert_eq!(commit_status(-1), false);
    assert_eq!(stage_sibling(Some(&[PathPart::Root]), Some(&[PathPart::Root])), true);
    assert_eq!(stage_sibling(None, Some(&[PathPart::Root])), false);
    assert_eq!(stage_absent(FileFault::Absent), true);
    assert_eq!(stage_absent(FileFault::Other), false);
    assert_eq!(stage_collision(FileFault::Occupied), true);
    assert_eq!(stage_collision(FileFault::Absent), false);
    assert_eq!(probe_allowed(Some("file_not_found")), true);
    assert_eq!(probe_allowed(Some("permission_denied")), false);
    assert_eq!(stage_root_ready(None), true);
    assert_eq!(stage_root_ready(Some(FileFault::Other)), false);
    assert_eq!(open_directory(0o40755, 0o170000, 0o40000), true);
    assert_eq!(open_directory(0o120777, 0o170000, 0o40000), false);
    assert_eq!(marker_expected(Some(()), Some("marker")), true);
    assert_eq!(marker_expected(Some(()), None), false);
    assert_eq!(held_child((7,8), (7,8)), true);
    assert_eq!(held_child((7,8), (6,8)), false);
    assert_eq!(archive_flags(true, 0, 32), 32i32);
    assert_eq!(archive_flags(false, 0, 32), 0i32);
}
