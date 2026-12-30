use std::cell::RefCell;

use cma_core_store::conversation_admission::{
    enforce,
    rules::{
        commit_admission, execution_probe, fences_current, parent_authority, parent_read,
        ParentAuthority, ParentRead,
    },
};
use layer2_core::sandbox::store::SandboxStoreError;

#[test]
fn all_present_fences_must_confirm_authority() {
    assert!(fences_current(None, None, None));
    assert!(fences_current(Some(true), Some(true), Some(true)));
    assert!(!fences_current(Some(false), None, None));
    assert!(!fences_current(None, Some(false), None));
    assert!(!fences_current(None, None, Some(false)));
}

#[tokio::test]
async fn authorization_is_recorded_before_abort_and_lease_renewal_is_retryable() {
    for (current, claimed, sends, owner, expected, steps) in [
        (
            false,
            true,
            true,
            Some(false),
            Err(SandboxStoreError::Conflict),
            &["authorization", "abort"][..],
        ),
        (
            true,
            true,
            true,
            Some(false),
            Err(SandboxStoreError::Unavailable(
                "prompt dispatch requires a renewed lease".into(),
            )),
            &["abort"],
        ),
        (true, true, true, None, Ok(()), &[]),
        (true, true, false, Some(false), Ok(()), &[]),
        (true, false, true, Some(false), Ok(()), &[]),
    ] {
        let effects = RefCell::new(Vec::new());
        let result = enforce(
            commit_admission(current, claimed, sends, owner),
            || effects.borrow_mut().push("authorization"),
            || async { effects.borrow_mut().push("abort") },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(effects.into_inner(), steps);
    }
}

#[test]
fn execution_snapshot_requires_a_guarded_parent() {
    assert_eq!(execution_probe(Some("target"), true), Some("target"));
    assert_eq!(execution_probe(Some("target"), false), None);
    assert_eq!(execution_probe::<&str>(None, true), None);
}

#[test]
fn foreign_execution_snapshot_requires_direct_guarded_read() {
    assert_eq!(
        parent_read(None, Some(("sbx_scan", 41))),
        ParentRead::Absent
    );
    assert_eq!(
        parent_read(Some("sbx_guard"), Some(("sbx_scan", 41))),
        ParentRead::Read("sbx_guard")
    );
    assert_eq!(
        parent_read(Some("sbx_guard"), Some(("sbx_guard", 41))),
        ParentRead::Reuse(41)
    );
    assert_eq!(
        parent_read::<u64>(Some("sbx_guard"), None),
        ParentRead::Read("sbx_guard")
    );
}

#[test]
fn parent_authority_prefers_explicit_fences_before_personal_policy() {
    assert_eq!(
        parent_authority(Some(17), Some(23), true, false),
        ParentAuthority::Settings(17)
    );
    assert_eq!(
        parent_authority::<u64, _>(None, Some(23), true, true),
        ParentAuthority::Execution(23)
    );
    assert_eq!(
        parent_authority::<u64, u64>(None, None, true, false),
        ParentAuthority::PersonalOwner
    );
    assert_eq!(
        parent_authority::<u64, u64>(None, None, true, true),
        ParentAuthority::None
    );
    assert_eq!(
        parent_authority::<u64, u64>(None, None, false, false),
        ParentAuthority::None
    );
}
