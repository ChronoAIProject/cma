use std::path::PathBuf;

use axum::http::StatusCode;
use cma_runtime_wire::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeResponse, InitializeWorkspacePayload,
    InitializeWorkspaceResponse, MutationRefusal, RemoveWorkspacePayload, RemoveWorkspaceResponse,
    BOOTSTRAP_RUNTIME_PATH, INITIALIZE_WORKSPACE_PATH, REMOVE_WORKSPACE_PATH,
};
use cma_runtime_wire::wire::FencedReceipt;
use sha2::{Digest, Sha256};

use super::indexed_tests::fixture::{
    commands, fenced_v4, receipt, restart_after_ledger_release, retained_config, submit,
    test_credential, workspace_plan,
};
use super::*;
use crate::mutation_ledger::{
    Descendants, Mutation, MutationEntry, MutationLifetime, MutationScope,
};

const WORKSPACE: &str = "workspace-authority";
const PROJECT: &str = "authority-project";
const SLOT: &str = "agent-authority";

struct Fixture {
    root: PathBuf,
    config: RuntimeConfig,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-supervisor-authority-{}", uuid::Uuid::new_v4()));
        let config = retained_config(&root);
        Self { root, config }
    }

    async fn start(&self) -> Arc<Supervisor> {
        Supervisor::start(self.config.clone(), SupervisorBoundary::default())
            .await
            .unwrap()
    }

    async fn provision(&self) -> Arc<Supervisor> {
        let supervisor = self.start().await;
        let _: BootstrapRuntimeResponse = receipt(
            submit(
                &supervisor,
                BOOTSTRAP_RUNTIME_PATH,
                &fenced_v4(
                    &supervisor,
                    1,
                    1,
                    None,
                    BootstrapRuntimePayload {
                        rt_op_id: effect_key("bootstrap"),
                        credential: test_credential(),
                        install: commands(),
                        default_workspace: workspace_plan("default-workspace", "default-project"),
                    },
                ),
            )
            .await,
        );
        supervisor
    }

    async fn assert_absent(&self, supervisor: &Supervisor) {
        assert!(!self.config.home.join(PROJECT).exists());
        assert!(!self.config.agent_home(SLOT).exists());
        assert!(supervisor.bridge(SLOT).await.is_none());
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

fn effect_key(action: &str) -> String {
    format!("{:x}", Sha256::digest(action))
}

fn initialize() -> InitializeWorkspacePayload {
    InitializeWorkspacePayload {
        rt_op_id: effect_key("initialize"),
        workspace: workspace_plan(WORKSPACE, PROJECT),
        setup: commands(),
    }
}

fn remove() -> RemoveWorkspacePayload {
    RemoveWorkspacePayload {
        rt_op_id: effect_key("remove"),
        workspace_id: WORKSPACE.into(),
        name: PROJECT.into(),
        agent_slots: Vec::new(),
    }
}

fn child(supervisor: &Supervisor, originating_fence: u64) -> Mutation {
    Mutation {
        scope: MutationScope::AgentSlot {
            workspace: WORKSPACE.into(),
            slot: SLOT.into(),
        },
        action: "open_agent_complete",
        rt_op_id: effect_key("open"),
        originating_fence,
        fingerprint: Sha256::digest(b"start agent home, worktree and process").into(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Runtime {
            boot_id: supervisor.boot_id().into(),
        },
        historical_workspace: Some(PROJECT.into()),
        historical_worktree: Some(SLOT.into()),
    }
}

async fn remove_workspace(supervisor: &Arc<Supervisor>, fence: u64) -> RemoveWorkspaceResponse {
    receipt(
        submit(
            supervisor,
            REMOVE_WORKSPACE_PATH,
            &fenced_v4(supervisor, fence, fence, None, remove()),
        )
        .await,
    )
}

async fn initialize_workspace(
    supervisor: &Arc<Supervisor>,
    fence: u64,
    origin: u64,
) -> (StatusCode, serde_json::Value) {
    submit(
        supervisor,
        INITIALIZE_WORKSPACE_PATH,
        &fenced_v4(supervisor, fence, origin, None, initialize()),
    )
    .await
}

async fn assert_child_refused(supervisor: &Supervisor) {
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    for fence in [19, 20] {
        assert_eq!(
            ledger
                .admit_mutation(fence, child(supervisor, fence))
                .await
                .unwrap_err()
                .code,
            "runtime_mutation_parent_superseded"
        );
    }
}

#[tokio::test]
async fn cleanup_blocks_delayed_creates_for_every_resource_across_restart() {
    let fixture = Fixture::new();
    let supervisor = fixture.provision().await;
    let _: InitializeWorkspaceResponse = receipt(initialize_workspace(&supervisor, 1, 1).await);
    assert_eq!(
        remove_workspace(&supervisor, 20).await.receipt.workspace_id,
        WORKSPACE
    );

    let boot = supervisor.boot_id().to_owned();
    assert_child_refused(&supervisor).await;
    fixture.assert_absent(&supervisor).await;

    let supervisor = restart_after_ledger_release(supervisor).await;
    assert_ne!(supervisor.boot_id(), boot);
    assert_child_refused(&supervisor).await;
    fixture.assert_absent(&supervisor).await;
}

#[tokio::test]
async fn newer_cleanup_supersedes_a_started_create_before_restart_recovery() {
    let fixture = Fixture::new();
    let supervisor = fixture.provision().await;
    let _: InitializeWorkspaceResponse = receipt(initialize_workspace(&supervisor, 1, 1).await);
    let ledger = supervisor.mutations.mutation_ledger().unwrap();
    let permit = ledger
        .admit_mutation(19, child(&supervisor, 19))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    let removed = remove_workspace(&supervisor, 20).await;
    let supervisor = restart_after_ledger_release(supervisor).await;

    let error = supervisor
        .mutations
        .mutation_ledger()
        .unwrap()
        .publish_mutation(&permit, || -> Result<()> {
            panic!("the superseded publication ran after restart")
        })
        .await
        .unwrap_err();
    assert_eq!(error.code, "runtime_mutation_parent_superseded");
    assert_eq!(
        supervisor
            .mutations
            .mutation_ledger()
            .unwrap()
            .admit_mutation(19, child(&supervisor, 19))
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_parent_superseded"
    );
    fixture.assert_absent(&supervisor).await;
    assert_eq!(remove_workspace(&supervisor, 20).await, removed);
}

#[tokio::test]
async fn exact_completed_retry_uses_the_new_authority_fence() {
    let fixture = Fixture::new();
    let supervisor = fixture.provision().await;
    let first: InitializeWorkspaceResponse = receipt(initialize_workspace(&supervisor, 7, 7).await);
    let replay: InitializeWorkspaceResponse =
        receipt(initialize_workspace(&supervisor, 9, 7).await);
    assert_eq!(first.authority_fence, 7);
    assert_eq!(replay, FencedReceipt::new(9, first.receipt));
    let (status, error) = initialize_workspace(&supervisor, 7, 7).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        serde_json::from_value::<MutationRefusal>(error).unwrap(),
        MutationRefusal::StaleFence { current_fence: 9 }
    );
}

#[tokio::test(flavor = "current_thread")]
async fn create_ahead_of_cleanup_completes_first_and_cleanup_wins() {
    let fixture = Fixture::new();
    let supervisor = fixture.provision().await;
    let gate = supervisor.operation_gate.write().await;
    let create = tokio::spawn({
        let supervisor = Arc::clone(&supervisor);
        async move {
            receipt::<InitializeWorkspaceResponse>(initialize_workspace(&supervisor, 30, 30).await)
        }
    });
    tokio::task::yield_now().await;
    let remove = tokio::spawn({
        let supervisor = Arc::clone(&supervisor);
        async move { remove_workspace(&supervisor, 31).await }
    });
    tokio::task::yield_now().await;
    drop(gate);

    assert_eq!(create.await.unwrap().authority_fence, 30);
    assert_eq!(remove.await.unwrap().authority_fence, 31);
    fixture.assert_absent(&supervisor).await;
}
