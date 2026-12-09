use super::*;
use layer2_core::{
    profiles::{content_digest, WorkspaceProfileRef},
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore, WorkspaceStore},
        Agent, AgentOrigin, SandboxOrigin, SandboxStatus, WorkspaceOrigin,
    },
    SandboxId, WorkspaceId,
};

/// Prepared adoption has a retained conversation and the exact profile child
/// of an origin-bound Sandbox. This is the startup lineage eligible for
/// reservation refresh while the Agent publishes Ready.
pub(super) async fn prepared_agent(store: &InMemorySandboxStore) -> Agent {
    let mut parent = store
        .get_sandbox(&SandboxId("sbx_route".into()))
        .await
        .unwrap()
        .unwrap();
    let mut workspace = store
        .get_workspace(&WorkspaceId("wks_route".into()))
        .await
        .unwrap()
        .unwrap();
    let origin = "fixture-prepared-launch".to_owned();
    let at = layer2_core::now_rfc3339();
    let at_ms = i64::try_from(layer2_core::seconds_from_rfc3339(&at).unwrap()).unwrap() * 1000;

    parent.id = SandboxId("sbx_prepared".into());
    parent.name = "prepared-research".into();
    parent.origin = SandboxOrigin::Lifecycle {
        operation_id: origin.clone(),
    };
    parent.status = SandboxStatus::Provisioning;
    parent.runtime.as_mut().unwrap().runtime_id = "runtime-prepared".into();
    parent.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        workspace.profile.id.clone(),
        workspace.profile.revision,
    )];
    parent.profile.digest = content_digest(&parent.profile.content).unwrap();
    parent.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        format!("create:{}", parent.id),
        MajorOpKind::ClaimPreparedSandbox,
        "fixture-member".into(),
        at_ms,
    ));
    store
        .admit_sandbox(
            SandboxAdmission::new(
                parent.clone(),
                SandboxAdmissionName::Exact(parent.name.clone()),
                8,
                at.clone(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let revision = parent.revision;
    parent.transition(SandboxStatus::Active, at, None).unwrap();
    store.save_sandbox(revision, parent.clone()).await.unwrap();

    workspace.id = WorkspaceId("wks_prepared".into());
    workspace.sandbox_id = parent.id.clone();
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    store.create_workspace(workspace.clone()).await.unwrap();

    let mut agent = fixtures::seeded_agent("agt_fixture", AgentStatus::Starting, 1, None);
    agent.sandbox_id = parent.id;
    agent.workspace_id = workspace.id;
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: origin,
    };
    agent.creation_key = format!("lifecycle:{}", content_digest(&agent.origin).unwrap());
    agent.ready_at = None;
    agent.work.warm_conversation_id = agent.conversation.conversation_id.take();
    agent.conversation.runtime_generation = None;
    agent.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        format!("start:{}", agent.id),
        MajorOpKind::StartAgent,
        "fixture-member".into(),
        at_ms,
    ));
    agent
}
