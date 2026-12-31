use cma_auth::service_consent_rules::*;

#[test]
fn consent_selection_uses_the_actual_client_ids() {
    assert_eq!(
        select_client_consent(&[], "configured"),
        ClientConsent::Absent
    );
    assert_eq!(
        select_client_consent(&["configured-other", "Configured"], "configured"),
        ClientConsent::Absent,
    );
    assert_eq!(
        select_client_consent(&["foreign", "configured", "foreign"], "configured"),
        ClientConsent::Selected(1),
    );
    assert_eq!(
        select_client_consent(&["configured", "foreign", "configured"], "configured"),
        ClientConsent::Ambiguous {
            first: 0,
            second: 2
        },
    );
}

#[test]
fn consent_expiry_is_strict_and_preserves_parse_errors() {
    assert_eq!(consent_is_live(ConsentExpiry::Parsed(10), 9), Some(true));
    assert_eq!(consent_is_live(ConsentExpiry::Parsed(10), 10), Some(false));
    assert_eq!(consent_is_live(ConsentExpiry::Parsed(10), 11), Some(false));
    assert_eq!(consent_is_live(ConsentExpiry::Omitted, 10), Some(true));
    assert_eq!(consent_is_live(ConsentExpiry::Malformed, 10), None);
}

#[test]
fn live_consent_reports_an_exact_service_difference() {
    let ids = ["uuid-drive", "uuid-github", "uuid-drive"];
    assert!(!consent_list_contains(&[], "proxy"));
    assert!(!consent_list_contains(&["proxying"], "proxy"));
    assert!(consent_list_contains(&["proxy", "proxy"], "proxy"));
    let listed = LiveConsentScope {
        legacy_unrestricted: false,
        scope_words: &["profile", "proxy"],
        allow_all_services: false,
        allowed_service_ids: &["uuid-drive"],
    };
    assert_eq!(
        missing_service_mask(Some(&listed), &ids),
        Some(vec![false, true, false])
    );
    assert_eq!(
        missing_service_mask(None, &ids),
        Some(vec![true, true, true])
    );
    let legacy = LiveConsentScope {
        legacy_unrestricted: true,
        ..listed
    };
    assert_eq!(missing_service_mask(Some(&legacy), &ids), None);
    let wrong_scope = LiveConsentScope {
        legacy_unrestricted: false,
        scope_words: &["proxying"],
        ..legacy
    };
    assert_eq!(missing_service_mask(Some(&wrong_scope), &ids), None);
    let all = LiveConsentScope {
        scope_words: &["proxy"],
        allow_all_services: true,
        ..wrong_scope
    };
    assert_eq!(
        missing_service_mask(Some(&all), &ids),
        Some(vec![false, false, false])
    );
}

#[test]
fn consent_fallback_checks_http_and_the_full_nyxid_denial() {
    for (status, plan) in [
        (199, ConsentHttp::Unavailable),
        (200, ConsentHttp::Listing),
        (299, ConsentHttp::Listing),
        (300, ConsentHttp::Unavailable),
        (401, ConsentHttp::Unavailable),
        (403, ConsentHttp::InspectForbidden),
        (404, ConsentHttp::Unavailable),
    ] {
        assert_eq!(consent_http_plan(status), plan);
    }
    let error = Some("forbidden");
    let reason = Some("credential_type_unsupported");
    let credential = Some("oauth_client");
    assert!(consent_is_unsupported_client(
        error,
        Some(1002),
        reason,
        credential
    ));
    assert!(!consent_is_unsupported_client(
        error,
        Some(1003),
        reason,
        credential
    ));
    assert!(!consent_is_unsupported_client(
        error,
        Some(1002),
        None,
        credential
    ));
    assert!(!consent_is_unsupported_client(
        error,
        Some(1002),
        reason,
        Some("api_key")
    ));
}

#[test]
fn consent_provider_response_obeys_status_and_size_boundaries() {
    for (status, allowed) in [
        (199, false),
        (200, true),
        (299, true),
        (300, false),
        (403, false),
    ] {
        assert_eq!(consent_json_status(status), allowed);
    }
    assert!(consent_body_can_append(1_048_575, 1));
    assert!(consent_body_can_append(1_048_576, 0));
    assert!(!consent_body_can_append(1_048_576, 1));
    assert!(!consent_body_can_append(usize::MAX, 1));
}

#[test]
fn retirement_identity_and_timestamp_require_usable_input() {
    assert_eq!(
        retirement_fields(Some("grant"), Some("timestamp"), false),
        Some(("grant", "timestamp"))
    );
    assert_eq!(
        retirement_fields(Some("grant"), Some("timestamp"), true),
        None
    );
    assert_eq!(retirement_fields(None, Some("timestamp"), false), None);
    assert_eq!(retirement_fields(Some("grant"), None, false), None);

    for unavailable in [None, Some(i64::MIN), Some(-1), Some(0)] {
        assert_eq!(retirement_millis(unavailable), None);
    }
    assert_eq!(retirement_millis(Some(1)), Some(1));
    assert_eq!(retirement_millis(Some(i64::MAX)), Some(i64::MAX as u64));
}

#[test]
fn confirmed_grant_limits_and_coverage_use_the_observed_evidence() {
    let payload = "x".repeat(65_536);
    let large_payload = "x".repeat(65_537);
    assert_eq!(
        confirmed_grant_payload(Some("header"), Some(&payload), Some("sig"), None),
        Some(payload.as_str())
    );
    for (header, payload, signature, extra) in [
        (
            Some("header"),
            Some(large_payload.as_str()),
            Some("sig"),
            None,
        ),
        (Some(""), Some("payload"), Some("sig"), None),
        (Some("header"), Some("payload"), Some(""), None),
        (Some("header"), Some("payload"), Some("sig"), Some("")),
    ] {
        assert_eq!(
            confirmed_grant_payload(header, payload, signature, extra),
            None
        );
    }
    let ids = [7u128; 1025];
    let urls = ["resource"; 1025];
    assert_eq!(
        bounded_confirmed_grant(Some(&ids[..1024]), Some(&urls[..1024])),
        Some((&ids[..1024], &urls[..1024]))
    );
    assert_eq!(
        bounded_confirmed_grant(Some(&ids), Some(&urls[..1024])),
        None
    );
    assert_eq!(
        bounded_confirmed_grant(Some(&ids[..1024]), Some(&urls)),
        None
    );
    assert_eq!(
        bounded_confirmed_grant(Some(&ids[..1024]), None::<&[&str]>),
        None
    );

    assert!(confirmed_grant_covers_service(
        Some(7),
        "resource",
        &ids,
        &urls
    ));
    assert!(!confirmed_grant_covers_service(
        Some(8),
        "resource",
        &ids,
        &urls
    ));
    assert!(!confirmed_grant_covers_service(
        Some(7),
        "resource/",
        &ids,
        &urls
    ));
    assert!(!confirmed_grant_covers_service(
        None, "resource", &ids, &urls
    ));
}

#[test]
fn requested_and_incremental_consent_preserve_the_provider_variant() {
    assert_eq!(
        consent_for_services(&ConsentRead::Available(Some(42))),
        Some(&42)
    );
    assert_eq!(
        consent_for_services(&ConsentRead::<i32>::UnsupportedCredential),
        None
    );
    assert_eq!(
        incremental_consent_scope(&ConsentRead::Available(Some(("email proxy", true)))),
        Some("email proxy")
    );
    assert_eq!(
        incremental_consent_scope(&ConsentRead::Available(Some(("email proxy", false)))),
        None
    );
    assert_eq!(
        incremental_consent_scope(&ConsentRead::Available(None)),
        None
    );
    assert_eq!(
        incremental_consent_scope(&ConsentRead::UnsupportedCredential),
        Some("proxy")
    );
}

#[test]
fn consent_fields_require_all_service_ids_and_nonblank_scope() {
    assert!(consent_fields_are_valid(&[Some(7), Some(8)], "proxy"));
    assert!(consent_fields_are_valid(&[], "email"));
    assert!(!consent_fields_are_valid(&[Some(7), None], "proxy"));
    assert!(!consent_fields_are_valid(&[Some(7)], " \t\u{2003}"));
}

#[test]
fn endpoint_and_redirect_rules_bind_exact_origin_and_url_fields() {
    let origin = "https://example.com";
    let url = ProviderUrl {
        origin,
        username: "",
        password: None,
        query: None,
        fragment: None,
    };
    let wrong = ProviderUrl {
        query: Some(""),
        ..url
    };
    let opaque = ProviderUrl {
        origin: "null",
        ..url
    };
    assert!(provider_issuer_matches(
        Some("https://example.com/issuer"),
        "https://example.com/issuer"
    ));
    assert!(!provider_issuer_matches(
        Some("https://example.com"),
        "https://example.com/issuer"
    ));
    assert!(provider_url_is_pinned(&url, origin));
    assert!(!provider_url_is_pinned(&wrong, origin));
    assert!(!provider_url_is_pinned(&opaque, "null"));
    let callback = "/auth/service-authorization/callback";
    assert!(consent_redirect_is_allowed(
        "https",
        callback,
        &url,
        &[origin]
    ));
    assert!(!consent_redirect_is_allowed(
        "https",
        "/wrong",
        &url,
        &[origin]
    ));
    assert!(!consent_redirect_is_allowed(
        "http",
        callback,
        &url,
        &[origin]
    ));
    assert!(!consent_redirect_is_allowed(
        "https",
        callback,
        &url,
        &["https://example.com:443"]
    ));
}

#[test]
fn introspection_requires_exact_identity_and_a_future_expiry() {
    let identity = |active, sub, client, kind, issuer| {
        introspection_identity_matches(
            active, sub, "owner", client, "client", kind, issuer, "issuer",
        )
    };
    assert!(identity(
        true,
        Some("owner"),
        None,
        Some("access"),
        Some("issuer")
    ));
    assert!(identity(
        true,
        Some("owner"),
        Some("client"),
        Some("access"),
        Some("issuer")
    ));
    assert!(!identity(
        true,
        Some("owner"),
        Some("other"),
        Some("access"),
        Some("issuer")
    ));
    assert!(!identity(
        true,
        Some("other"),
        None,
        Some("access"),
        Some("issuer")
    ));
    assert!(!identity(
        true,
        Some("owner"),
        None,
        Some("refresh"),
        Some("issuer")
    ));
    assert!(!identity(
        true,
        Some("owner"),
        None,
        Some("access"),
        Some("other")
    ));
    assert!(!identity(
        false,
        Some("owner"),
        None,
        Some("access"),
        Some("issuer")
    ));
    assert!(introspection_is_current(Some(100), Some(99)));
    assert!(!introspection_is_current(Some(100), Some(100)));
    assert!(!introspection_is_current(None, Some(99)));
    assert!(!introspection_is_current(Some(100), None));
}

#[test]
fn provider_service_route_preserves_unique_selection_and_exact_proxy_uri() {
    let rows = [
        ProviderServiceKey {
            id: "uuid",
            slug: "drive",
        },
        ProviderServiceKey {
            id: "other",
            slug: "mail",
        },
    ];
    assert_eq!(select_provider_service(&rows, "drive"), Some(0));
    assert_eq!(select_provider_service(&rows, "uuid"), Some(0));
    assert_eq!(select_provider_service(&rows, "missing"), None);
    assert_eq!(
        select_provider_service(
            &[
                ProviderServiceKey {
                    id: "drive",
                    slug: "mail"
                },
                ProviderServiceKey {
                    id: "uuid",
                    slug: "drive"
                }
            ],
            "drive"
        ),
        None
    );
    let origin = "https://example.com";
    let url = ProviderUrl {
        origin,
        username: "",
        password: None,
        query: None,
        fragment: None,
    };
    let uri = "https://example.com/api/v1/proxy/s/drive";
    assert!(provider_service_is_routable(
        true,
        None,
        Some(7),
        &url,
        origin,
        "drive",
        uri
    ));
    assert!(!provider_service_is_routable(
        true,
        Some(false),
        Some(7),
        &url,
        origin,
        "drive",
        uri
    ));
    assert!(!provider_service_is_routable(
        true,
        Some(true),
        None,
        &url,
        origin,
        "drive",
        uri
    ));
    assert!(!provider_service_is_routable(
        true,
        None,
        Some(7),
        &url,
        origin,
        "mail",
        uri
    ));
    assert!(!provider_service_is_routable(
        true,
        None,
        Some(7),
        &url,
        origin,
        "drive",
        "https://example.com/api/v1/proxy/s/%64rive"
    ));
    assert!(exact_proxy_resource(
        uri.as_bytes(),
        origin.as_bytes(),
        b"drive"
    ));
    assert!(!exact_proxy_resource(
        b"https://example.com/api/v1/proxy/s/drive/x",
        origin.as_bytes(),
        b"drive"
    ));
}
