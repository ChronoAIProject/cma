use std::sync::Mutex;

use layer2_core::profiles::{AgentProfileRef, SandboxProfileRef, WorkspaceProfileRef};
use layer2_core::sandbox::{AgentOrigin, SandboxOrigin};
use layer2_core::{AgentProfileId, Authorization, SandboxProfileId, SubjectId, WorkspaceProfileId};

use super::*;

#[derive(Debug, PartialEq, Eq)]
enum Call {
    CreateSandbox(Caller, Capability, CreateSandbox),
    ReviveSandbox(Caller, SandboxId, String, bool),
    RepairSandboxServiceGrant(Caller, SandboxId, String),
    CreateWorkspace(Caller, Capability, SandboxId, CreateWorkspace, String),
    CreateAgent(
        Caller,
        Capability,
        WorkspaceId,
        CreateAgent,
        bool,
        Option<Box<LaunchInitiation>>,
    ),
}

struct RecordingProvider {
    calls: Mutex<Vec<Call>>,
    refuse: bool,
}

impl LaunchEffectProvider for RecordingProvider {
    async fn create_sandbox(
        &self,
        caller: &Caller,
        authority: Capability,
        request: CreateSandbox,
    ) -> Result<SandboxId, SandboxServiceError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::CreateSandbox(caller.clone(), authority, request));
        if self.refuse {
            Err(SandboxServiceError::CredentialSetupRequired)
        } else {
            Ok(SandboxId("sbx_provider_created".into()))
        }
    }

    async fn revive_sandbox(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        launch_id: &str,
        reused: bool,
    ) -> Result<SandboxId, SandboxServiceError> {
        self.calls.lock().unwrap().push(Call::ReviveSandbox(
            caller.clone(),
            sandbox_id.clone(),
            launch_id.into(),
            reused,
        ));
        if self.refuse {
            Err(SandboxServiceError::InvalidState)
        } else {
            Ok(SandboxId("sbx_provider_revived".into()))
        }
    }

    async fn repair_sandbox_service_grant(
        &self,
        caller: &Caller,
        sandbox_id: &SandboxId,
        launch_id: &str,
    ) -> Result<SandboxId, SandboxServiceError> {
        self.calls
            .lock()
            .unwrap()
            .push(Call::RepairSandboxServiceGrant(
                caller.clone(),
                sandbox_id.clone(),
                launch_id.into(),
            ));
        if self.refuse {
            Err(SandboxServiceError::GlobalCapacityReached)
        } else {
            Ok(SandboxId("sbx_provider_repaired".into()))
        }
    }

    async fn create_workspace(
        &self,
        caller: &Caller,
        authority: Capability,
        sandbox_id: &SandboxId,
        request: CreateWorkspace,
        launch_id: String,
    ) -> Result<WorkspaceId, WorkspaceServiceError> {
        self.calls.lock().unwrap().push(Call::CreateWorkspace(
            caller.clone(),
            authority,
            sandbox_id.clone(),
            request,
            launch_id,
        ));
        if self.refuse {
            Err(WorkspaceServiceError::LimitReached { limit: 3, live: 3 })
        } else {
            Ok(WorkspaceId("wks_provider_created".into()))
        }
    }

    async fn create_agent(
        &self,
        caller: &Caller,
        authority: Capability,
        workspace_id: &WorkspaceId,
        request: CreateAgent,
        reuse_existing: bool,
        initiation: Option<LaunchInitiation>,
    ) -> Result<AgentId, AgentServiceError> {
        self.calls.lock().unwrap().push(Call::CreateAgent(
            caller.clone(),
            authority,
            workspace_id.clone(),
            request,
            reuse_existing,
            initiation.map(Box::new),
        ));
        if self.refuse {
            Err(AgentServiceError::SandboxNotReady)
        } else {
            Ok(AgentId("agt_provider_created".into()))
        }
    }
}

#[tokio::test]
async fn provider_dispatch_preserves_each_call_id_and_refusal() {
    let caller = Caller::new(
        SubjectId("dispatch-owner".into()),
        Authorization::new([Capability::CreateSandbox, Capability::LaunchTriggers]),
    );
    let sandbox = SandboxId("sbx_requested".into());
    let workspace = WorkspaceId("wks_requested".into());
    let launch = "lch_requested";
    let sandbox_request = CreateSandbox {
        profile: SandboxProfileRef::new(SandboxProfileId("sbp_requested".into()), 2),
        name: Some("Dispatch Sandbox".into()),
        confirmed_digest: Some("sandbox-digest".into()),
        origin: SandboxOrigin::Trigger {
            launch_id: launch.into(),
        },
    };
    let workspace_request = CreateWorkspace {
        profile: WorkspaceProfileRef::new(WorkspaceProfileId("wkp_requested".into()), 3),
        confirmed_digest: Some("workspace-digest".into()),
    };
    let agent_request = CreateAgent {
        profile: AgentProfileRef::new(AgentProfileId("agp_requested".into()), 4),
        title: Some("Dispatch Agent".into()),
        first_message: Some("Read the workspace".into()),
        origin: AgentOrigin::Trigger {
            trigger_id: "trg_requested".into(),
            launch_id: launch.into(),
        },
    };
    let initiation: LaunchInitiation = serde_json::from_value(serde_json::json!({
        "schema_version": 1,
        "launch_id": launch,
        "trigger_id": "trg_requested",
        "owner": "dispatch-owner",
        "created_at": "2025-01-01T00:00:00Z",
        "command_fingerprint": "c".repeat(64),
        "actor": {"kind": "human", "subject": "dispatch-owner"}
    }))
    .unwrap();

    for refuse in [false, true] {
        let provider = RecordingProvider {
            calls: Mutex::new(Vec::new()),
            refuse,
        };
        let reuse_existing = !refuse;
        let attribution = reuse_existing.then(|| Box::new(initiation.clone()));
        for (effect, call, id, failure) in [
            (
                LaunchResourceEffect::CreateSandbox {
                    caller: caller.clone(),
                    authority: Capability::CreateSandbox,
                    request: sandbox_request.clone(),
                },
                Call::CreateSandbox(
                    caller.clone(),
                    Capability::CreateSandbox,
                    sandbox_request.clone(),
                ),
                "sbx_provider_created",
                LaunchResourceError::terminal(
                    "sandbox_credential_setup_required",
                    "Sign in to CMA with this same account before starting a new Launch",
                ),
            ),
            (
                LaunchResourceEffect::ReviveSandbox {
                    caller: caller.clone(),
                    sandbox_id: sandbox.clone(),
                    launch_id: launch.into(),
                    reused: reuse_existing,
                },
                Call::ReviveSandbox(
                    caller.clone(),
                    sandbox.clone(),
                    launch.into(),
                    reuse_existing,
                ),
                "sbx_provider_revived",
                LaunchResourceError::retryable(
                    "sandbox_state_changed",
                    "Sandbox state changed while launch work was running",
                ),
            ),
            (
                LaunchResourceEffect::RepairSandboxServiceGrant {
                    caller: caller.clone(),
                    sandbox_id: sandbox.clone(),
                    launch_id: launch.into(),
                },
                Call::RepairSandboxServiceGrant(caller.clone(), sandbox.clone(), launch.into()),
                "sbx_provider_repaired",
                LaunchResourceError::retryable(
                    "sandbox_capacity_unavailable",
                    "Sandbox capacity is temporarily unavailable; the original Launch will retry",
                ),
            ),
            (
                LaunchResourceEffect::CreateWorkspace {
                    caller: caller.clone(),
                    authority: Capability::LaunchTriggers,
                    sandbox_id: sandbox.clone(),
                    request: workspace_request.clone(),
                    launch_id: launch.into(),
                },
                Call::CreateWorkspace(
                    caller.clone(),
                    Capability::LaunchTriggers,
                    sandbox.clone(),
                    workspace_request.clone(),
                    launch.into(),
                ),
                "wks_provider_created",
                LaunchResourceError::terminal(
                    "workspace_limit_reached",
                    "Workspace capacity is unavailable for this launch",
                ),
            ),
            (
                LaunchResourceEffect::CreateAgent {
                    caller: caller.clone(),
                    authority: Capability::LaunchTriggers,
                    workspace_id: workspace.clone(),
                    request: agent_request.clone(),
                    reuse_existing,
                    initiation: attribution.clone(),
                },
                Call::CreateAgent(
                    caller.clone(),
                    Capability::LaunchTriggers,
                    workspace.clone(),
                    agent_request.clone(),
                    reuse_existing,
                    attribution,
                ),
                "agt_provider_created",
                LaunchResourceError::retryable(
                    "launch_sandbox_not_ready",
                    "The Sandbox is not ready for launch creation",
                ),
            ),
        ] {
            let observed = dispatch_effect(&provider, effect).await;
            assert_eq!(std::mem::take(&mut *provider.calls.lock().unwrap()), [call]);
            assert_eq!(observed, if refuse { Err(failure) } else { Ok(id.into()) });
        }
    }
}
