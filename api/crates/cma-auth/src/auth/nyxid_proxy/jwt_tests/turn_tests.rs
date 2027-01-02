use super::*;

#[test]
fn a_signed_turn_reference_preserves_the_agent_identity_and_permissions() {
    let at = now();
    for key in [json!("key-1"), Value::Null] {
        let mut value = with(
            at,
            json!({"principal_kind":"agent", "owner_sub":OWNER,
            "agent_id":"thread-agent", "api_key_id":key}),
        );
        let original = verified(&value, at);
        for id in ["turn".to_owned(), "x".repeat(256)] {
            value["owner_turn"] = json!(id);
            let signed = verified(&value, at);
            assert_eq!(signed.subject, original.subject);
            assert_eq!(signed.agent_key, original.agent_key);
            assert_eq!(signed.person, original.person);
            assert_eq!(signed.permissions, original.permissions);
        }
        for id in [
            String::new(),
            "x".repeat(257),
            "a b".into(),
            "turn\n".into(),
        ] {
            value["owner_turn"] = json!(id);
            assert_eq!(
                verify_locally(&Signer::primary().token(&value, "key-1"), at).unwrap_err(),
                VerifyError::Rejected("token_claims")
            );
        }
    }
}
