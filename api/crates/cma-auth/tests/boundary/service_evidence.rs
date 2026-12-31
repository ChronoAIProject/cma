use cma_auth::service_evidence_rules::*;

#[test]
fn management_requires_the_bare_https_root() {
    assert!(management_root_is_allowed(
        "https", "/", "", None, None, None
    ));
    for (scheme, path, user, password, query, fragment) in [
        ("http", "/", "", None, None, None),
        ("https", "/other", "", None, None, None),
        ("https", "/", "user", None, None, None),
        ("https", "/", "", Some(""), None, None),
        ("https", "/", "", None, Some(""), None),
        ("https", "/", "", None, None, Some("")),
    ] {
        assert!(!management_root_is_allowed(
            scheme, path, user, password, query, fragment
        ));
    }
}

#[test]
fn provider_evidence_preserves_the_exact_size_limits() {
    for (count, allowed) in [(0, true), (100, true), (101, false)] {
        assert_eq!(service_evidence_is_bounded(count), allowed);
    }
    for (token, allowed) in [
        (String::new(), false),
        ("ø".repeat(32_768), true),
        ("ø".repeat(32_769), false),
    ] {
        assert_eq!(exchanged_token_is_bounded(&token), allowed);
    }
}

#[test]
fn issuer_and_requested_service_set_must_match() {
    assert!(evidence_issuer_matches(
        "https://issuer/",
        "https://issuer/"
    ));
    assert!(!evidence_issuer_matches(
        "https://issuer",
        "https://issuer/"
    ));
    assert!(exact_requested_services(
        &["drive", "mail"],
        &["drive", "mail"]
    ));
    assert!(!exact_requested_services(
        &["drive", "mail"],
        &["mail", "drive"]
    ));
    assert!(!exact_requested_services(&["drive", "mail"], &["drive"]));
    assert!(!exact_requested_services(&[], &[]));
}

#[test]
fn retirement_only_publishes_complete_coverage() {
    assert_eq!(
        retire_for_complete_services("original version", 0),
        Some("original version")
    );
    assert_eq!(retire_for_complete_services("original version", 1), None);
}

#[test]
fn expired_legacy_consent_is_distinct_from_live_legacy_consent() {
    assert_eq!(
        account_consent_evidence(ReportedGrant::Unsupported),
        AccountEvidence::Unsupported
    );
    assert_eq!(
        account_consent_evidence(ReportedGrant::Missing),
        AccountEvidence::NotGranted
    );
    for (live, legacy, whole, expected) in [
        (false, true, true, AccountEvidence::Expired),
        (false, false, false, AccountEvidence::Expired),
        (true, true, true, AccountEvidence::Unavailable),
        (true, false, true, AccountEvidence::Authorized),
        (true, false, false, AccountEvidence::Partial),
    ] {
        assert_eq!(
            account_consent_evidence(ReportedGrant::Listed {
                live,
                legacy,
                whole
            }),
            expected
        );
    }
}

#[test]
fn review_and_query_modes_use_the_original_scope() {
    assert!(reviewed_consent_matches(None, None));
    assert!(reviewed_consent_matches(Some("same"), Some("same")));
    assert!(!reviewed_consent_matches(Some("same"), None));
    assert!(!reviewed_consent_matches(Some("same"), Some("changed")));
    let default = consent_query_scope(None);
    assert_eq!(default.scope, "openid profile email roles proxy");
    assert!(!default.incremental);
    let incremental = consent_query_scope(Some("email proxy"));
    assert_eq!(incremental.scope, "email proxy");
    assert!(incremental.incremental);
    assert!(!retirement_requires_service_evidence(0));
    assert!(retirement_requires_service_evidence(1));
}

#[test]
fn redemption_only_falls_back_for_unsupported_consent() {
    use cma_auth::service_consent_rules::ConsentRead;
    assert!(matches!(
        redemption_evidence(&ConsentRead::<u8>::Available(None)),
        RedemptionEvidence::Absent
    ));
    assert!(matches!(
        redemption_evidence(&ConsentRead::<u8>::UnsupportedCredential),
        RedemptionEvidence::ConfirmedToken
    ));
    let grant = ConsentRead::Available(Some("retained consent"));
    assert!(
        matches!(redemption_evidence(&grant), RedemptionEvidence::Listed(value) if *value == "retained consent")
    );
}

#[test]
fn configured_provider_client_preserves_credentials_and_trims_only_trailing_slashes() {
    assert!(provider_client(None).is_none());
    for (raw, expected) in [
        ("", ""),
        ("/", ""),
        ("//", ""),
        ("https://example/", "https://example"),
        ("https://example/path///", "https://example/path"),
        ("https://example/ø", "https://example/ø"),
    ] {
        let actual = provider_client(Some(ProviderClient {
            base_url: raw,
            client_id: "original id",
            client_secret: "original secret",
        }))
        .unwrap();
        assert_eq!(&actual.client.base_url[..actual.base_end], expected);
        assert_eq!(actual.client.client_id, "original id");
        assert_eq!(actual.client.client_secret, "original secret");
    }
}

#[test]
fn retained_credential_and_discovery_keep_original_observations() {
    assert_eq!(
        credential_observation::<_, &str>(Ok("exact credential")),
        Some("exact credential")
    );
    assert_eq!(
        credential_observation::<&str, _>(Err("provider unavailable")),
        None
    );
    assert_eq!(
        discovery_endpoint_plan(
            &"https://browser.example/authorize",
            &"https://api.example/token",
            &"https://api.example/introspect",
            &"https://browser.example",
            &"https://api.example",
        ),
        [
            (
                &"https://browser.example/authorize",
                &"https://browser.example"
            ),
            (&"https://api.example/token", &"https://api.example"),
            (&"https://api.example/introspect", &"https://api.example"),
        ],
    );
}
