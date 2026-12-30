use cma_sandbox_ops::lifecycle_validation_rules::*;

#[test]
fn lifecycle_name_rule() {
    assert!(lifecycle_name(true, 80, 64, false));
    assert!(!lifecycle_name(true, 80, 65, false));
    assert!(!lifecycle_name(true, 81, 64, false));
    assert!(!lifecycle_name(false, 4, 4, false));
    assert!(!lifecycle_name(true, 4, 4, true));
}
#[test]
fn lifecycle_message_rule() {
    assert!(lifecycle_message(true, 262_144, 262_144));
    assert!(!lifecycle_message(true, 262_145, 262_144));
    assert!(!lifecycle_message(false, 10, 262_144));
}
#[test]
fn lifecycle_context_rule() {
    assert_eq!(
        lifecycle_context(false, true, true, false),
        ContextDecision::Allowed
    );
    assert_eq!(
        lifecycle_context(true, true, true, true),
        ContextDecision::RepositoryNeedsNew
    );
    assert_eq!(
        lifecycle_context(true, false, true, true),
        ContextDecision::ChooseOne
    );
}
#[test]
fn lifecycle_identifier_rule() {
    assert!(lifecycle_identifier(b"a", 1));
    assert!(lifecycle_identifier(b"A_c-9", 5));
    assert!(!lifecycle_identifier(b"/", 1));
    assert!(!lifecycle_identifier(b"ab", 1));
    assert!(!lifecycle_identifier(b"", 5));
}
#[test]
fn lifecycle_repository_url_rule() {
    let clean = RepositoryUrlFacts {
        https: true,
        github: true,
        no_username: true,
        no_password: true,
        no_port: true,
        no_query: true,
        no_fragment: true,
        segments: 2,
        strict_task: true,
        valid_task_segments: true,
    };
    assert!(lifecycle_repository_url(clean));
    assert!(!lifecycle_repository_url(RepositoryUrlFacts {
        no_password: false,
        ..clean
    }));
    assert!(!lifecycle_repository_url(RepositoryUrlFacts {
        valid_task_segments: false,
        ..clean
    }));
    assert!(lifecycle_repository_url(RepositoryUrlFacts {
        strict_task: false,
        valid_task_segments: false,
        ..clean
    }));
}
#[test]
fn lifecycle_repository_ref_rule() {
    assert!(lifecycle_repository_ref(255, false, false, false));
    assert!(!lifecycle_repository_ref(128, false, true, false));
    assert!(!lifecycle_repository_ref(256, false, false, true));
}
#[test]
fn lifecycle_service_limit_rule() {
    assert!(lifecycle_service_limit(64));
    assert!(!lifecycle_service_limit(65));
}
#[test]
fn lifecycle_service_append_rule() {
    assert!(lifecycle_service_append(true, true));
    assert!(lifecycle_service_append(false, false));
    assert!(!lifecycle_service_append(false, true));
}
#[test]
fn recorded_lifecycle_agent_rule() {
    assert!(recorded_lifecycle_agent("s", "w", Some("op"), "s", "w", "op"));
    assert!(!recorded_lifecycle_agent("s", "w", Some("old"), "s", "w", "op"));
    assert!(!recorded_lifecycle_agent("s", "other", Some("op"), "s", "w", "op"));
    assert!(!recorded_lifecycle_agent("other", "w", Some("op"), "s", "w", "op"));
    assert!(!recorded_lifecycle_agent("s", "w", None, "s", "w", "op"));
}
