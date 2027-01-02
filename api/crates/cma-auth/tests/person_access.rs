use cma_auth::person_access::{handle_answer, renewal, HandleAnswer, Renewal};
use cma_auth::{AccessHandle, DurableSubjectTokens, SecretValue};

#[test]
fn renewal_prefers_a_working_sign_in_then_a_handle() {
    use Renewal::{Absent, Handle, SignIn};
    assert_eq!(renewal(false, false), Absent);
    assert_eq!(renewal(false, true), Handle);
    assert_eq!(renewal(true, true), SignIn);
    assert_eq!(renewal(true, false), SignIn);

    let mut state = cma_auth::SubjectAuthState::new(
        layer2_core::SubjectId::new("fixture-owner"),
        layer2_core::Authorization::none(),
        Default::default(),
        None,
    );
    assert_eq!(state.renewal(), Absent);
    assert!(state.access_handle.is_none());
    for (refresh, with_binding, without_binding) in [
        (None, Handle, Absent),
        (Some(""), Handle, Absent),
        (Some(" \t"), Handle, Absent),
        (Some("fixture-refresh"), SignIn, SignIn),
    ] {
        state.tokens = Some(DurableSubjectTokens {
            access_token: SecretValue::new("fixture-access".into()),
            refresh_token: refresh.map(|s| SecretValue::new(s.into())),
            expires_at: std::time::SystemTime::UNIX_EPOCH,
        });
        state.access_handle = Some(AccessHandle {
            binding_id: SecretValue::new("fixture-binding".into()),
            signing_key: SecretValue::new("fixture-signing-material".into()),
        });
        assert_eq!(state.renewal(), with_binding);
        let diagnostic = format!("{state:?}");
        for hidden in [
            "fixture-binding",
            "fixture-signing-material",
            "fixture-refresh",
            "fixture-access",
        ] {
            assert!(!diagnostic.contains(hidden));
        }
        let tokens = state.tokens.take();
        assert!(matches!(
            state.validate(),
            Err(layer2_core::StoreError::Malformed(_))
        ));
        state.revision = 2;
        assert!(matches!(
            state.validate_replacement(1),
            Err(layer2_core::StoreError::Malformed(_))
        ));
        state.access_handle = None;
        state.tokens = tokens;
        state.validate_replacement(1).unwrap();
        assert_eq!(state.renewal(), without_binding);
    }
}

#[test]
fn only_the_named_bad_grant_ends_a_binding() {
    use HandleAnswer::{Ended, Token, Unclear};
    for token in [false, true] {
        for code in [
            None,
            Some("invalid_grant"),
            Some("invalid_grant "),
            Some("consent_required"),
            Some("account_inactive"),
            Some("proof_used"),
            Some("other"),
        ] {
            assert_eq!(
                handle_answer(200, code, token),
                if token && code.is_none() {
                    Token
                } else {
                    Unclear
                }
            );
            assert_eq!(
                handle_answer(400, code, token),
                if !token && code == Some("invalid_grant") {
                    Ended
                } else {
                    Unclear
                }
            );
            for status in [
                0,
                199,
                201,
                204,
                399,
                401,
                403,
                409,
                429,
                500,
                503,
                u16::MAX,
            ] {
                assert_eq!(handle_answer(status, code, token), Unclear);
            }
        }
    }
}
