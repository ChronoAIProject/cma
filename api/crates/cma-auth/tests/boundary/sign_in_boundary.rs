use cma_auth::rules::{
    browser_login_identity_matches, browser_refresh_custody_matches, login_callback_accepts_attempt,
};

#[test]
fn browser_login_requires_both_exact_identities() {
    let original = [1; 32];
    let different = [2; 32];
    assert!(browser_login_identity_matches(
        &original, &original, "alice", "alice"
    ));
    assert!(!browser_login_identity_matches(
        &original, &different, "alice", "alice"
    ));
    assert!(!browser_login_identity_matches(
        &original, &original, "alice", "bob"
    ));
}

#[test]
fn refresh_keeps_the_prior_incarnation_and_token_custody() {
    assert!(browser_refresh_custody_matches(
        "original", "original", true, true
    ));
    assert!(!browser_refresh_custody_matches(
        "original",
        "replacement",
        true,
        true
    ));
    assert!(!browser_refresh_custody_matches(
        "original", "original", true, false
    ));
    assert!(browser_refresh_custody_matches(
        "original", "original", false, false
    ));
}

#[test]
fn account_callback_refuses_consumed_actor_link_attempts() {
    assert!(login_callback_accepts_attempt(true, true));
    assert!(!login_callback_accepts_attempt(false, true));
    assert!(login_callback_accepts_attempt(true, false));
    assert!(login_callback_accepts_attempt(false, false));
}

#[test]
fn callback_code_keeps_provider_error_priority_and_original_text() {
    use cma_auth::login_callback_rules::{select_callback_code, CallbackCode};

    assert_eq!(
        select_callback_code(Some("access_denied"), Some(" code ")),
        CallbackCode::Cancelled
    );
    assert_eq!(
        select_callback_code(Some(""), None),
        CallbackCode::Cancelled
    );
    for blank in [None, Some(""), Some(" \u{2003}\t\r\n")] {
        assert_eq!(select_callback_code(None, blank), CallbackCode::Missing);
    }
    assert_eq!(
        select_callback_code(None, Some(" code ")),
        CallbackCode::Exchange(" code ")
    );
    assert_eq!(
        select_callback_code(None, Some("é")),
        CallbackCode::Exchange("é")
    );
}

#[test]
fn callback_entry_and_custody_keep_the_original_attempt() {
    use cma_auth::login_callback_rules::{
        select_callback_custody, select_callback_entry, CallbackCustody, CallbackEntry,
    };

    assert_eq!(select_callback_entry(false, None), CallbackEntry::Redirect);
    assert_eq!(
        select_callback_entry(false, Some("s.1")),
        CallbackEntry::Redirect
    );
    assert_eq!(
        select_callback_entry(true, None),
        CallbackEntry::MissingState
    );
    assert_eq!(
        select_callback_entry(true, Some("s.1")),
        CallbackEntry::ReadBinding("s.1")
    );
    for reserved in [true, false] {
        assert_eq!(
            select_callback_custody(None, reserved),
            CallbackCustody::Expired
        );
        assert_eq!(
            select_callback_custody(Some(0), reserved),
            CallbackCustody::Expired
        );
    }
    assert_eq!(
        select_callback_custody(Some(1), false),
        CallbackCustody::Reserve
    );
    assert_eq!(
        select_callback_custody(Some(1), true),
        CallbackCustody::Continue
    );
}

#[test]
fn callback_publication_requires_an_acknowledged_write() {
    use cma_auth::login_callback_rules::{select_callback_write, CallbackWrite};

    assert_eq!(
        select_callback_write::<&str>(Ok(true)),
        CallbackWrite::Committed
    );
    assert_eq!(
        select_callback_write::<&str>(Ok(false)),
        CallbackWrite::Superseded
    );
    assert_eq!(
        select_callback_write(Err("store")),
        CallbackWrite::Failed("store")
    );
}

#[test]
fn callback_cleanup_uses_cookie_and_silent_response_separately() {
    use cma_auth::login_callback_rules::{plan_callback_cleanup, CallbackCleanup};

    let cases = [
        ((false, true, false), (true, true)),
        ((false, true, true), (true, false)),
        ((false, false, false), (true, false)),
        ((true, true, false), (false, true)),
        ((true, true, true), (false, false)),
    ];
    for ((cookie, silent, redirect), (revoke, replace)) in cases {
        assert_eq!(
            plan_callback_cleanup(cookie, silent, redirect),
            CallbackCleanup {
                revoke_binding: revoke,
                replace_with_return_redirect: replace
            }
        );
    }
}

#[test]
fn callback_lifetime_and_explicit_time_keep_their_bounds() {
    use cma_auth::login_callback_rules::{
        callback_explicit_start, callback_lifetime_seconds, ExplicitStart,
    };

    for (configured, seconds) in [
        (None, 900),
        (Some(0), 0),
        (Some(86_399), 86_399),
        (Some(86_400), 86_400),
        (Some(86_401), 86_400),
        (Some(u64::MAX), 86_400),
    ] {
        assert_eq!(callback_lifetime_seconds(configured), seconds);
    }
    assert_eq!(
        callback_explicit_start(true, Some(17)),
        ExplicitStart::Silent
    );
    assert_eq!(
        callback_explicit_start(false, Some(17)),
        ExplicitStart::Stored(17)
    );
    assert_eq!(
        callback_explicit_start::<u64>(false, None),
        ExplicitStart::FromExpiry
    );
}

#[test]
fn silent_callback_only_retries_consent_once() {
    use cma_auth::login_callback_rules::{
        callback_has_silent_state, callback_target, select_silent_callback, SilentCallback,
    };

    assert_eq!(
        select_silent_callback(Some("consent_required"), false, false),
        SilentCallback::Consent
    );
    assert_eq!(
        select_silent_callback(Some("consent_required"), true, false),
        SilentCallback::Return
    );
    assert_eq!(
        select_silent_callback(Some("consent_required"), false, true),
        SilentCallback::Return
    );
    assert_eq!(
        select_silent_callback(Some("other_error"), false, false),
        SilentCallback::Return
    );
    assert_eq!(
        select_silent_callback(None, true, false),
        SilentCallback::Return
    );
    assert_eq!(
        select_silent_callback(None, false, false),
        SilentCallback::Continue
    );
    assert!(callback_has_silent_state(b"s."));
    assert!(callback_has_silent_state(b"s.state"));
    assert!(!callback_has_silent_state(b"s"));
    assert!(!callback_has_silent_state(b"xs.state"));
    assert_eq!(callback_target(None), "/");
    assert_eq!(callback_target(Some("/usage?a=b")), "/usage?a=b");
}

#[test]
fn callback_checks_route_after_consumption() {
    use cma_auth::login_callback_rules::{accept_consumed_attempt, ConsumedAttempt};
    let ordinary = Ok::<_, &str>(Some((17, false)));
    let actor = Ok::<_, &str>(Some((41, true)));
    assert_eq!(
        accept_consumed_attempt(ordinary, false),
        ConsumedAttempt::Use(17)
    );
    assert_eq!(
        accept_consumed_attempt(actor, true),
        ConsumedAttempt::Use(41)
    );
    assert_eq!(
        accept_consumed_attempt(actor, false),
        ConsumedAttempt::RefuseScope(41)
    );
    assert_eq!(
        accept_consumed_attempt::<u64, &str>(Ok(None), true),
        ConsumedAttempt::Missing
    );
    assert_eq!(
        accept_consumed_attempt::<u64, &str>(Err("store"), false),
        ConsumedAttempt::StoreError("store")
    );
}

#[test]
fn callback_credit_admission_keeps_existing_owners() {
    use cma_auth::{
        auth::records::RegistrationDecision,
        login_callback_rules::{select_callback_registration, CallbackRegistration},
    };

    assert_eq!(
        select_callback_registration::<&str>(Ok(RegistrationDecision::Existing)),
        CallbackRegistration::Proceed
    );
    assert_eq!(
        select_callback_registration::<&str>(Ok(RegistrationDecision::Admitted)),
        CallbackRegistration::Proceed
    );
    assert_eq!(
        select_callback_registration::<&str>(Ok(RegistrationDecision::Closed)),
        CallbackRegistration::Closed
    );
    assert_eq!(
        select_callback_registration(Err("store")),
        CallbackRegistration::Failed("store")
    );
}

#[test]
fn callback_releases_only_the_successful_attempt() {
    use cma_auth::login_callback_rules::callback_release;

    assert_eq!(
        callback_release::<_, &str>(Ok(()), Some("/usage"), Some(17)),
        Some(("/usage", Some(17)))
    );
    assert_eq!(
        callback_release::<u64, &str>(Ok(()), None, None),
        Some(("/", None))
    );
    assert_eq!(
        callback_release(Err("superseded"), Some("/usage"), Some(17)),
        None
    );
}

#[test]
fn callback_token_keeps_exact_fields_and_refuses_invalid_responses() {
    use cma_auth::login_callback_rules::{select_callback_token, CallbackToken};

    let accepted = select_callback_token::<()>(Ok(CallbackToken {
        access_token: " access ".to_owned(),
        refresh_token: Some(" refresh ".to_owned()),
        expires_in: Some(17),
    }))
    .expect("nonblank access token");
    assert_eq!(accepted.access_token, " access ");
    assert_eq!(accepted.refresh_token.as_deref(), Some(" refresh "));
    assert_eq!(accepted.expires_in, Some(17));

    let absent = select_callback_token::<()>(Ok(CallbackToken {
        access_token: "a".to_owned(),
        refresh_token: None,
        expires_in: None,
    }))
    .expect("optional fields can be absent");
    assert_eq!(absent.access_token, "a");
    assert_eq!(absent.refresh_token, None);
    assert_eq!(absent.expires_in, None);

    for blank in ["", " \u{2003}\t"] {
        assert!(select_callback_token::<()>(Ok(CallbackToken {
            access_token: blank.to_owned(),
            refresh_token: Some("refresh".to_owned()),
            expires_in: Some(17),
        }))
        .is_none());
    }
    assert!(select_callback_token(Err("invalid token response")).is_none());
}

#[test]
fn callback_persistence_keeps_stage_specific_refusals() {
    use cma_auth::login_callback_rules::{
        callback_persistence_refusal,
        CallbackPersistenceRefusal::{AuditUnavailable, SubjectWriteFailed},
        CallbackPersistenceStage::{Audit, Subject},
    };

    assert_eq!(callback_persistence_refusal::<u64>(Audit, Ok(())), None);
    assert_eq!(callback_persistence_refusal::<u64>(Subject, Ok(())), None);
    assert_eq!(
        callback_persistence_refusal(Audit, Err(23)),
        Some(AuditUnavailable)
    );
    assert_eq!(
        callback_persistence_refusal(Subject, Err(41)),
        Some(SubjectWriteFailed(41))
    );
}

#[test]
fn callback_provider_failures_keep_the_original_stage_and_error() {
    use cma_auth::login_callback_rules::{
        callback_provider_failure_code, observe_callback_provider, CallbackProviderStage::*,
    };

    for (stage, code) in [
        (Discovery, "identity_discovery_failed"),
        (Exchange, "identity_token_exchange_failed"),
        (Identity, "identity_resolution_failed"),
    ] {
        assert_eq!(callback_provider_failure_code(stage), code);
        assert_eq!(observe_callback_provider::<u64, _>(stage, Err(29)), Err((code, 29)));
        assert_eq!(observe_callback_provider::<_, u64>(stage, Ok(31)), Ok(31));
    }
}

#[test]
fn callback_uses_stored_or_derived_start_only_for_explicit_sign_in() {
    use cma_auth::login_callback_rules::{observe_callback_start, ExplicitStart::*};

    assert_eq!(observe_callback_start(Silent, Some(2), 0), None);
    assert_eq!(observe_callback_start(Stored(7), Some(2), 0), Some(7));
    assert_eq!(observe_callback_start(FromExpiry, Some(2), 0), Some(2));
    assert_eq!(observe_callback_start(FromExpiry, None, 1), Some(1));
}
