use cma_auth::standing_rules::{
    account_standing_verdict, opening_standing_check, opening_standing_verdict, sole_post_auth_key,
    OpeningStandingCheck, StandingVerdict,
};

#[test]
fn opening_checks_preserve_precedence_and_exact_routes() {
    assert!(matches!(
        opening_standing_check(true, true, "GET", Some("/api/v1/sandboxes")),
        OpeningStandingCheck::CachedDenial
    ));
    for (method, path) in [
        ("GET", "/api/v1/sandboxes"),
        ("GET", "/api/v1/sandboxes/{id}"),
        ("GET", "/api/v1/workspaces/{id}"),
        ("GET", "/api/v1/agents"),
        ("GET", "/api/v1/agents/{id}/transcript"),
        (
            "GET",
            "/api/v2/agents/{agent_id}/responses/{response_id}/controls",
        ),
        ("GET", "/api/v2/responses/{response_id}"),
        ("GET", "/api/v2/responses/{response_id}/events"),
        ("GET", "/api/v2/responses/{response_id}/output"),
        ("GET", "/api/v2/agents/{agent_id}/queued-inputs"),
        ("GET", "/api/v1/agui/events"),
        ("POST", "/api/v1/agents/{id}/input"),
        ("POST", "/api/v1/agents/{id}/steer"),
        ("POST", "/api/v1/agents/{id}/interrupt"),
        ("POST", "/api/v1/agents/{id}/approvals/{request_id}"),
    ] {
        assert!(matches!(
            opening_standing_check(false, true, method, Some(path)),
            OpeningStandingCheck::OpeningRead
        ));
    }
    for (method, path) in [
        ("GET", None),
        ("GET", Some("/api/v1/sandboxes/")),
        ("HEAD", Some("/api/v1/sandboxes")),
        ("PUT", Some("/api/v1/agents/{id}/input")),
    ] {
        assert!(matches!(
            opening_standing_check(true, false, method, path),
            OpeningStandingCheck::AccountGate
        ));
    }
}

#[test]
fn unchecked_standing_is_unavailable() {
    assert!(matches!(
        account_standing_verdict(Some(false)),
        StandingVerdict::Allow
    ));
    assert!(matches!(
        account_standing_verdict(Some(true)),
        StandingVerdict::Erasing
    ));
    assert!(matches!(
        account_standing_verdict(None),
        StandingVerdict::Unavailable
    ));
}

#[test]
fn opening_evidence_preserves_each_read_result() {
    assert!(matches!(
        opening_standing_verdict(&Ok::<Option<u64>, u64>(Some(7))),
        StandingVerdict::Allow
    ));
    assert!(matches!(
        opening_standing_verdict(&Ok::<Option<u64>, u64>(None)),
        StandingVerdict::Erasing
    ));
    assert!(matches!(
        opening_standing_verdict(&Err::<Option<u64>, u64>(5)),
        StandingVerdict::Unavailable
    ));
}

#[test]
fn sole_post_auth_key_preserves_the_exact_bytes() {
    assert_eq!(
        sole_post_auth_key(Some(b"repeat!"), false),
        Some(b"repeat!".as_slice())
    );
    assert_eq!(sole_post_auth_key(Some(b"repeat!"), true), None);
    assert_eq!(sole_post_auth_key(Some(b"re peat"), false), None);
    assert_eq!(sole_post_auth_key(None, false), None);
}

#[test]
fn relay_dispatch_keeps_peer_and_request_bound_precedence() {
    use cma_auth::standing_rules::{relay_entry, RelayEntry};
    use cma_types::resource_access::CredentialSource;

    let retained = CredentialSource::<u64>::Retained;
    let bound = CredentialSource::RequestBoundRead { expires_at: 8u64 };
    let peer = 4u64;
    assert!(matches!(
        relay_entry(&bound, Some(&peer), false, true),
        RelayEntry::RecheckPeer(&4)
    ));
    assert!(matches!(
        relay_entry(&bound, Some(&peer), true, true),
        RelayEntry::Refuse
    ));
    assert!(matches!(
        relay_entry(&bound, None::<&u64>, false, true),
        RelayEntry::RequestBound
    ));
    assert!(matches!(
        relay_entry(&bound, None::<&u64>, true, true),
        RelayEntry::Refuse
    ));
    assert!(matches!(
        relay_entry(&retained, None::<&u64>, true, true),
        RelayEntry::RetainedProvider
    ));
    assert!(matches!(
        relay_entry(&retained, None::<&u64>, true, false),
        RelayEntry::ResolveFresh
    ));
}

#[test]
fn relay_authority_requires_the_exact_live_subject_and_grants() {
    use cma_auth::standing_rules::relay_authority_matches;
    use cma_types::Capability::{ManageOwnBots, UseOwnSandboxes};

    let expected = &[UseOwnSandboxes];
    assert!(relay_authority_matches(
        "subject",
        "subject",
        Some(expected),
        expected
    ));
    assert!(!relay_authority_matches(
        "subject", "subject", None, expected
    ));
    assert!(!relay_authority_matches(
        "other",
        "subject",
        Some(expected),
        expected
    ));
    assert!(!relay_authority_matches(
        "subject",
        "subject",
        Some(&[ManageOwnBots]),
        expected
    ));
    assert!(!relay_authority_matches(
        "subject",
        "subject",
        Some(&[UseOwnSandboxes, ManageOwnBots]),
        expected,
    ));
}

#[test]
fn peer_authority_requires_retained_source_and_the_exact_caller() {
    use cma_auth::standing_rules::relay_peer_authority_matches;
    use cma_types::{resource_access::CredentialSource, Capability};

    let retained = CredentialSource::<u64>::Retained;
    let bound = CredentialSource::<u64>::Binding;
    let capabilities = &[Capability::UseOwnSandboxes];
    assert!(relay_peer_authority_matches(
        &retained,
        "owner",
        "owner",
        capabilities,
        capabilities
    ));
    assert!(!relay_peer_authority_matches(
        &bound,
        "owner",
        "owner",
        capabilities,
        capabilities
    ));
    assert!(!relay_peer_authority_matches(
        &retained,
        "other",
        "owner",
        capabilities,
        capabilities
    ));
    assert!(!relay_peer_authority_matches(
        &retained,
        "owner",
        "owner",
        capabilities,
        &[]
    ));
}

#[test]
fn relay_store_read_keeps_presence_absence_and_the_original_error() {
    use cma_auth::standing_rules::{relay_read, RelayRead};

    assert!(matches!(
        relay_read(Ok::<_, u64>(Some(3))),
        RelayRead::Current(3)
    ));
    assert!(matches!(
        relay_read(Ok::<Option<u64>, u64>(None)),
        RelayRead::Missing
    ));
    assert!(matches!(
        relay_read(Err::<Option<u64>, _>(7)),
        RelayRead::Unavailable(7)
    ));
}

#[test]
fn relay_recheck_keeps_the_original_observations() {
    use cma_auth::standing_rules::{relay_recheck_plan, RelayRecheck};

    assert!(matches!(
        relay_recheck_plan(Some(&1), Some(&2), Some(&3)),
        RelayRecheck::Peer(&1)
    ));
    assert!(matches!(
        relay_recheck_plan(None::<&u32>, Some(&2), Some(&3)),
        RelayRecheck::Local {
            browser: Some(&2),
            verification: Some(&3)
        }
    ));
    assert!(matches!(
        relay_recheck_plan(None::<&u32>, None::<&u32>, Some(&3)),
        RelayRecheck::Local {
            browser: None,
            verification: Some(&3)
        }
    ));
}

#[test]
fn relay_distinguishes_a_confirmed_custody_change() {
    use cma_auth::standing_rules::{
        relay_custody_refusal, RelayCustodyFailure, RelayCustodyRefusal,
    };

    assert!(matches!(
        relay_custody_refusal(RelayCustodyFailure::Changed),
        RelayCustodyRefusal::Unauthorized
    ));
    for failure in [
        RelayCustodyFailure::PublicationChanged,
        RelayCustodyFailure::ConsumptionChanged,
        RelayCustodyFailure::StoreUnavailable,
    ] {
        assert!(matches!(
            relay_custody_refusal(failure),
            RelayCustodyRefusal::Unavailable
        ));
    }
}

#[test]
fn retained_request_receipt_requires_unambiguous_custody() {
    use cma_auth::standing_rules::retained_request_receipt;
    use cma_types::resource_access::CredentialSource;
    let retained = CredentialSource::<u64>::Retained;
    let independent = CredentialSource::<u64>::Independent { expires_at: None };
    assert_eq!(
        retained_request_receipt(&retained, Some("token"), &[17]),
        Some(&17)
    );
    assert_eq!(retained_request_receipt(&retained, None, &[17]), None);
    assert_eq!(
        retained_request_receipt(&independent, Some("token"), &[17]),
        None
    );
    assert_eq!(
        retained_request_receipt(&retained, Some("token"), &[] as &[u64]),
        None
    );
    assert_eq!(
        retained_request_receipt(&retained, Some("token"), &[17, 19]),
        None
    );
}

#[test]
fn request_evidence_keeps_any_original_receipt_or_standing_check() {
    use cma_auth::standing_rules::request_evidence_needed;
    let selections = [
        (None, None, None, None, None, false),
        (Some(&1), None, None, None, None, true),
        (None, Some(&2), None, None, None, true),
        (None, None, Some(&3), None, None, true),
        (None, None, None, Some(&4), None, true),
        (None, None, None, None, Some(&5), true),
    ];
    for (browser, bearer, retained, opening, deferred, expected) in selections {
        assert_eq!(
            request_evidence_needed(browser, bearer, retained, opening, deferred),
            expected
        );
    }
}

#[test]
fn browser_successor_keeps_the_original_custody_fence() {
    use cma_auth::standing_rules::browser_successor_allowed;
    assert!(browser_successor_allowed("a", "a", "old", "old", 13, 14));
    assert!(!browser_successor_allowed("a", "a", "old", "old", 13, 13));
    assert!(!browser_successor_allowed("a", "a", "old", "old", 13, 12));
    assert!(!browser_successor_allowed("a", "b", "old", "old", 13, 14));
    assert!(!browser_successor_allowed("a", "a", "old", "new", 13, 14));
}

#[test]
fn browser_tokens_require_nonblank_text_and_strict_expiry() {
    use cma_auth::standing_rules::browser_token_is_usable;
    assert!(browser_token_is_usable(" \u{2003}token ", Some(1)));
    assert!(!browser_token_is_usable(" \u{2003}\t", Some(1)));
    assert!(!browser_token_is_usable("", Some(1)));
    assert!(!browser_token_is_usable("token", Some(0)));
    assert!(!browser_token_is_usable("token", None));
}

#[test]
fn expired_browser_login_cleanup_requires_a_writable_request() {
    use cma_auth::standing_rules::{browser_login_start, BrowserLoginStart};

    for remaining in [None, Some(0)] {
        assert!(matches!(
            browser_login_start(remaining, true),
            BrowserLoginStart::Refuse
        ));
        assert!(matches!(
            browser_login_start(remaining, false),
            BrowserLoginStart::DeleteExpiredLogin
        ));
    }
    for read_only in [false, true] {
        assert!(matches!(
            browser_login_start(Some(1), read_only),
            BrowserLoginStart::ReadSubject
        ));
    }
}

#[test]
fn browser_custody_requires_the_original_token_and_fence() {
    use cma_auth::standing_rules::browser_custody_token;
    let original = ("subject", "incarnation", 8);
    for candidate in [
        ("other", "incarnation", 8),
        ("subject", "other", 8),
        ("subject", "incarnation", 9),
        ("subject", "incarnation", 7),
    ] {
        assert_eq!(
            browser_custody_token(original, candidate, "credential", Some(("credential", 23))),
            None
        );
    }
    assert_eq!(
        browser_custody_token(original, original, "credential", Some(("other", 23))),
        None
    );
    assert_eq!(
        browser_custody_token::<u64>(original, original, "credential", None),
        None
    );
    assert_eq!(
        browser_custody_token(original, original, "credential", Some(("credential", 23))),
        Some(23)
    );
}

#[test]
fn browser_custody_expiry_is_live_and_exact_when_requested() {
    use cma_auth::standing_rules::browser_custody_expiry;
    assert!(browser_custody_expiry(Some(19), Some(19), true));
    assert!(!browser_custody_expiry(Some(19), Some(20), true));
    assert!(browser_custody_expiry(Some(19), Some(20), false));
    assert!(!browser_custody_expiry(Some(0), Some(0), true));
    assert!(!browser_custody_expiry(None, None, false));
}

#[test]
fn browser_final_read_preserves_the_joined_custody_gate() {
    use cma_auth::standing_rules::browser_final_read;
    assert!(browser_final_read(None::<&u64>, None::<&u64>));
    assert!(browser_final_read(None::<&u64>, Some(&7)));
    assert!(browser_final_read(Some(&8), Some(&7)));
    assert!(!browser_final_read(Some(&8), None::<&u64>));
}

#[test]
fn browser_relay_publication_requires_the_original_slot_and_credential() {
    use cma_auth::standing_rules::browser_relay_slot;
    assert_eq!(browser_relay_slot(Some(7), Some("token")), Some(7));
    assert_eq!(browser_relay_slot(Some(7), None), None);
    assert_eq!(browser_relay_slot(None::<u64>, Some("token")), None);
}

#[test]
fn browser_retry_refuses_unchanged_consumption_and_keeps_publication_evidence() {
    use cma_auth::standing_rules::{browser_retry_path, BrowserRetryCause, BrowserRetryPath};
    for (custody, unchanged) in [(Some(Ok(())), true), (Some(Err(7)), false), (None, false)] {
        assert!(matches!(
            browser_retry_path(BrowserRetryCause::Publication, custody),
            BrowserRetryPath::Publication { unchanged: observed } if observed == unchanged
        ));
        assert!(matches!(
            browser_retry_path(BrowserRetryCause::Rotation, custody),
            BrowserRetryPath::Successor
        ));
        let path = browser_retry_path(BrowserRetryCause::Consumption, custody);
        assert_eq!(
            matches!(path, BrowserRetryPath::RefuseUnchangedConsumption),
            unchanged
        );
    }
}

#[test]
fn browser_retry_retains_live_result_or_original_store_error() {
    use cma_auth::standing_rules::{browser_retry_completion, BrowserRetryCompletion};
    assert!(matches!(
        browser_retry_completion(Ok::<_, u64>(Some(8)), Some(1)),
        BrowserRetryCompletion::Recovered(8)
    ));
    for remaining in [None, Some(0)] {
        assert!(matches!(
            browser_retry_completion(Ok::<_, u64>(Some(8)), remaining),
            BrowserRetryCompletion::RequireSignIn
        ));
    }
    assert!(matches!(
        browser_retry_completion(Ok::<Option<u64>, u64>(None), Some(1)),
        BrowserRetryCompletion::RequireSignIn
    ));
    assert!(matches!(
        browser_retry_completion(Err::<Option<u64>, _>(7), None),
        BrowserRetryCompletion::StoreError(7)
    ));
}

#[test]
fn browser_verification_preserves_the_result_and_retry_cause() {
    use cma_auth::standing_rules::{
        browser_verification_plan, BrowserRetryCause, BrowserVerificationError,
        BrowserVerificationPlan,
    };
    assert!(matches!(
        browser_verification_plan(Ok::<_, BrowserVerificationError<u64>>(8)),
        BrowserVerificationPlan::Verified(8)
    ));
    assert!(matches!(
        browser_verification_plan(Err::<u64, _>(BrowserVerificationError::Store(7))),
        BrowserVerificationPlan::StoreError(7)
    ));
    for (input, expected) in [
        (
            BrowserRetryCause::Rotation,
            "cma_browser_cookie_rotation_total",
        ),
        (
            BrowserRetryCause::Publication,
            "cma_browser_cookie_publication_recovery_total",
        ),
        (
            BrowserRetryCause::Consumption,
            "cma_browser_cookie_publication_recovery_total",
        ),
    ] {
        let observed =
            Err::<u64, BrowserVerificationError<u64>>(BrowserVerificationError::Retry(input));
        let BrowserVerificationPlan::Retry { cause, counter } = browser_verification_plan(observed)
        else {
            panic!("expected original retry");
        };
        assert_eq!(std::mem::discriminant(&cause), std::mem::discriminant(&input));
        assert_eq!(counter, expected);
    }
}

#[test]
fn browser_point_login_keeps_only_the_original_login() {
    use cma_auth::standing_rules::browser_point_login;
    assert_eq!(browser_point_login::<_, u64>(Some(17)), Some((17, None)));
    assert_eq!(browser_point_login::<u64, u64>(None), None);
}

#[test]
fn browser_subject_selection_retains_joined_absence_and_point_address() {
    use cma_auth::standing_rules::{browser_subject_read, BrowserSubjectRead};
    assert!(matches!(
        browser_subject_read(false, 7, Some(19)),
        BrowserSubjectRead::Lookup(7)
    ));
    assert!(matches!(
        browser_subject_read(true, 7, Some(19)),
        BrowserSubjectRead::UseJoined(Some(19))
    ));
    assert!(matches!(
        browser_subject_read::<_, u64>(true, 7, None),
        BrowserSubjectRead::UseJoined(None)
    ));
}

#[test]
fn browser_retry_releases_only_the_original_receipt() {
    use cma_auth::standing_rules::browser_retry_receipt;
    assert_eq!(browser_retry_receipt(Some((7, Some(17)))), Some((7, Some(17))));
    assert_eq!(browser_retry_receipt::<_, u64>(Some((7, None))), None);
    assert_eq!(browser_retry_receipt::<u64, u64>(None), None);
}

#[test]
fn browser_login_reader_uses_its_configured_path_and_original_address() {
    use cma_auth::standing_rules::{browser_login_read, BrowserLoginRead};
    assert!(matches!(browser_login_read(true, 17), BrowserLoginRead::Joined(17)));
    assert!(matches!(browser_login_read(false, 23), BrowserLoginRead::Point(23)));
}

#[test]
fn browser_refresh_checks_subject_before_planning_writes() {
    use cma_auth::standing_rules::{browser_refresh_plan, BrowserRefreshPlan};
    assert!(matches!(
        browser_refresh_plan("owner", "owner", false),
        BrowserRefreshPlan::RefreshThenVerify
    ));
    assert!(matches!(
        browser_refresh_plan("owner", "owner", true),
        BrowserRefreshPlan::VerifyCurrent
    ));
    for read_only in [true, false] {
        assert!(matches!(
            browser_refresh_plan("owner", "other", read_only),
            BrowserRefreshPlan::RejectSubject
        ));
    }
}

#[test]
fn browser_session_releases_the_original_request_and_receipt() {
    use cma_auth::standing_rules::{browser_session_release, BrowserSessionRelease};
    assert!(matches!(
        browser_session_release::<u64, u64>(None),
        BrowserSessionRelease::Refuse
    ));
    assert!(matches!(
        browser_session_release::<_, u64>(Some((17, None))),
        BrowserSessionRelease::Request(17)
    ));
    assert!(matches!(
        browser_session_release(Some((17, Some(19)))),
        BrowserSessionRelease::WithReceipt {
            request: 17,
            receipt: 19
        }
    ));
}

#[test]
fn browser_login_without_a_subject_grants_nothing() {
    use cma_auth::standing_rules::browser_retained_caller;
    use cma_types::SubjectId;
    let caller = browser_retained_caller(Some(SubjectId::new("owner"))).unwrap();
    assert_eq!(caller.subject, SubjectId::new("owner"));
    assert_eq!(caller.authorization.iter().count(), 0);
    assert!(browser_retained_caller(None).is_none());
}

#[test]
fn post_auth_read_keeps_standing_refusal_priority_and_exact_evidence() {
    use cma_auth::standing_rules::{complete_post_auth_read, PostAuthReadRefusal::*};

    assert_eq!(
        complete_post_auth_read::<u64, _, _, _>(Err(23u64), Err(7u64), 41u64),
        Err(Standing(23))
    );
    assert_eq!(
        complete_post_auth_read::<u64, _, _, u64>(Err(23u64), Ok(()), 41u64),
        Err(Standing(23))
    );
    assert_eq!(
        complete_post_auth_read::<_, _, u64, _>(Ok(17u64), Err(7u64), 41u64),
        Err(AuditUnavailable)
    );
    assert_eq!(
        complete_post_auth_read::<_, _, u64, u64>(Ok(17u64), Ok(()), 41u64),
        Ok((17, 41))
    );
}

#[test]
fn post_auth_schedule_uses_the_exact_route_and_authority() {
    use cma_auth::standing_rules::{
        post_auth_read_schedule, DirectCommandDeferral, PostAuthReadSchedule::*,
    };

    let direct = DirectCommandDeferral {
        enabled: true,
        method: "POST",
        route: Some("/api/v1/agents/{id}/input"),
        unbound: true,
        can_use_sandboxes: true,
        independent: true,
    };
    let response = DirectCommandDeferral {
        route: Some("/api/v2/responses"),
        ..direct
    };
    let bound = DirectCommandDeferral {
        unbound: false,
        ..response
    };
    let deletion = DirectCommandDeferral {
        method: "DELETE",
        route: Some("/api/v1/sandboxes/{id}"),
        ..direct
    };
    let spoofed = DirectCommandDeferral {
        route: Some("/api/v1/agents/actual/input"),
        ..direct
    };

    assert_eq!(post_auth_read_schedule(&direct, true, true, true), DirectCommand);
    assert_eq!(post_auth_read_schedule(&direct, true, true, false), AgentCommand);
    assert_eq!(post_auth_read_schedule(&response, true, true, true), ResponseSubmission);
    assert_eq!(post_auth_read_schedule(&bound, true, true, true), Concurrent);
    assert_eq!(post_auth_read_schedule(&deletion, true, true, true), SandboxDeletion);
    assert_eq!(post_auth_read_schedule(&deletion, false, true, true), Concurrent);
    assert_eq!(post_auth_read_schedule(&spoofed, true, true, true), Concurrent);
}

#[test]
fn personal_inventory_uses_the_exact_get_collection() {
    use cma_auth::standing_rules::{personal_inventory_route, PersonalInventoryRoute::*};

    assert_eq!(personal_inventory_route("GET", "/api/v1/agents"), Some(Agents));
    assert_eq!(personal_inventory_route("GET", "/api/v1/sandboxes"), Some(Sandboxes));
    assert_eq!(personal_inventory_route("HEAD", "/api/v1/sandboxes"), None);
    assert_eq!(personal_inventory_route("GET", "/api/v1/agents/actual"), None);
}

#[test]
fn personal_inventory_applies_each_decoded_query_pair() {
    use cma_auth::standing_rules::{personal_inventory_query_allows, PersonalInventoryRoute::*};

    for route in [Agents, Sandboxes] {
        assert!(!personal_inventory_query_allows(route, "organization", ""));
        assert!(personal_inventory_query_allows(route, "page_size", "10"));
    }
    for shared in ["true", "", "False"] {
        assert!(!personal_inventory_query_allows(Sandboxes, "shared", shared));
    }
    assert!(personal_inventory_query_allows(Sandboxes, "shared", "false"));
    assert!(personal_inventory_query_allows(Agents, "shared", "true"));
}

#[test]
fn post_auth_inventory_requires_the_exact_get_template() {
    use cma_auth::standing_rules::post_auth_inventory_template;

    assert!(post_auth_inventory_template(
        "GET",
        Some("/api/v1/sandboxes")
    ));
    assert!(!post_auth_inventory_template(
        "HEAD",
        Some("/api/v1/sandboxes")
    ));
    assert!(!post_auth_inventory_template(
        "GET",
        Some("/api/v1/sandboxes/{id}")
    ));
    assert!(!post_auth_inventory_template("GET", None));
}

#[test]
fn post_auth_audit_requires_scope_and_keeps_proxy_precedence() {
    use cma_auth::standing_rules::{post_auth_audit_route, PostAuthAuditRoute};
    use cma_types::resource_access::CredentialSource;
    let retained = CredentialSource::<u64>::Retained;
    let bound = CredentialSource::<u64>::Binding;
    let independent = CredentialSource::Independent {
        expires_at: Some(11u64),
    };

    assert_eq!(
        post_auth_audit_route(false, true, true, &bound),
        PostAuthAuditRoute::Inactive
    );
    assert_eq!(
        post_auth_audit_route(true, true, true, &bound),
        PostAuthAuditRoute::Proxy
    );
    assert_eq!(
        post_auth_audit_route(true, false, true, &bound),
        PostAuthAuditRoute::Binding
    );
    assert_eq!(
        post_auth_audit_route(true, false, true, &retained),
        PostAuthAuditRoute::Browser
    );
    assert_eq!(
        post_auth_audit_route(true, false, false, &retained),
        PostAuthAuditRoute::Other
    );
    assert_eq!(
        post_auth_audit_route(true, false, true, &independent),
        PostAuthAuditRoute::Independent
    );
}

#[test]
fn post_auth_audit_projects_exact_attribution() {
    use cma_auth::standing_rules::{post_auth_audit_attribution, PostAuthAuditRoute::*};

    for (route, token, channel, credential, scope) in [
        (Proxy, Some("nyx_fixture"), "api", "identity_proxy", "proxy"),
        (Browser, None, "web", "web_session", "personal"),
        (Binding, None, "service", "binding_key", "binding"),
        (
            Independent,
            Some("nyx_fixture"),
            "api",
            "agent_key",
            "personal",
        ),
        (
            Independent,
            Some("nyxid_ag_fixture"),
            "api",
            "agent_key",
            "personal",
        ),
        (Independent, Some("fixture"), "api", "bearer", "personal"),
        (Independent, None, "api", "bearer", "personal"),
        (Other, None, "unknown", "other", "unspecified"),
    ] {
        let attribution = post_auth_audit_attribution(route, token).unwrap();
        assert_eq!(attribution.channel.as_str(), channel);
        assert_eq!(attribution.credential.as_str(), credential);
        assert_eq!(attribution.scope, scope);
    }
    assert!(post_auth_audit_attribution(Inactive, None).is_none());
}

#[test]
fn deferred_post_auth_keeps_the_exact_opening_task() {
    use cma_auth::standing_rules::{deferred_post_auth_action, DeferredPostAuthAction::*};

    assert_eq!(
        deferred_post_auth_action(Some(29), Ok::<(), u64>(())),
        ReturnEvidence(Some(29))
    );
    assert_eq!(
        deferred_post_auth_action(None::<u64>, Ok::<(), u64>(())),
        ReturnEvidence(None)
    );
    assert_eq!(
        deferred_post_auth_action(Some(29), Err(7)),
        ResolveOpening(29)
    );
    assert_eq!(
        deferred_post_auth_action(None::<u64>, Err(7)),
        CheckStanding
    );
}

#[test]
fn account_cache_header_has_the_exact_path_method_and_value() {
    use cma_auth::standing_rules::account_deletion_cache_header;

    let path = "/api/v1/account/deletion";
    assert_eq!(account_deletion_cache_header("GET", path), Some("private, no-store"));
    assert_eq!(account_deletion_cache_header("POST", path), Some("private, no-store"));
    assert_eq!(account_deletion_cache_header("HEAD", path), None);
    assert_eq!(account_deletion_cache_header("GET", "/api/v1/account/deletion/extra"), None);
}

#[test]
fn peer_preview_maps_only_service_unavailable() {
    use cma_auth::standing_rules::peer_preview_uses_store_failure;

    assert!(peer_preview_uses_store_failure(503));
    assert!(!peer_preview_uses_store_failure(502));
    assert!(!peer_preview_uses_store_failure(504));
    assert!(!peer_preview_uses_store_failure(401));
}

#[test]
fn peer_preview_keeps_the_exact_live_response() {
    use cma_auth::standing_rules::peer_preview_release;

    assert_eq!(peer_preview_release(Some(("first", true))), Some("first"));
    assert_eq!(peer_preview_release(Some(("first", false))), None);
    assert_eq!(peer_preview_release::<&str>(None), None);
}
