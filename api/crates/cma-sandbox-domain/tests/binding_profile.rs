use cma_sandbox_domain::binding::profile::{
    effective_binding_queue_lifetime, retained_configuration_digest, valid_queue_lifetime,
    SessionAffinity,
};

#[test]
fn retained_profile_helpers_keep_exact_default_and_limits() {
    assert!(SessionAffinity::Conversation.is_default());
    assert!(!SessionAffinity::SourceUser.is_default());
    assert_eq!(
        serde_json::to_string(&SessionAffinity::Conversation).unwrap(),
        "\"conversation\""
    );
    assert_eq!(
        serde_json::to_string(&SessionAffinity::SourceUser).unwrap(),
        "\"source_user\""
    );
    assert!(valid_queue_lifetime(None));
    assert!(valid_queue_lifetime(Some(1)));
    assert!(valid_queue_lifetime(Some(86_400)));
    assert!(!valid_queue_lifetime(Some(0)));
    assert!(!valid_queue_lifetime(Some(86_401)));
    assert_eq!(effective_binding_queue_lifetime(None), 300);
    assert_eq!(effective_binding_queue_lifetime(Some(0)), 0);
    assert_eq!(effective_binding_queue_lifetime(Some(86_400)), 86_400);
    assert_eq!(retained_configuration_digest(None, "legacy"), "legacy");
    assert_eq!(retained_configuration_digest(Some(""), "legacy"), "");
}
