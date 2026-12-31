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

#[test]
fn subject_fencing_keeps_counters_lease_and_epoch_boundary() {
    use cma_auth::fencing::observe_subject_fencing;

    let no_lease = observe_subject_fencing("id", 11, 7, None, true);
    assert!(no_lease.incarnation_has_text);
    assert_eq!((no_lease.revision, no_lease.token_generation), (11, 7));
    assert!(no_lease.refresh_lease.is_none());
    for (since_epoch, after_epoch) in [
        (None, false),
        (Some((0, 0)), false),
        (Some((0, 1)), true),
        (Some((1, 0)), true),
    ] {
        let facts = observe_subject_fencing(" \u{2003}", 11, 7, Some(("holder", since_epoch)), false);
        assert!(!facts.incarnation_has_text);
        let lease = facts.refresh_lease.expect("original lease");
        assert!(lease.holder_has_text);
        assert_eq!(lease.after_epoch, after_epoch);
        assert!(!lease.has_tokens);
    }
}

#[test]
fn proxy_grant_fields_use_the_original_utf8_byte_lengths() {
    use cma_auth::custody_rules::proxy_grant_fields_allow_digest;

    let issuer = "é".repeat(1024);
    let subject = "é".repeat(128);
    assert!(proxy_grant_fields_allow_digest(&issuer, "s", "a", &subject, "generation"));
    assert!(!proxy_grant_fields_allow_digest(&issuer, "s", "a", "", "generation"));
    assert!(!proxy_grant_fields_allow_digest(
        &issuer, "s", "a", &format!("{subject}x"), "generation"
    ));
    assert!(!proxy_grant_fields_allow_digest(
        &format!("{issuer}x"), "s", "a", &subject, "generation"
    ));
}
