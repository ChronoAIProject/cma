use super::super::agent_work_evidence_validation::validate_evidence;
use super::super::agent_work_transition_validation::PublicationKind;
use super::*;
use crate::sandbox::{SandboxSignInState, SandboxStatus};

#[test]
fn startup_notice_preserves_claim_identity_and_accepts_only_bounded_sign_in_evidence() {
    let (mut current, worktree) = claimed_operation(
        MajorOpKind::StartAgent,
        AgentStatus::Starting,
        WorktreeStatus::Creating,
    );
    let effect = current
        .operation_lease()
        .unwrap()
        .effect_keys(current.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    current
        .work
        .cleanup_debt
        .push(AgentCleanupDebt::open(effect.to_string(), "a".repeat(64)));
    let mut sandbox = crate::sandbox::lifecycle_test_support::sandbox();
    sandbox.id = current.sandbox_id.clone();
    sandbox.owner = current.owner.clone();
    sandbox.status = SandboxStatus::Active;
    sandbox.profile.content.model_access = crate::profiles::ModelAccess::OwnCredentials;
    sandbox.credential.sign_in = SandboxSignInState::NotRequired;
    let mutation = publication(
        &current,
        current.clone(),
        vec![AgentLogKind::SignInRequired {
            url: "https://login.example.test/device".into(),
            code: Some("fixture-code".into()),
            message: Some("Authenticate your account".into()),
        }],
        None,
        None,
    );
    let validation = |candidate: &AgentWorkMutation| {
        validate_evidence(
            &current,
            &worktree,
            candidate,
            PublicationKind::StartupNotice,
        )
    };
    assert_eq!(validation(&mutation), Ok(()));
    let next = super::super::apply_agent_sign_in(&sandbox, &current, &mutation)
        .unwrap()
        .unwrap();
    assert_eq!(next.credential.sign_in, SandboxSignInState::Required);
    assert_eq!(next.revision, sandbox.revision + 1);
    assert!(
        super::super::apply_agent_sign_in(&next, &current, &mutation)
            .unwrap()
            .is_none()
    );

    for field in [
        "empty-url",
        "long-url",
        "code-control",
        "long-message",
        "foreign-log",
    ] {
        let mut forged = mutation.clone();
        let AgentLogKind::SignInRequired { url, code, message } = &mut forged.agent_logs[0] else {
            unreachable!();
        };
        match field {
            "empty-url" => url.clear(),
            "long-url" => *url = "a".repeat(4097),
            "code-control" => *code = Some("bad\0value".into()),
            "long-message" => *message = Some("a".repeat(4097)),
            "foreign-log" => forged.agent_logs = vec![AgentLogKind::Deleted],
            _ => unreachable!(),
        }
        assert_eq!(
            validation(&forged),
            Err(SandboxStoreError::Conflict),
            "{field}"
        );
    }

    for debt in [
        None,
        Some(AgentCleanupDebt::open("foreign".into(), "a".repeat(64))),
    ] {
        let mut foreign = current.clone();
        foreign.work.cleanup_debt = debt.into_iter().collect();
        assert_eq!(
            super::super::apply_agent_sign_in(&sandbox, &foreign, &mutation),
            Err(SandboxStoreError::Conflict)
        );
    }

    let mut superseded = current.clone();
    superseded.hydrate_operation_lease(None);
    assert_eq!(
        super::super::apply_agent_sign_in(&sandbox, &superseded, &mutation),
        Err(SandboxStoreError::Conflict)
    );
    let mut wrong_fence = mutation.clone();
    wrong_fence.fence += 1;
    assert_eq!(
        super::super::apply_agent_sign_in(&sandbox, &current, &wrong_fence),
        Err(SandboxStoreError::Conflict)
    );
    let mut wrong_member = mutation;
    wrong_member.holder = "other-member".into();
    assert_eq!(
        super::super::apply_agent_sign_in(&sandbox, &current, &wrong_member),
        Err(SandboxStoreError::Conflict)
    );
}
