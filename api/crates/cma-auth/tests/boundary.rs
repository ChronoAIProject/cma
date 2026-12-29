#[path = "boundary/audit_writer.rs"]
mod audit_writer;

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
