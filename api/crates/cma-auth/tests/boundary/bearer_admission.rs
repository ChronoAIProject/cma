use cma_auth::credential_claims::{bearer_header_is_valid, credential_parts, request_proof_type};

#[test]
fn header_requires_exact_bearer_scheme_and_visible_credential() {
    assert!(bearer_header_is_valid(b"bEaReR !~", false));
    assert!(bearer_header_is_valid(b"Bearer abc+/_=", false));
    assert!(!bearer_header_is_valid(b"Bearer abc", true));
    for invalid in [
        b"Bearer ".as_slice(),
        b"Bearer  abc",
        b"Bearer abc ",
        b"Bearer\tabc",
        b"Bearer a\tb",
        b"Bearer a\x7f",
        b"Bearer a\x80",
        b"Key abc",
    ] {
        assert!(!bearer_header_is_valid(invalid, false), "{invalid:?}");
    }
}

#[test]
fn request_proof_requires_the_full_provider_label() {
    assert!(request_proof_type(Some("nyxid-resource-request+jwt")));
    assert!(!request_proof_type(Some("nyxid-resource-request")));
    assert!(!request_proof_type(Some("NYXID-resource-request+jwt")));
    assert!(!request_proof_type(None));
}

#[test]
fn compact_token_requires_two_exact_dot_positions() {
    assert_eq!(credential_parts(b"a.bc.def"), Some((1, 4)));
    assert_eq!(credential_parts(b".."), Some((0, 1)));
    assert_eq!(credential_parts("é.三.ø".as_bytes()), Some((2, 6)));
    assert_eq!(credential_parts(b"a.b"), None);
    assert_eq!(credential_parts(b"a.b.c.d"), None);
    assert_eq!(credential_parts(b"abc"), None);
}

#[test]
fn bearer_preparse_routes_only_bounded_agent_keys() {
    use cma_auth::credential_claims::{bearer_decode_plan, BearerDecodePlan, BearerPurpose};

    for token in ["nyx_key", "nyxid_ag_key"] {
        assert_eq!(
            bearer_decode_plan(BearerPurpose::IndependentCommand, token),
            BearerDecodePlan::AgentKey
        );
        assert_eq!(
            bearer_decode_plan(BearerPurpose::Personal, token),
            BearerDecodePlan::Inspect
        );
    }
    let key_at_limit = format!("nyx_{}", "a".repeat(65536 - 4));
    assert_eq!(
        bearer_decode_plan(BearerPurpose::IndependentCommand, &key_at_limit),
        BearerDecodePlan::AgentKey
    );
    assert_eq!(
        bearer_decode_plan(BearerPurpose::IndependentCommand, &(key_at_limit + "a")),
        BearerDecodePlan::Refuse
    );
    assert_eq!(
        bearer_decode_plan(BearerPurpose::Ambient, &"é".repeat(32768)),
        BearerDecodePlan::Inspect
    );
    assert_eq!(
        bearer_decode_plan(BearerPurpose::Ambient, &"é".repeat(32769)),
        BearerDecodePlan::Refuse
    );
}

#[test]
fn metadata_policy_keeps_each_authority_distinct() {
    use cma_auth::credential_claims::{
        bearer_metadata_allowed, BearerPurpose, JwtClaims, ParsedBearer, TokenType,
    };

    for (purpose, opaque, malformed, ordinary, service) in [
        (BearerPurpose::Ambient, true, true, true, true),
        (BearerPurpose::Personal, true, false, true, false),
        (BearerPurpose::IndependentCommand, false, false, true, false),
    ] {
        assert_eq!(
            bearer_metadata_allowed(purpose, &ParsedBearer::Opaque),
            opaque
        );
        assert_eq!(
            bearer_metadata_allowed(purpose, &ParsedBearer::UnreadableClaims),
            malformed
        );
        assert!(!bearer_metadata_allowed(
            purpose,
            &ParsedBearer::RequestProof
        ));
        assert_eq!(
            bearer_metadata_allowed(
                purpose,
                &ParsedBearer::Claims(JwtClaims {
                    token_type: TokenType::Access,
                    restricted: 0,
                })
            ),
            ordinary
        );
        assert_eq!(
            bearer_metadata_allowed(
                purpose,
                &ParsedBearer::Claims(JwtClaims {
                    token_type: TokenType::Access,
                    restricted: 1 << 8,
                })
            ),
            service
        );
    }
}

#[test]
fn verification_uses_the_same_domain_and_budget() {
    use cma_auth::credential_claims::{bearer_flight_domain, bearer_flight_plan, BearerUse};

    for usage in [
        BearerUse::Request,
        BearerUse::Read,
        BearerUse::Poll,
        BearerUse::Submission,
    ] {
        assert_eq!(
            bearer_flight_domain(usage),
            "independent-bearer-verification"
        );
    }
    assert_eq!(
        bearer_flight_domain(BearerUse::Profile),
        "independent-bearer-profile-verification"
    );
    let interactive = bearer_flight_plan(BearerUse::Request, false, 5, 5);
    assert!(!interactive.paced && !interactive.two_checks && interactive.reuse_caller_start);
    let short = bearer_flight_plan(BearerUse::Request, true, 4, 5);
    assert!(short.two_checks && !short.reuse_caller_start && !short.signal_submission);
    let submission = bearer_flight_plan(BearerUse::Submission, false, 5, 5);
    assert!(submission.paced && submission.two_checks && submission.signal_submission);
    assert!(!submission.reuse_caller_start);
    let poll = bearer_flight_plan(BearerUse::Poll, false, 5, 5);
    assert!(poll.paced && !poll.two_checks && !poll.signal_submission && !poll.reuse_caller_start);
}

#[test]
fn poll_receipts_require_the_live_leader_and_actual_key() {
    use cma_auth::credential_claims::{
        bearer_may_poll_locally, bearer_poll_receipt, bearer_receipt_key_matches,
        BearerPollReceipt, BearerUse,
    };

    assert!(bearer_may_poll_locally(BearerUse::Poll));
    assert!(!bearer_may_poll_locally(BearerUse::Read));
    assert!(!bearer_may_poll_locally(BearerUse::Request));
    assert_eq!(
        bearer_poll_receipt(false, "led", BearerUse::Profile),
        BearerPollReceipt::PublishWithReadKey
    );
    assert_eq!(
        bearer_poll_receipt(false, "led", BearerUse::Read),
        BearerPollReceipt::PublishWithCurrentKey
    );
    assert_eq!(
        bearer_poll_receipt(true, "led", BearerUse::Profile),
        BearerPollReceipt::Leave
    );
    assert_eq!(
        bearer_poll_receipt(false, "shared", BearerUse::Profile),
        BearerPollReceipt::Leave
    );
    let key = [0; 32];
    let mut different = key;
    different[31] = 1;
    assert!(bearer_receipt_key_matches(&key, &key));
    assert!(!bearer_receipt_key_matches(&key, &different));
}

#[test]
fn command_scope_releases_only_current_receipts() {
    use cma_auth::credential_claims::{command_receipt_candidate, scope_receipt_publication};

    let selected = [7; 32];
    assert!(command_receipt_candidate(&selected, Some(&selected)));
    assert!(!command_receipt_candidate(&selected, None));
    assert!(!command_receipt_candidate(&selected, Some(&[1; 32])));
    let admitted = scope_receipt_publication(42, vec!["first", "second"], None);
    assert!(admitted.publish);
    assert_eq!(admitted.value, 42);
    assert_eq!(admitted.receipts, vec!["first", "second"]);
    let stale = scope_receipt_publication(42, vec!["first", "second"], Some(1));
    assert!(!stale.publish);
    assert_eq!(stale.value, 42);
    assert_eq!(stale.receipts, vec!["first", "second"]);
    assert!(scope_receipt_publication(42, Vec::<String>::new(), None).publish);
}

#[test]
fn verification_deadline_preserves_the_clock_observation() {
    use cma_auth::credential_claims::verification_remaining;
    use std::time::{Duration, SystemTime};

    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(29);
    let future = now + Duration::from_nanos(37);
    assert_eq!(
        verification_remaining(Some(future.duration_since(now))).unwrap(),
        Some(Duration::from_nanos(37))
    );
    assert_eq!(
        verification_remaining(Some(now.duration_since(now))).unwrap(),
        Some(Duration::ZERO)
    );
    assert!(verification_remaining(Some(now.duration_since(future))).is_err());
    assert_eq!(verification_remaining::<Duration, ()>(None), Ok(None));
}
