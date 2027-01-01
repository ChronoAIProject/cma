use cma_sandbox_ops::agent_worker::support::{
    context::read_context_parents,
    context_rules::{
        combine_agent_context_parents, context_needs_restore_check, context_parent_admission,
        AgentContextAdmission, AgentContextParentError,
    },
};
use layer2_core::sandbox::{
    store::{InMemorySandboxStore, SandboxStore},
    SandboxStatus,
};

#[test]
fn parent_aggregation_keeps_original_values_and_first_refusal() {
    let present = combine_agent_context_parents::<_, _, _, &str>(
        Ok(Some("original Sandbox")),
        Ok(Some(8)),
        Ok(Some(false)),
    );
    assert_eq!(present, Ok(("original Sandbox", 8, false)));
    assert_eq!(
        combine_agent_context_parents::<u8, u8, u8, _>(
            Err("sandbox"),
            Err("workspace"),
            Err("worktree")
        ),
        Err(AgentContextParentError::Store("sandbox")),
    );
    assert_eq!(
        combine_agent_context_parents::<u8, u8, u8, _>(
            Ok(Some(1)),
            Err("workspace"),
            Err("worktree")
        ),
        Err(AgentContextParentError::Store("workspace")),
    );
    assert_eq!(
        combine_agent_context_parents::<u8, u8, u8, _>(Ok(Some(1)), Ok(None), Err("worktree")),
        Err(AgentContextParentError::Missing),
    );
    assert_eq!(
        combine_agent_context_parents::<u8, u8, u8, _>(Ok(Some(1)), Ok(Some(2)), Err("worktree")),
        Err(AgentContextParentError::Store("worktree")),
    );
}

#[tokio::test]
async fn parent_reads_preserve_the_original_store_error_order() {
    let store = InMemorySandboxStore::default();
    let (mut parent, _) = super::runtime_authority_fixture();
    let mut agent = super::skill_cases::fixture_agent();
    parent.revision = 1;
    agent.sandbox_id = parent.id.clone();
    let error = read_context_parents(&store, &agent, None)
        .await
        .unwrap_err();
    assert_eq!(error.class(), "agent_parent_missing");

    store.create_sandbox(parent.clone()).await.unwrap();
    let error = read_context_parents(&store, &agent, None)
        .await
        .unwrap_err();
    assert_eq!(error.class(), "agent_parent_missing");
    let error = read_context_parents(&InMemorySandboxStore::default(), &agent, Some(parent))
        .await
        .unwrap_err();
    assert_eq!(error.class(), "agent_parent_missing");
}

#[test]
fn rotation_precedes_checkpoint_hold() {
    use AgentContextAdmission::{Checkpoint, Ready, Updating};

    assert!(!context_needs_restore_check(SandboxStatus::Active));
    assert!(context_needs_restore_check(SandboxStatus::Rotating));
    assert_eq!(
        context_parent_admission(SandboxStatus::Active, Some(false), false),
        Ready
    );
    assert_eq!(
        context_parent_admission(SandboxStatus::Active, None, true),
        Checkpoint
    );
    assert_eq!(
        context_parent_admission(SandboxStatus::Rotating, None, true),
        Updating
    );
    assert_eq!(
        context_parent_admission(SandboxStatus::Rotating, Some(false), true),
        Updating
    );
    assert_eq!(
        context_parent_admission(SandboxStatus::Rotating, Some(true), true),
        Checkpoint
    );
    assert_eq!(
        context_parent_admission(SandboxStatus::Rotating, Some(true), false),
        Ready
    );
}
