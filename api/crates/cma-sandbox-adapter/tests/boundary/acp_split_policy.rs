use cma_sandbox_adapter::hosted_acp_split_policy::split_storage_required;

#[test]
fn preserves_original_split_admission() {
    assert!(split_storage_required(true));
    assert!(!split_storage_required(false));
}
