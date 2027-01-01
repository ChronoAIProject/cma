use cma_operation_runner::agent_ownership::{
    member_admission::{AdmittedOpenError, MemberWriteError},
    member_session_rules::{
        member_update_retries, missing_member_permit, open_refusal, session_is_admitted, OpenRefusal,
    OpenWait,
    },
};

#[derive(Debug, PartialEq)]
enum StoreError {
    Conflict,
    Unavailable(String),
}

impl MemberWriteError for StoreError {
    fn conflict() -> Self {
        Self::Conflict
    }

    fn unavailable(reason: String) -> Self {
        Self::Unavailable(reason)
    }
}

#[test]
fn a_refused_session_keeps_its_cause() {
    let timeout = "member write admission deadline exceeded";
    assert_eq!(
        AdmittedOpenError::Timeout.into_store::<StoreError>(),
        StoreError::Unavailable(timeout.into())
    );
    assert_eq!(
        AdmittedOpenError::Timeout.into_conflict::<StoreError>(),
        StoreError::Conflict
    );
    for wait in [OpenWait::Unavailable, OpenWait::Conflict] {
        assert_eq!(
            open_refusal(wait, Some("driver".into())),
            OpenRefusal::Driver("driver".into())
        );
    }
    let text = mongodb::error::Error::custom("lost").to_string();
    let driver = || AdmittedOpenError::Driver(mongodb::error::Error::custom("lost"));
    assert_eq!(
        driver().into_store::<StoreError>(),
        StoreError::Unavailable(text.clone())
    );
    assert_eq!(
        driver().into_conflict::<StoreError>(),
        StoreError::Unavailable(text)
    );
}

#[test]
fn a_session_is_admitted_only_with_a_permit() {
    assert!(!session_is_admitted(0));
    assert!(session_is_admitted(1));
    assert!(session_is_admitted(2));
}

#[test]
fn only_a_write_conflict_repeats_the_update() {
    assert!(member_update_retries(Some(112)));
    for code in [None, Some(0), Some(111), Some(113), Some(11_000), Some(251)] {
        assert!(!member_update_retries(code));
    }
}

#[test]
fn a_missing_permit_is_reported_only_when_required() {
    assert!(missing_member_permit(true, false));
    assert!(!missing_member_permit(true, true));
    assert!(!missing_member_permit(false, false));
    assert!(!missing_member_permit(false, true));
}
