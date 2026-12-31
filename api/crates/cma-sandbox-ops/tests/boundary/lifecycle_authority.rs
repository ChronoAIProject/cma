use cma_sandbox_ops::lifecycle_authority_rules::*;

#[test]
fn lifecycle_creation_granted_rule() {
    assert!(lifecycle_creation_granted(true, false, true, false));
    assert!(!lifecycle_creation_granted(true, false, false, false));
    assert!(!lifecycle_creation_granted(false, true, true, false));
}

#[test]
fn lifecycle_submission_fenced_rule() {
    assert!(lifecycle_submission_fenced(true, false, true));
    assert!(lifecycle_submission_fenced(true, true, false));
    assert!(lifecycle_submission_fenced(false, false, false));
    assert!(!lifecycle_submission_fenced(true, false, false));
}

#[test]
fn lifecycle_replay_qualification_rule() {
    let wire = Some(("deployment", "digest"));
    assert_eq!(
        lifecycle_replay_qualification(Some("op"), "op", wire, "deployment", "digest"),
        ReplayQualification::Allowed
    );
    assert_eq!(
        lifecycle_replay_qualification(None, "op", wire, "deployment", "digest"),
        ReplayQualification::Allowed
    );
    assert_eq!(
        lifecycle_replay_qualification(None, "op", None, "deployment", "digest"),
        ReplayQualification::MissingWire
    );
    assert_eq!(
        lifecycle_replay_qualification(Some("old"), "op", None, "deployment", "digest"),
        ReplayQualification::StaleFence
    );
    assert_eq!(
        lifecycle_replay_qualification(Some("old"), "op", wire, "deployment", "digest"),
        ReplayQualification::StaleFence
    );
    assert_eq!(
        lifecycle_replay_qualification(Some("op"), "op", wire, "other", "digest"),
        ReplayQualification::MissingWire
    );
    assert_eq!(
        lifecycle_replay_qualification(Some("op"), "op", wire, "deployment", "changed"),
        ReplayQualification::MissingWire
    );
}

#[test]
fn lifecycle_retained_parent_rule() {
    assert!(lifecycle_retained_parent(None, "sandbox"));
    assert!(lifecycle_retained_parent(Some("sandbox"), "sandbox"));
    assert!(!lifecycle_retained_parent(Some("foreign"), "sandbox"));
}

#[test]
fn lifecycle_takeover_eligible_rule() {
    assert!(lifecycle_takeover_eligible(
        Some(4),
        &[4],
        false,
        "old",
        &[]
    ));
    assert!(lifecycle_takeover_eligible(None, &[4], true, "old", &[]));
    assert!(!lifecycle_takeover_eligible(
        Some(9),
        &[4],
        true,
        "old",
        &[]
    ));
    assert!(!lifecycle_takeover_eligible(None, &[4], false, "old", &[]));
    assert!(!lifecycle_takeover_eligible(
        Some(4),
        &[4],
        false,
        "old",
        &["old".into()]
    ));
    assert!(lifecycle_takeover_eligible(
        Some(4),
        &[4],
        false,
        "old",
        &["other".into()]
    ));
}

#[test]
fn lifecycle_cancellation_settled_rule() {
    assert!(lifecycle_cancellation_settled(true, false, false));
    assert!(!lifecycle_cancellation_settled(true, false, true));
    assert!(!lifecycle_cancellation_settled(false, false, false));
    assert!(!lifecycle_cancellation_settled(true, true, false));
}

#[test]
fn lifecycle_terminal_state_rule() {
    assert_eq!(
        lifecycle_terminal_state(false, false, true),
        TerminalState::Ready
    );
    assert_eq!(
        lifecycle_terminal_state(true, true, true),
        TerminalState::Limit
    );
    assert_eq!(
        lifecycle_terminal_state(false, true, true),
        TerminalState::Conflict
    );
    assert_eq!(
        lifecycle_terminal_state(false, false, false),
        TerminalState::Incomplete
    );
}

#[test]
fn lifecycle_repository_setup_allowed_rule() {
    assert!(lifecycle_repository_setup_allowed(false, false, true));
    assert!(lifecycle_repository_setup_allowed(true, true, false));
    assert!(!lifecycle_repository_setup_allowed(true, true, true));
    assert!(!lifecycle_repository_setup_allowed(true, false, false));
}

#[test]
fn lifecycle_pin_image_rule() {
    assert!(!lifecycle_pin_image(false, false, false, false));
    assert!(lifecycle_pin_image(true, false, false, false));
    assert!(lifecycle_pin_image(false, false, true, false));
    assert!(lifecycle_pin_image(false, false, false, true));
    assert!(lifecycle_pin_image(false, true, false, false));
}

#[test]
fn lifecycle_add_github_scope_rule() {
    assert!(lifecycle_add_github_scope(false, true, false));
    assert!(!lifecycle_add_github_scope(true, true, false));
    assert!(!lifecycle_add_github_scope(false, true, true));
    assert!(!lifecycle_add_github_scope(false, false, false));
}

#[test]
fn lifecycle_contextual_replay_rule() {
    use ContextualReplay::*;
    assert_eq!(
        lifecycle_contextual_replay(true, None, "owner"),
        ObserveParent
    );
    assert_eq!(
        lifecycle_contextual_replay(true, Some(Some("owner")), "owner"),
        ObserveParent
    );
    assert_eq!(
        lifecycle_contextual_replay(true, Some(Some("other")), "owner"),
        Forbidden
    );
    assert_eq!(
        lifecycle_contextual_replay(true, Some(None), "owner"),
        Forbidden
    );
    assert_eq!(
        lifecycle_contextual_replay(false, Some(None), "owner"),
        NoParent
    );
}

#[test]
fn lifecycle_contextual_parent_rule() {
    assert_eq!(
        lifecycle_contextual_parent(None, None, Some(None), "owner"),
        ContextualParent::NoParent
    );
    assert_eq!(
        lifecycle_contextual_parent(None, Some("sandbox"), None, "owner"),
        ContextualParent::Sandbox("sandbox")
    );
    assert_eq!(
        lifecycle_contextual_parent(
            Some("workspace"),
            Some("sandbox"),
            Some(Some("owner")),
            "owner"
        ),
        ContextualParent::Workspace("workspace")
    );
    assert_eq!(
        lifecycle_contextual_parent(Some("workspace"), None, Some(Some("foreign")), "owner"),
        ContextualParent::Forbidden
    );
    assert_eq!(
        lifecycle_contextual_parent(Some("workspace"), None, Some(None), "owner"),
        ContextualParent::Forbidden
    );
}
