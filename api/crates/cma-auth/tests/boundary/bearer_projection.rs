use cma_auth::custody_rules::{observe_bearer_clock, observe_bearer_fields};
use cma_types::StoreError;

#[test]
fn bearer_projection_preserves_text_bytes_and_times() {
    let fields = observe_bearer_fields(" issuer ", "é", b"credential", b"token", Some((17, 3)));
    assert!(fields.issuer_has_text && fields.subject_has_text);
    assert_eq!(fields.issuer_len, 8);
    assert_eq!(fields.subject_len, 2);
    assert_eq!(fields.credential, b"credential");
    assert_eq!(fields.token, b"token");
    assert_eq!(fields.expiry, Some((17, 3)));
    let blank = observe_bearer_fields(" \u{2003}", "\t", b"", b"", None);
    assert!(!blank.issuer_has_text && !blank.subject_has_text);
}

#[test]
fn bearer_clock_preserves_absence_and_rejects_pre_epoch() {
    assert!(matches!(observe_bearer_clock::<()>(None), Ok(None)));
    assert!(matches!(
        observe_bearer_clock::<()>(Some(Ok((17, 3)))),
        Ok(Some((17, 3)))
    ));
    assert!(matches!(
        observe_bearer_clock(Some(Err(()))),
        Err(StoreError::Malformed(detail)) if detail == "API bearer custody identity is invalid"
    ));
}
