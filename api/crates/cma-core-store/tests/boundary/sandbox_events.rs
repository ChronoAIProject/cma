//! One sample of every Sandbox event, for the functions that name an event for a proved rule.
use layer2_core::{
    ids::{AgentId, SandboxId, WorkspaceId, WorktreeId},
    sandbox::{
        AgentStatus, RuntimeBinding, SandboxEventKind, SandboxServiceGrant,
        SandboxServiceScopeRevision, SandboxStatus, SandboxUnpublishedRecoveryProof,
        SandboxUnpublishedRecoveryQuiescence, TypedFailure,
    },
    SubjectId,
};

/// An event kind without a sample does not compile, because the match names every kind.
macro_rules! events {
    ($($kind:ident $(($value:expr))? $({ $($field:ident: $part:expr),* $(,)? })?;)*) => {
        pub fn every_event() -> Vec<(&'static str, SandboxEventKind)> {
            vec![$((stringify!($kind), SandboxEventKind::$kind $(($value))? $({ $($field: $part),* })?)),*]
        }

        fn kind_name(event: &SandboxEventKind) -> &'static str {
            match event {
                $(SandboxEventKind::$kind { .. } => stringify!($kind),)*
            }
        }
    };
}

fn agent() -> AgentId {
    AgentId("agent".into())
}

fn workspace() -> WorkspaceId {
    WorkspaceId("workspace".into())
}

fn worktree() -> WorktreeId {
    WorktreeId("worktree".into())
}

fn failure() -> TypedFailure {
    TypedFailure {
        class: "class".into(),
        detail: "detail".into(),
    }
}

fn grant() -> SandboxServiceGrant {
    SandboxServiceGrant {
        services: Vec::new(),
        authorized_by: SubjectId("owner".into()),
        authorized_at: "at".into(),
        credential_generation_floor: 1,
    }
}

fn scope() -> SandboxServiceScopeRevision {
    SandboxServiceScopeRevision {
        revision: 1,
        services: Vec::new(),
        connection: None,
        authorized_by: SubjectId("owner".into()),
        authorized_at: "at".into(),
        credential_generation_floor: 1,
        runtime: RuntimeBinding {
            boot_id: None,
            runtime_id: "runtime".into(),
            runtime_version: "version".into(),
            provision_generation: None,
            bound_at: "at".into(),
        },
        runtime_services: Vec::new(),
    }
}

fn recovery() -> SandboxUnpublishedRecoveryProof {
    SandboxUnpublishedRecoveryProof {
        sandbox_id: SandboxId("sandbox".into()),
        runtime_id: "runtime".into(),
        runtime_generation: 1,
        reserved_provision: None,
        observed_provision_generation: None,
        home_identity: "home".into(),
        boot_id: None,
        runtime_process_absent: true,
        requires_native_quiescence: true,
        provider_plan: serde_json::Value::Null,
        provider_plan_sha256: "digest".into(),
        conversations: Vec::new(),
    }
}

fn quiescence() -> SandboxUnpublishedRecoveryQuiescence {
    SandboxUnpublishedRecoveryQuiescence {
        operation_id: "operation".into(),
        runtime_id: "runtime".into(),
        runtime_generation: 1,
        home_identity: "home".into(),
        boot_id: None,
        provider_plan_sha256: "digest".into(),
        runtime_process_absent: true,
        conversations: Vec::new(),
        completed_at: "at".into(),
    }
}

events! {
    Created;
    StatusChanged { from: SandboxStatus::Active, to: SandboxStatus::Paused };
    WorkspaceCreated { workspace_id: workspace() };
    WorkspaceReady { workspace_id: workspace(), resolved_commit: "commit".into() };
    WorkspaceFailed { workspace_id: workspace(), failure: failure() };
    WorkspaceRemoved { workspace_id: workspace() };
    WorktreeCreated { workspace_id: workspace(), worktree_id: worktree() };
    WorktreeRemoved { workspace_id: workspace(), worktree_id: worktree() };
    AgentCreated { workspace_id: workspace(), worktree_id: worktree(), agent_id: agent() };
    AgentStatusChanged { agent_id: agent(), from: AgentStatus::Stopping, to: AgentStatus::Stopped };
    AgentDeleted { agent_id: agent() };
    CredentialChanged { key_generation: 1 };
    CredentialRenewalApprovalRequired { key_generation: 1 };
    ServiceAccessGranted { grant: grant() };
    ServiceAccessRevised { scope: Box::new(scope()) };
    RuntimeRecoveryAdmitted {
        previous_status: SandboxStatus::Active,
        target_runtime_version: "version".into(),
        proof: Box::new(recovery()),
    };
    RuntimeRecoveryQuiesced { receipt: Box::new(quiescence()) };
    PauseCancellationRequested { op_id: "op".into(), op_fence: 1 };
    RecoveryPauseCancelled { op_id: "op".into(), op_fence: 1 };
    Revived;
    HomeRestored { restore_id: "restore".into(), backup_id: "backup".into(), restored_to: "home".into() };
    Rotated { runtime_version: "version".into() };
    Failed { failure: failure() };
    Historical(serde_json::Value::Null);
}

#[test]
fn every_sample_is_the_event_it_is_listed_as() {
    let events = every_event();
    assert_eq!(events.len(), 23);
    for (name, event) in events {
        assert_eq!(kind_name(&event), name);
    }
}
