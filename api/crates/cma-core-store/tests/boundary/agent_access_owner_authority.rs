use cma_core_store::agent_access_requests::valid_owner_authorization;
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;

#[test]
fn owner_authority_preserves_policy_and_retained_credential_grammar() {
    let api_id = "ab01".repeat(16);
    let mut authorization = AgentAuthorizationRevision {
        authority_id: "personal:owner".into(),
        policy_revision: 1,
        grant_revision: None,
        replay_principal: None,
    };
    assert!(valid_owner_authorization(&authorization));
    authorization.policy_revision = 0;
    assert!(!valid_owner_authorization(&authorization));
    authorization.policy_revision = 1;
    authorization.grant_revision = Some(0);
    assert!(!valid_owner_authorization(&authorization));
    authorization.grant_revision = None;
    authorization.replay_principal = Some(String::new());
    assert!(!valid_owner_authorization(&authorization));
    authorization.replay_principal = None;

    for (identity, accepted) in [
        ("personal:名".into(), true),
        ("personal: ".into(), true),
        ("personal:scope:member".into(), true),
        ("personal:".into(), false),
        ("personal:line\nbreak".into(), false),
        ("personal:member\u{0085}".into(), false),
        ("personal-owner".into(), false),
        (format!("owner-api:{api_id}:1"), true),
        (format!("owner-api:{api_id}:+001"), true),
        (format!("owner-api:{api_id}:18446744073709551615"), true),
        (format!("owner-api:{api_id}:18446744073709551616"), false),
        (format!("owner-api:{api_id}:0"), false),
        (format!("owner-api:{api_id}:"), false),
        (format!("owner-api:{api_id}:-1"), false),
        (format!("owner-api:{api_id}: 1"), false),
        (format!("owner-api:{api_id}:1:2"), false),
        (format!("owner-api:{api_id}\n:1"), false),
        (format!("owner-api:{}:1", &api_id[..63]), false),
        (format!("owner-api:{api_id}a:1"), false),
        (format!("owner-api:{}:1", api_id.to_uppercase()), false),
    ] {
        authorization.authority_id = identity;
        assert_eq!(
            valid_owner_authorization(&authorization),
            accepted,
            "{:?}",
            authorization.authority_id
        );
    }
}
