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
