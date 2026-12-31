use cma_auth::auth::notification_credential::*;
use cma_types::resource_access::CredentialSource;

#[test]
fn only_mounted_inbox_methods_receive_evidence() {
    use NotificationRequest::{Read, Write};
    for (method, path, expected) in [
        ("GET", "/api/v1/notifications", Some(Read)),
        ("GET", "/api/v1/notifications/{id}", Some(Read)),
        ("PUT", "/api/v1/notifications/{id}/read", Some(Write)),
        ("POST", "/api/v1/notifications/read-all", Some(Write)),
        (
            "PUT",
            "/api/v1/notifications/{id}/presentation",
            Some(Write),
        ),
        ("HEAD", "/api/v1/notifications", None),
        ("GET", "/api/v1/notifications/", None),
        ("GET", "/api/v1/notifications/read-all", None),
        ("PUT", "/api/v1/notifications/actual-id/read", None),
        ("POST", "/api/v1/admin/notifications", None),
    ] {
        assert_eq!(notification_request(method, path), expected);
    }
}

#[test]
fn credential_class_uses_original_key_or_same_subject_browser() {
    use NotificationCredentialClass::{Browser, PersonalKey};
    use NotificationCredentialPlan::{Attach, RecheckBrowser, Refuse};
    use NotificationRequest::{Read, Write};
    let original = 7;
    let browser = Some(("subject", "subject", &original));
    let retained = CredentialSource::<u64>::Retained;
    let independent = CredentialSource::Independent {
        expires_at: Some(47u64),
    };
    let delegated = CredentialSource::Delegated {
        grant_digest: [0; 32],
    };
    let plan = |operation, source, bound, forwarded, key, proof, origin| {
        notification_credential_plan(
            operation, "subject", source, bound, forwarded, key, proof, origin,
        )
    };
    assert!(matches!(
        plan(Read, &retained, false, false, None, browser, false),
        Attach(Browser)
    ));
    assert!(matches!(
        plan(Write, &retained, false, false, None, browser, true),
        RecheckBrowser(proof) if std::ptr::eq(proof, &original)
    ));
    assert!(matches!(
        plan(
            Write,
            &independent,
            false,
            false,
            Some("key-id"),
            browser,
            false
        ),
        Attach(PersonalKey)
    ));
    for refused in [
        plan(Write, &retained, false, false, None, browser, false),
        plan(Read, &retained, true, false, None, browser, true),
        plan(Read, &retained, false, true, None, browser, true),
        plan(Read, &retained, false, false, None, None, true),
        plan(
            Read,
            &retained,
            false,
            false,
            None,
            Some(("other", "subject", &original)),
            true,
        ),
        plan(
            Read,
            &retained,
            false,
            false,
            None,
            Some(("subject", "other", &original)),
            true,
        ),
        plan(Write, &independent, false, false, None, browser, true),
        plan(
            Read,
            &delegated,
            false,
            false,
            Some("key-id"),
            browser,
            true,
        ),
    ] {
        assert!(matches!(refused, Refuse));
    }
}
