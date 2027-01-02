#[path = "boundary/owner_grant_fence.rs"]
mod owner_grant_fence;

#[path = "boundary/account_access.rs"]
mod account_access;

#[path = "boundary/access_browser.rs"]
mod access_browser;

#[path = "boundary/renewal_verification.rs"]
mod renewal_verification;

#[path = "boundary/access_renewal.rs"]
mod access_renewal;
#[path = "boundary/renewal_checks.rs"]
mod renewal_checks;

#[path = "boundary/access_consent.rs"]
mod access_consent;

#[path = "boundary/access_gap.rs"]
mod access_gap;

#[path = "boundary/access_offer.rs"]
mod access_offer;
#[path = "boundary/access_recovery.rs"]
mod access_recovery;

#[path = "boundary/access_retirement.rs"]
mod access_retirement;
#[path = "boundary/access_request.rs"]
mod access_request;

#[path = "boundary/access_binding.rs"]
mod access_binding;

#[path = "boundary/access_publication.rs"]
mod access_publication;

#[path = "boundary/person_access.rs"]
mod person_access;

#[path = "boundary/audit_writer.rs"]
mod audit_writer;

#[path = "boundary/consent_guidance.rs"]
mod consent_guidance;

#[path = "boundary/consent_targets.rs"]
mod consent_targets;

#[path = "boundary/credit_hint.rs"]
mod credit_hint;

#[path = "boundary/owner_renewal.rs"]
mod owner_renewal;

#[path = "../../cma/src/auth/http_projection.rs"]
mod http_projection;
use cma_auth::{auth::keys::valid_provider_key_id, next_auth_counter};
use layer2_core::StoreError;

#[test]
fn provider_key_identifiers_follow_the_ascii_alphabet_and_byte_limit() {
    for accepted in ["A", "z", "0", "-_.", "Nyx.Key_0-9", &"a".repeat(256)] {
        assert!(valid_provider_key_id(accepted), "{accepted:?}");
    }
    for refused in ["", "a b", "a/b", "é", "a\n", &"a".repeat(257)] {
        assert!(!valid_provider_key_id(refused), "{refused:?}");
    }
}

#[test]
fn scope_key_ids_require_a_distinct_valid_list() {
    use cma_auth::rules::scope_key_ids_valid;

    for (ids, expected) in [
        (vec![], true),
        (vec!["a"], true),
        (vec!["a", "b", "A"], true),
        (vec!["a", "b", "bad/id"], false),
        (vec!["bad/id", "a", "b"], false),
        (vec!["a", "b", "a"], false),
    ] {
        let ids: Vec<_> = ids.into_iter().map(str::to_owned).collect();
        assert_eq!(scope_key_ids_valid(&ids), expected);
    }
    let mut ids: Vec<_> = (0..1000).map(|index| index.to_string()).collect();
    assert!(scope_key_ids_valid(&ids));
    ids.push("1000".into());
    assert!(!scope_key_ids_valid(&ids));
}

#[test]
fn stored_authority_counters_fit_a_signed_bson_integer() {
    assert_eq!(next_auth_counter(0).unwrap(), 1);
    assert_eq!(
        next_auth_counter(9_223_372_036_854_775_806).unwrap(),
        9_223_372_036_854_775_807,
    );
    for exhausted in [9_223_372_036_854_775_807, 18_446_744_073_709_551_615] {
        assert!(
            matches!(next_auth_counter(exhausted), Err(StoreError::Malformed(detail))
            if detail == "subject auth counter exhausted")
        );
    }
}

#[test]
fn browser_logins_expire_at_the_deadline() {
    use cma_auth::rules::browser_expiry_is_live;

    assert!(!browser_expiry_is_live(None));
    assert!(!browser_expiry_is_live(Some(0)));
    assert!(browser_expiry_is_live(Some(1)));
    assert!(browser_expiry_is_live(Some(1_000_000_000)));
}

#[test]
fn browser_admission_credit_is_bounded() {
    use cma_auth::rules::browser_admission_wait_fits;

    let allowance = 5_450_000_000;
    assert!(browser_admission_wait_fits(0, 0));
    assert!(!browser_admission_wait_fits(1, 0));
    assert!(browser_admission_wait_fits(allowance - 1, allowance));
    assert!(browser_admission_wait_fits(allowance, allowance));
    assert!(!browser_admission_wait_fits(allowance + 1, allowance));
}

#[test]
fn identifier_alphabet_has_no_length_condition() {
    use cma_auth::rules::valid_identifier_bytes;

    for accepted in ["", "-_.", "A0z", &"a".repeat(257)] {
        assert!(valid_identifier_bytes(accepted), "{accepted:?}");
    }
    for refused in ["+", "/", ":", "[", "`", "{", "aé"] {
        assert!(!valid_identifier_bytes(refused), "{refused:?}");
    }
}

#[test]
fn issued_token_shape_requires_sixty_four_hex_bytes() {
    use cma_auth::rules::is_issued_token_format;

    assert!(is_issued_token_format(&"0aF9".repeat(16)));
    for refused in [
        "a".repeat(63),
        "b".repeat(65),
        format!("{}G", "a".repeat(63)),
        format!("{} ", "a".repeat(63)),
        format!("{}é", "a".repeat(62)),
    ] {
        assert!(!is_issued_token_format(&refused), "{refused:?}");
    }
}

#[test]
fn redirect_segments_are_nonempty_opaque_names() {
    use cma_auth::rules::opaque_path_segment;

    for accepted in ["abc", "~", "-_.~", "...", ".hidden"] {
        assert!(opaque_path_segment(accepted), "{accepted:?}");
    }
    for refused in ["", ".", "..", "a/b", "a\\b", "a%20b", "a b", "é"] {
        assert!(!opaque_path_segment(refused), "{refused:?}");
    }
}

#[test]
fn fifth_failed_confirmation_exhausts_the_budget() {
    use cma_auth::rules::confirmation_budget_available;

    assert!(confirmation_budget_available(0));
    assert!(confirmation_budget_available(4));
    assert!(!confirmation_budget_available(5));
    assert!(!confirmation_budget_available(255));
}

#[test]
fn worker_requires_both_capabilities_and_audit_write_requires_its_permission() {
    use cma_auth::rules::worker_permissions_allow;

    for (audit, write, bindings, records, allowed) in [
        (false, false, true, true, true),
        (false, true, true, true, true),
        (false, true, false, true, false),
        (false, true, true, false, false),
        (true, false, true, true, false),
        (true, true, true, true, true),
        (true, true, false, true, false),
        (true, true, true, false, false),
    ] {
        assert_eq!(
            worker_permissions_allow(audit, write, bindings, records),
            allowed
        );
    }
}

#[test]
fn browser_origin_must_be_single_and_exactly_configured() {
    use cma_auth::rules::browser_origin_is_allowed;

    let configured = [String::from("https://example.test")];
    assert!(browser_origin_is_allowed(
        Some("https://example.test"),
        false,
        &configured,
    ));
    for (origin, repeated) in [
        (None, false),
        (Some("https://example.test"), true),
        (Some("https://example.test/"), false),
        (Some("http://example.test"), false),
        (Some("https://example.test:443"), false),
    ] {
        assert!(!browser_origin_is_allowed(origin, repeated, &configured));
    }
    assert!(!browser_origin_is_allowed(
        Some("https://example.test"),
        false,
        &[]
    ));
    assert!(browser_origin_is_allowed(Some(""), false, &[String::new()]));
}

#[test]
fn bearer_custody_accepts_only_representable_whole_second_expiry() {
    use cma_auth::{rules::bearer_expiry_is_storable, ApiBearerCustody, SecretValue};
    use layer2_core::SubjectId;
    use std::time::{Duration, SystemTime};

    let make = |expires_at| {
        ApiBearerCustody::new(
            "https://example.test".into(),
            SubjectId::new("fixture-owner"),
            "a".repeat(64),
            SecretValue::new("fixture-token".into()),
            expires_at,
        )
    };
    let epoch = SystemTime::UNIX_EPOCH;
    let second = epoch + Duration::from_secs(1);
    assert_eq!(make(None).unwrap().expires_at, None);
    assert_eq!(make(Some(second)).unwrap().expires_at, Some(second));
    for expires_at in [
        epoch - Duration::from_secs(1),
        epoch,
        second + Duration::from_nanos(1),
    ] {
        assert!(
            matches!(make(Some(expires_at)), Err(StoreError::Malformed(detail))
            if detail == "API bearer custody identity is invalid")
        );
    }
    assert!(bearer_expiry_is_storable(Some((9_223_372_036_854_775, 0))));
    assert!(!bearer_expiry_is_storable(Some((9_223_372_036_854_776, 0))));
}

#[test]
fn proxy_grants_validate_stored_field_bounds_and_identity() {
    use cma_auth::ProxyGrant;
    use layer2_core::{Authorization, SubjectId};

    fn grant(
        issuer: &str,
        service: &str,
        assertion: &str,
        subject: &str,
        incarnation: &str,
    ) -> ProxyGrant {
        let subject = SubjectId::new(subject);
        ProxyGrant {
            id: ProxyGrant::identity(issuer, service, &subject, assertion),
            issuer: issuer.into(),
            service_id: service.into(),
            assertion_id: assertion.into(),
            subject,
            authorization: Authorization::none(),
            owner_incarnation: incarnation.into(),
        }
    }

    let limit = "a".repeat(256);
    let over = "a".repeat(257);
    let issuer_limit = "i".repeat(2048);
    let issuer_over = "i".repeat(2049);
    assert!(grant(&issuer_limit, &limit, &limit, &limit, &limit)
        .validate()
        .is_ok());
    let mut foreign_identity = grant("i", "s", "a", "u", "c");
    foreign_identity.id =
        ProxyGrant::identity("other-fixture", "s", &foreign_identity.subject, "a");

    for refused in [
        grant("", "s", "a", "u", "c"),
        grant(&issuer_over, "s", "a", "u", "c"),
        grant("i", "", "a", "u", "c"),
        grant("i", &over, "a", "u", "c"),
        grant("i", "s", "", "u", "c"),
        grant("i", "s", &over, "u", "c"),
        grant("i", "s", "a", "", "c"),
        grant("i", "s", "a", &over, "c"),
        grant("i", "s", "a", "u", ""),
        grant("i", "s", "a", "u", &over),
        foreign_identity,
    ] {
        assert!(
            matches!(refused.validate(), Err(StoreError::Malformed(detail))
            if detail == "invalid NyxID proxy admission")
        );
    }
}

#[test]
fn agent_key_namespaces_are_checked_as_exact_prefixes() {
    use cma_auth::rules::is_agent_key;

    for accepted in ["nyx_", "nyxid_ag_", "nyx_fixture", "nyxid_ag_fixture"] {
        assert!(is_agent_key(accepted), "{accepted:?}");
    }
    for refused in [
        "",
        "nyx",
        "nyxid_ag",
        "NYX_fixture",
        "prefix_nyx_fixture",
        "nyxid_fixture",
    ] {
        assert!(!is_agent_key(refused), "{refused:?}");
    }
}

fn subject_record() -> cma_auth::SubjectAuthState {
    use cma_auth::{profile::Profile, SubjectAuthState};
    use layer2_core::{Authorization, SubjectId};

    SubjectAuthState::new(
        SubjectId::new("fixture-owner"),
        Authorization::none(),
        Profile::default(),
        None,
    )
}

#[test]
fn stored_subject_requires_ordered_counters_and_refresh_custody() {
    use cma_auth::{DurableSubjectTokens, SecretValue, SubjectRefreshLease};
    use std::time::{Duration, SystemTime};

    let mut state = subject_record();
    assert!(state.validate().is_ok());
    state.token_generation = 2;
    assert!(
        matches!(state.validate(), Err(StoreError::Malformed(detail))
        if detail == "subject auth fencing is invalid")
    );
    state.revision = 2;
    assert!(state.validate().is_ok());

    let future = SystemTime::UNIX_EPOCH + Duration::from_secs(3600);
    state.refresh_lease = Some(SubjectRefreshLease {
        holder: "fixture-holder".into(),
        expires_at: future,
    });
    assert!(
        matches!(state.validate(), Err(StoreError::Malformed(detail))
        if detail == "subject auth fencing is invalid")
    );
    state.tokens = Some(DurableSubjectTokens {
        access_token: SecretValue::new("fixture-token".into()),
        refresh_token: None,
        expires_at: future,
    });
    assert!(state.validate().is_ok());
    state.refresh_lease.as_mut().unwrap().expires_at = SystemTime::UNIX_EPOCH;
    assert!(
        matches!(state.validate(), Err(StoreError::Malformed(detail))
        if detail == "subject auth fencing is invalid")
    );
}

#[test]
fn subject_replacement_preserves_refusal_priority_and_advances_once() {
    let mut state = subject_record();
    state.revision = 9;
    assert!(state.validate_replacement(8).is_ok());
    for previous in [7, 9, 10] {
        assert!(
            matches!(state.validate_replacement(previous), Err(StoreError::Malformed(detail))
            if detail == "subject auth revision must advance once")
        );
    }
    let exhausted = 9_223_372_036_854_775_807;
    assert!(
        matches!(state.validate_replacement(exhausted), Err(StoreError::Malformed(detail))
        if detail == "subject auth counter exhausted")
    );
    state.incarnation = "  ".into();
    assert!(
        matches!(state.validate_replacement(exhausted), Err(StoreError::Malformed(detail))
        if detail == "subject auth fencing is invalid")
    );
}

#[test]
fn provider_wildcards_grant_only_their_literal_sets() {
    use cma_auth::permissions::capabilities_from_permissions;
    use serde_json::{json, to_value};

    assert_eq!(
        to_value(capabilities_from_permissions([
            "\u{2003}* ",
            "unknown",
            "cma:sandbox:use"
        ]))
        .unwrap(),
        json!([
            "create_sandbox",
            "use_own_sandboxes",
            "delete_own_sandbox",
            "manage_own_profiles",
            "manage_own_bots",
            "publish_triggers",
            "launch_triggers"
        ])
    );
    assert_eq!(
        to_value(capabilities_from_permissions(["cma:*"])).unwrap(),
        json!([
            "create_sandbox",
            "use_own_sandboxes",
            "delete_own_sandbox",
            "manage_own_profiles",
            "manage_own_bots",
            "publish_triggers",
            "launch_triggers",
            "read_all_sandboxes",
            "control_any_sandbox",
            "read_runtime_inventory",
            "read_event_log",
            "read_activity_log",
            "read_user_directory",
            "configure_platform",
            "manage_gateway_records",
            "manage_provider_bindings"
        ])
    );
    assert_eq!(
        to_value(capabilities_from_permissions([
            " cma:admin:sandboxes ",
            "CMA:*",
            ""
        ]))
        .unwrap(),
        json!(["read_all_sandboxes", "read_runtime_inventory"])
    );
}

#[test]
fn jwt_claim_authority_has_distinct_restriction_classes() {
    use cma_auth::credential_claims::{
        claim_bit, classify_token_type, update_claim_flags, JwtClaims, TokenType,
    };

    assert_eq!(claim_bit("relay"), Some((0, true)));
    assert_eq!(claim_bit("act"), Some((10, false)));
    assert_eq!(claim_bit("assistant_forward"), Some((19, false)));
    assert_eq!(claim_bit("assistant-forward"), None);
    assert_eq!(update_claim_flags(1024, 0, true, false, true), 1024);
    assert_eq!(update_claim_flags(1024, 0, true, false, false), 1025);
    assert_eq!(update_claim_flags(1025, 0, true, true, false), 1024);
    assert_eq!(update_claim_flags(0, 10, false, false, true), 1024);

    for (kind, flags, expected) in [
        (Some("access"), 0, (true, true, true)),
        (Some("access"), 128, (false, false, false)),
        (Some("access"), 256, (true, false, false)),
        (Some("access"), 1024, (true, false, false)),
        (Some("access"), 2048, (true, true, false)),
        (Some("access"), 524288, (true, true, false)),
        (Some("access"), 1048576, (true, true, true)),
        (Some("resource_request"), 0, (false, false, false)),
        (None, 0, (true, true, false)),
    ] {
        let claims = JwtClaims {
            token_type: classify_token_type(kind),
            restricted: flags,
        };
        assert_eq!(
            (
                claims.permits_ambient(),
                claims.permits_personal(),
                claims.permits_independent_commands()
            ),
            expected
        );
    }
    assert!(matches!(
        classify_token_type(Some("relay_callback")),
        TokenType::RestrictedAmbient
    ));
}

fn actor_link_fixture() -> cma_auth::actor_links::ActorLinkRecord {
    use cma_auth::{
        actor_links::{ActorActivation, ActorLinkRecord, EventActor},
        profile::Profile,
    };
    use layer2_core::SubjectId;

    let actor = EventActor {
        binding_id: "binding".into(),
        channel_id: "channel".into(),
        conversation_id: "conversation".into(),
        actor_id: "actor".into(),
        platform: "fixture".into(),
    };
    ActorLinkRecord {
        actor_key: actor.key().unwrap(),
        actor,
        link_id: "0a".repeat(16),
        revision: 1,
        expires_at: 50,
        subject: Some(SubjectId::new("fixture-subject")),
        incarnation: Some("fixture-incarnation".into()),
        profile: Profile::default(),
        confirmation_digest: Some("1b".repeat(32)),
        confirmation_failures: 0,
        active: true,
        revoked: false,
        renewed_at: 10,
        activation: ActorActivation::LegacyChatProof,
        browser_consent: None,
        origin: None,
        wakeup: None,
    }
}

#[test]
fn active_actor_grants_preserve_identity_and_scope() {
    use cma_auth::actor_links::{ActorActivation, ActorGrantScope};
    use layer2_core::bots::BotError;

    let original = actor_link_fixture();
    let mut record = original.clone();
    let grant = record.grant().unwrap();
    assert_eq!(grant.grant_id, "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a");
    assert_eq!(grant.subject.as_str(), "fixture-subject");
    assert_eq!(grant.credential_incarnation, "fixture-incarnation");
    assert_eq!(grant.scope, ActorGrantScope::BotManagement);
    record.renewed_at = 99;
    assert!(record.same_active_authority(&original));
    record.actor.actor_id = "other-actor".into();
    assert!(!record.same_active_authority(&original));
    record.activation = ActorActivation::BrowserConsent;
    assert_eq!(record.grant().unwrap().scope, ActorGrantScope::OrdinaryCma);
    record.revoked = true;
    assert!(matches!(record.grant(), Err(BotError::Forbidden)));
    assert!(!record.same_active_authority(&record));
    record.revoked = false;
    record.subject = None;
    assert!(matches!(record.grant(), Err(BotError::Forbidden)));
}

#[test]
fn actor_link_validation_checks_authority_before_later_evidence() {
    use cma_auth::actor_links::{
        ActorActivation, ActorBrowserConsent, ActorWakeup, ActorWakeupState,
    };

    use cma_auth::actor_rules::ActorOriginFacts;
    let mut origin = ActorOriginFacts {
        binding_generation: 1,
        provider_conversation: "provider",
        sandbox_agent: "agent",
        worktree: "worktree",
        event_channel: "channel",
        actor_channel: "channel",
        event_conversation: "conversation",
        actor_conversation: "conversation",
        event_provider_conversation: Some("provider"),
        reply_ref: "reply",
        reply_expires_at: 1,
    };
    assert!(origin.validate().is_ok());
    origin.actor_channel = "other-channel";
    assert!(
        matches!(origin.validate(), Err(StoreError::Malformed(detail))
        if detail == "actor link origin is invalid")
    );

    let mut record = actor_link_fixture();
    assert!(record.validate().is_ok());
    record.activation = ActorActivation::BrowserConsent;
    record.browser_consent = Some(ActorBrowserConsent {
        attempt_digest: "0c".repeat(32),
        browser_digest: "0d".repeat(32),
        csrf_token: "2e".repeat(16),
        review_revision: 0,
        approved_at: Some(1),
    });
    record.wakeup = Some(ActorWakeup {
        notification_id: "3f".repeat(32),
        state: ActorWakeupState::Pending { retry_at: 1 },
    });
    record.revision = 0;
    assert!(
        matches!(record.validate(), Err(StoreError::Malformed(detail))
        if detail == "actor link authority is invalid")
    );
    record.revision = 1;
    assert!(
        matches!(record.validate(), Err(StoreError::Malformed(detail))
        if detail == "browser delegation evidence is invalid")
    );
    record.browser_consent.as_mut().unwrap().review_revision = 1;
    assert!(
        matches!(record.validate(), Err(StoreError::Malformed(detail))
        if detail == "actor wakeup is invalid")
    );
}

#[test]
fn account_erasure_routes_and_entitlements_require_the_correct_authority() {
    use cma_auth::standing_rules::{
        includes_delete_own_account, standing_gate, wire_name, StandingGate,
    };
    use layer2_core::{Capability, SubjectId};

    assert!(matches!(
        standing_gate("GET", "/api/v1/account/deletion", false),
        StandingGate::RequiresOwnerSession
    ));
    assert!(matches!(
        standing_gate("POST", "/api/v1/account/deletion", false),
        StandingGate::RequiresOwnerSession
    ));
    for (method, path, owner) in [
        ("GET", "/api/v1/account/deletion", true),
        ("POST", "/api/v1/account/deletion", true),
        ("GET", "/auth/session", false),
        ("POST", "/auth/logout", false),
    ] {
        assert!(matches!(
            standing_gate(method, path, owner),
            StandingGate::Allow
        ));
    }
    assert!(matches!(
        standing_gate("HEAD", "/auth/session", true),
        StandingGate::Read
    ));
    assert!(matches!(
        standing_gate("PUT", "/auth/logout", true),
        StandingGate::Write
    ));
    let caller = SubjectId::new("fixture-caller");
    let other = SubjectId::new("fixture-other");
    assert!(includes_delete_own_account(&caller, Some(&caller), true));
    assert!(!includes_delete_own_account(&caller, Some(&other), true));
    assert!(!includes_delete_own_account(&caller, Some(&caller), false));
    assert!(!includes_delete_own_account(&caller, None, true));
    assert_eq!(
        wire_name(Capability::UseBindingConversations),
        "use_binding_conversations"
    );
}

#[test]
fn post_auth_deferral_requires_exact_route_and_unbound_authority() {
    use cma_auth::standing_rules::{
        defer_sandbox_delete, is_agent_command_admission_route, is_response_command_route,
        DirectCommandDeferral,
    };

    let sandbox = Some("/api/v1/sandboxes/{id}");
    assert!(defer_sandbox_delete(
        true, "DELETE", sandbox, true, true, true
    ));
    assert!(!defer_sandbox_delete(
        true, "DELETE", sandbox, false, true, true
    ));
    assert!(!defer_sandbox_delete(
        true, "DELETE", sandbox, true, false, true
    ));
    assert!(!defer_sandbox_delete(
        true, "DELETE", sandbox, true, true, false
    ));

    let mut command = DirectCommandDeferral {
        enabled: true,
        method: "POST",
        route: Some("/api/v1/agents/{id}/input"),
        unbound: true,
        can_use_sandboxes: true,
        independent: true,
    };
    assert!(command.complete(true, true));
    assert!(!command.complete(false, true));
    assert!(!command.complete(true, false));
    command.unbound = false;
    assert!(!command.complete(true, true));
    assert!(is_agent_command_admission_route(
        "POST",
        Some("/api/v1/agents/{id}/input")
    ));
    assert!(!is_agent_command_admission_route(
        "POST",
        Some("/api/v1/agents/fixture/input")
    ));
    assert!(is_response_command_route("POST", Some("/api/v2/responses")));
    assert!(!is_response_command_route("GET", Some("/api/v2/responses")));
}

#[test]
fn redirect_text_and_prefill_refuse_unsafe_bytes_and_scalars() {
    use cma_auth::redirect_rules::{
        disallowed_task_prefill_char, prefill_encoded_length_allowed, prefill_text_length_allowed,
        redirect_components_allowed, redirect_path_is_safe, redirect_query_key_allowed,
        redirect_text_is_safe, share_return_allowed,
    };

    assert!(redirect_text_is_safe(&"a".repeat(4096)));
    assert!(!redirect_text_is_safe(&"a".repeat(4097)));
    assert!(redirect_text_is_safe("/bots/new?setup=a%20b"));
    for refused in ["/#fragment", "/\\outside", "/a b", "/a\u{7f}", "/aé"] {
        assert!(!redirect_text_is_safe(refused));
    }
    assert!(redirect_path_is_safe(&"a".repeat(256)));
    assert!(!redirect_path_is_safe(&"a".repeat(257)));
    assert!(!redirect_path_is_safe("/bots/%2F"));
    assert!(redirect_query_key_allowed("/bots/new", "setup"));
    assert!(redirect_query_key_allowed("/sandboxes/fixture", "tab"));
    assert!(!redirect_query_key_allowed("/sandboxes", "tab"));
    assert!(!redirect_query_key_allowed("/bots/new", "tab"));
    assert!(prefill_encoded_length_allowed(2048));
    assert!(!prefill_encoded_length_allowed(2049));
    assert!(prefill_text_length_allowed(512));
    assert!(!prefill_text_length_allowed(513));
    let share = ["agent-manager", "share", "fixture"];
    assert!(redirect_components_allowed(&share, true, false));
    assert!(!redirect_components_allowed(&share, false, false));
    assert!(!redirect_components_allowed(&share, true, true));
    assert!(share_return_allowed(true, false));
    assert!(!share_return_allowed(false, false));
    assert!(!share_return_allowed(true, true));
    for refused in ['\u{0000}', '\u{009f}', '\u{2028}', '\u{202e}', '\u{e007f}'] {
        assert!(disallowed_task_prefill_char(refused));
    }
    for allowed in [' ', 'é', '中', '\u{202f}'] {
        assert!(!disallowed_task_prefill_char(allowed));
    }
}

#[test]
fn prefill_percent_decoding_preserves_bytes_and_refuses_partial_units() {
    use cma_auth::redirect_rules::decode_prefill_bytes;

    assert_eq!(decode_prefill_bytes(b""), Some(vec![]));
    assert_eq!(
        decode_prefill_bytes(b"hello+%2b_%C3%A9"),
        Some(b"hello +_\xc3\xa9".to_vec())
    );
    assert_eq!(decode_prefill_bytes(b"%ff%00"), Some(vec![255, 0]));
    for invalid in [b"%".as_slice(), b"x%0", b"%g0", b"x/y", b"a&b"] {
        assert_eq!(decode_prefill_bytes(invalid), None);
    }
}

#[path = "boundary/notification_credential.rs"]
mod notification_credential;
