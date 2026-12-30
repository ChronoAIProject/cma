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
