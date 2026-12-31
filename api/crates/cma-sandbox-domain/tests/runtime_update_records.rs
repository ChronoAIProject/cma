use cma_sandbox_domain::runtime_update_records::valid_version;

#[test]
fn retained_versions_preserve_the_legacy_text_bound() {
    assert!(valid_version(" v "));
    assert!(valid_version(&"é".repeat(256)));
    assert!(!valid_version(&"é".repeat(257)));
    for invalid in ["", "\u{2003}", "v\n1", "v\u{0085}1"] {
        assert!(!valid_version(invalid));
    }
}

#[test]
fn terminal_requests_require_consistent_evidence() {
    use cma_sandbox_domain::runtime_update_records::{SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState};
    use cma_sandbox_domain::typed_failure::TypedFailure;

    let at = "1970-01-01T00:00:01Z";
    let request = SandboxRuntimeUpdateRequest {
        target_version: "version".into(), requested_at: at.into(), automatic: false,
        started_at: Some(at.into()), completed_at: None, failed_at: None, failure: None, retained_transition: None,
    };
    let state = |request| SandboxRuntimeUpdateState {
        checked_at: at.into(), observed_version: "version".into(), request: Some(request),
    };
    assert!(!request.is_terminal());
    assert!(state(request.clone()).validate().is_ok());
    let mut completed = request.clone();
    completed.completed_at = Some(at.into());
    assert!(completed.is_terminal());
    assert!(state(completed.clone()).validate().is_ok());
    completed.failed_at = Some(at.into());
    assert!(state(completed).validate().is_err());
    let mut failed = request;
    failed.failed_at = Some(at.into());
    assert!(failed.is_terminal());
    assert!(state(failed.clone()).validate().is_err());
    failed.failure = Some(TypedFailure { class: "failed".into(), detail: "runtime".into() });
    assert!(state(failed.clone()).validate().is_ok());
    failed.started_at = None;
    assert!(state(failed.clone()).validate().is_err());
    failed.started_at = Some("invalid".into());
    assert!(state(failed).validate().is_err());
}
