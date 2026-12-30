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
