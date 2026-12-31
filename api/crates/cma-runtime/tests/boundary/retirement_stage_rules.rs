use cma_runtime::retirement_stage_rules::*;

#[test]
fn retirement_artifact_contract() {
    assert!(artifact_directory_created(0));
    assert!(!artifact_directory_created(-1));
    assert!(retirement_private_directory(0o40700, 3, 3));
    assert!(!retirement_private_directory(0o40770, 3, 3));
    assert!(!retirement_private_directory(0o40700, 3, 4));
}

#[test]
fn retirement_stage_contract() {
    assert_eq!(stage_remaining_bytes(65_536, 65_536), Some(0));
    assert_eq!(stage_remaining_bytes(65_536, 65_537), None);
    assert_eq!(
        manifest_capacity_error(ManifestWriteError::FileTooLarge, u64::MAX),
        Some(18_446_744_073_709_551_616)
    );
    assert_eq!(manifest_capacity_error(ManifestWriteError::Other, 1024), None);
}
