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
    assert!(lifecycle_cancellation_settled("failed", None, None));
    assert!(!lifecycle_cancellation_settled("failed", None, Some("agent")));
    assert!(!lifecycle_cancellation_settled("ready", None, None));
    assert!(!lifecycle_cancellation_settled("failed", Some("sandbox"), None));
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

#[tokio::test]
async fn contextual_replay_reads_only_the_admitted_parent() {
    use cma_sandbox_ops::agent_lifecycle_admission::{
        authorize_replay_parent, ReplayParent, ReplayParentError,
    };
    use layer2_core::{
        resource_access::ResourceActor,
        sandbox::{SandboxServiceError, WorkspaceServiceError},
        Authorization, Caller, SandboxId, SubjectId,
    };
    use std::sync::Mutex;

    let caller = Caller::new(SubjectId("owner".into()), Authorization::none());
    let foreign_actor = ResourceActor::Human {
        subject: SubjectId("foreign".into()),
    };

    let observe = async |requested, actor, workspace_read, sandbox_read| {
        let calls = Mutex::new(Vec::new());
        let recorded_calls = &calls;
        let result = authorize_replay_parent(
            &caller,
            actor,
            requested,
            |id| async move {
                tokio::task::yield_now().await;
                recorded_calls
                    .lock()
                    .unwrap()
                    .push(format!("workspace:{}", id.as_str()));
                workspace_read
            },
            |id| async move {
                recorded_calls
                    .lock()
                    .unwrap()
                    .push(format!("sandbox:{}", id.as_str()));
                sandbox_read
            },
        )
        .await;
        (calls.into_inner().unwrap(), result)
    };
    let request = |workspace, sandbox, recorded_sandbox| ReplayParent {
        workspace,
        sandbox,
        recorded_sandbox,
    };
    let workspace = || Ok(SandboxId("s".into()));

    let (calls, result) = observe(
        request(None, None, None),
        Some(&foreign_actor),
        workspace(),
        Ok(()),
    )
    .await;
    assert!(calls.is_empty());
    assert!(result.is_ok());

    let (calls, result) = observe(
        request(Some("w"), None, None),
        Some(&foreign_actor),
        workspace(),
        Ok(()),
    )
    .await;
    assert!(calls.is_empty());
    assert!(matches!(result, Err(ReplayParentError::Forbidden)));

    let (calls, result) = observe(
        request(None, Some("s"), Some("foreign")),
        None,
        workspace(),
        Ok(()),
    )
    .await;
    assert!(calls.is_empty());
    assert!(matches!(result, Err(ReplayParentError::Forbidden)));

    let (calls, result) = observe(
        request(Some("w"), Some("explicit"), Some("foreign")),
        None,
        workspace(),
        Ok(()),
    )
    .await;
    assert_eq!(calls, ["workspace:w"]);
    assert!(matches!(result, Err(ReplayParentError::Forbidden)));

    let (calls, result) = observe(
        request(Some("w"), Some("explicit"), Some("s")),
        None,
        Err(WorkspaceServiceError::NotFound),
        Ok(()),
    )
    .await;
    assert_eq!(calls, ["workspace:w"]);
    assert!(matches!(
        result,
        Err(ReplayParentError::Workspace(
            WorkspaceServiceError::NotFound
        ))
    ));

    let (calls, result) = observe(
        request(Some("w"), Some("explicit"), Some("s")),
        None,
        workspace(),
        Ok(()),
    )
    .await;
    assert_eq!(calls, ["workspace:w", "sandbox:s"]);
    assert!(result.is_ok());

    let (calls, result) = observe(request(None, Some("s"), None), None, workspace(), Ok(())).await;
    assert_eq!(calls, ["sandbox:s"]);
    assert!(result.is_ok());

    let (calls, result) = observe(
        request(None, Some("s"), Some("s")),
        None,
        workspace(),
        Err(SandboxServiceError::NotFound),
    )
    .await;
    assert_eq!(calls, ["sandbox:s"]);
    assert!(matches!(result, Err(ReplayParentError::Forbidden)));

    for error in [
        SandboxServiceError::Forbidden,
        SandboxServiceError::Unavailable("read outage".into()),
        SandboxServiceError::ProfileNotFound,
    ] {
        let (calls, result) = observe(
            request(None, Some("s"), Some("s")),
            None,
            workspace(),
            Err(error.clone()),
        )
        .await;
        assert_eq!(calls, ["sandbox:s"]);
        assert!(matches!(result, Err(ReplayParentError::Sandbox(actual)) if actual == error));
    }
}
