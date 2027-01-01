use cma_core_store::workspace_admission_retry::{exhausted, rules::admission_retry_delay};
use layer2_core::sandbox::store::SandboxStoreError;

#[test]
fn admission_retry_delay_has_the_original_cap() {
    for (attempt, millis) in [
        (0, None),
        (1, Some(1)),
        (2, Some(2)),
        (3, Some(4)),
        (4, Some(8)),
        (5, Some(16)),
        (6, Some(32)),
        (65, Some(32)),
        (usize::MAX, Some(32)),
    ] {
        assert_eq!(admission_retry_delay(attempt), millis);
    }
}

#[test]
fn admission_retry_keeps_the_original_driver_detail() {
    assert_eq!(
        exhausted("workspace admission", None),
        SandboxStoreError::Unavailable(
            "workspace admission exhausted its retry budget: no driver result".into()
        ),
    );
    assert_eq!(
        exhausted("workspace admission", Some(String::new())),
        SandboxStoreError::Unavailable("workspace admission exhausted its retry budget: ".into()),
    );
    assert_eq!(
        exhausted("workspace removal admission", Some("write conflict".into())),
        SandboxStoreError::Unavailable(
            "workspace removal admission exhausted its retry budget: write conflict".into()
        ),
    );
}
