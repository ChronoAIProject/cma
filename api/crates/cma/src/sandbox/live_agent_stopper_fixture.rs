use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
    SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort,
};
use layer2_core::sandbox::{
    AgentConversationError, AgentMessageAssembly, AgentOrigin, AgentUpdateOutcome,
    AgentUpdateRecorder, AgentWorkState, ConversationState, Sandbox, SandboxCredentialState,
    SandboxLimits, SandboxOrigin, SandboxSignInState, SandboxStatus, SandboxWorkState,
    SandboxWorkStep, TypedFailure,
};
use layer2_core::{AgentProfileId, RuntimeCapabilities, SandboxProfileId, WorkspaceId, WorktreeId};
use layer3_adapter::{ConversationInputSender, ConversationUpdate};
use tokio::sync::mpsc;

use crate::sandbox::live_agents::LiveAgentTarget;

use super::*;

pub(super) fn sandbox() -> Sandbox {
    let id = SandboxId::generate();
    Sandbox {
        id,
        owner: SubjectId::new("owner"),
        name: "retiring".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId::generate(),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                nyxid_services: Vec::new(),
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 1,
                max_agents_per_workspace: 8,
                workspace_profiles: Vec::new(),
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
        },
        status: SandboxStatus::Retiring,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: Vec::new(),
            key_generation: 0,
            delivered: false,
            current: None,
            pending: None,
            revoke_debt: Vec::new(),
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::new(SandboxWorkStep::StopAgents, NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 1,
            max_agents_per_workspace: 8,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 3,
    }
}

pub(super) fn live_agent(sandbox: &Sandbox, index: usize) -> Agent {
    Agent {
        id: AgentId(format!("agt_stopper_{index:03}")),
        worktree_id: WorktreeId(format!("wkt_stopper_{index:03}")),
        workspace_id: WorkspaceId(format!("wks_stopper_{index:03}")),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        creation_key: format!("stopper-{index}"),
        creation_fingerprint: "b".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId(format!("agp_stopper_{index:03}")),
            revision: 1,
            digest: "c".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("test-model".into()),
                thinking_effort: ThinkingEffort::High,
                permission_level: PermissionLevel::Autonomous,
                skills: Vec::new(),
                system_prompt: "Test precisely.".into(),
            },
        },
        capabilities: RuntimeCapabilities::default(),
        status: AgentStatus::Ready,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some(format!("conversation-{index}")),
            runtime_generation: Some(3),
            last_seq: 1,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::new(AgentWorkStep::None, NOW.into()),
        failure: None,
        title: None,
        created_at: NOW.into(),
        updated_at: NOW.into(),
        ready_at: Some(NOW.into()),
        stopped_at: None,
        requested_stop_reason: None,
        stop_reason: None,
        deleted_at: None,
        origin: AgentOrigin::Manual,
        revision: 4,
    }
}

pub(super) fn terminal_agent(mut agent: Agent, status: AgentStatus) -> Agent {
    agent.status = status;
    agent.requested_stop_reason = None;
    agent.work.schedule(AgentWorkStep::None, NOW.into());
    match status {
        AgentStatus::Stopped => {
            agent.stopped_at = Some(NOW.into());
            agent.stop_reason = Some(AgentStopReason::Owner);
        }
        AgentStatus::Failed => {
            agent.failure = Some(TypedFailure {
                class: "agent_failed".into(),
                detail: "agent failed".into(),
            });
        }
        AgentStatus::Deleted => {
            agent.stopped_at = Some(NOW.into());
            agent.stop_reason = Some(AgentStopReason::Owner);
            agent.deleted_at = Some(NOW.into());
        }
        _ => unreachable!("terminal fixture requires a terminal status"),
    }
    agent
}

pub(super) fn live_target(agent: &Agent) -> LiveAgentTarget {
    LiveAgentTarget {
        agent_id: agent.id.clone(),
        conversation_id: agent.conversation.conversation_id.clone().unwrap(),
        runtime_generation: agent.conversation.runtime_generation.unwrap(),
    }
}

pub(super) fn attach(
    registry: &Arc<LiveAgentRegistry>,
    agent: &Agent,
    authority_fence: u64,
) -> mpsc::Sender<ConversationUpdate> {
    let input = ConversationInputSender::spawn(2, |_| async { Ok(()) });
    let (updates, receiver) = mpsc::channel(2);
    let attachment = registry
        .attach(
            agent.id.clone(),
            agent.conversation.conversation_id.clone().unwrap(),
            agent.conversation.runtime_generation.unwrap(),
            authority_fence,
            RuntimeCapabilities::default(),
            input,
            receiver,
            Arc::new(NoopRecorder),
        )
        .unwrap();
    registry.publish_and_activate(&attachment).unwrap();
    updates
}

struct NoopRecorder;

#[async_trait::async_trait]
impl AgentUpdateRecorder for NoopRecorder {
    async fn record_update(
        &self,
        _id: &AgentId,
        _runtime_generation: u64,
        _assembly: &mut AgentMessageAssembly,
        _update: &ConversationUpdate,
        _appended_at: String,
    ) -> Result<AgentUpdateOutcome, AgentConversationError> {
        Ok(AgentUpdateOutcome {
            appended: Vec::new(),
            turn_closed: false,
        })
    }
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, ReopenAgent, Reopened, RestartAgentPayload, RestartAgentReceipt,
        RuntimeIdentity, StopAgentPayload, StopAgentReceipt,
    };
    use layer3_adapter::wire::{FencedReceipt, FencedRequest};
    use layer3_adapter::{AgentSlot, ConversationId};

    #[test]
    fn durable_control_receipt_preserves_original_provenance() {
        let receipt = DurableAgentControlReceipt::Stop {
            provenance: provenance(),
            response: FencedReceipt::new(
                7,
                StopAgentReceipt {
                    rt_op_id: "derived-stop".into(),
                    slot: AgentSlot("agent".into()),
                    live_processes: 0,
                },
            ),
        };
        let bson = mongodb::bson::serialize_to_document(&receipt).unwrap();
        assert_eq!(
            mongodb::bson::deserialize_from_document::<DurableAgentControlReceipt>(bson).unwrap(),
            receipt
        );
    }

    fn provenance() -> MutationProvenance {
        MutationProvenance {
            originating_fence: 5,
            runtime: RuntimeIdentity {
                sandbox_id: "sandbox".into(),
                generation: 2,
                home_identity: "home".into(),
                boot_id: "boot".into(),
            },
            workspace_id: Some("workspace".into()),
        }
    }

    #[test]
    fn durable_stop_receipt_requires_current_fence_and_empty_exact_slot() {
        let slot = AgentSlot("agent".into());
        let mut request = FencedRequest::new_v4(
            7,
            StopAgentPayload {
                rt_op_id: "derived-stop".into(),
                slot: slot.clone(),
            },
            provenance(),
        );
        let mut response = FencedReceipt::new(
            7,
            StopAgentReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                slot,
                live_processes: 0,
            },
        );
        assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_ok());

        response.authority_fence = 6;
        assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_err());
        response.authority_fence = 7;
        response.receipt.live_processes = 1;
        assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_err());
        response.receipt.live_processes = 0;
        response.receipt.slot = AgentSlot("other-agent".into());
        assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_err());
        response.receipt.slot = request.request.slot.clone();
        request.provenance = None;
        assert!(DurableAgentControlReceipt::stop(&request, response).is_err());
    }

    #[test]
    fn durable_restart_receipt_requires_the_original_operation_and_conversation() {
        let mut request = FencedRequest::new_v4(
            7,
            RestartAgentPayload {
                rt_op_id: "derived-restart".into(),
                agent: ReopenAgent {
                    agent_id: AgentSlot("agent".into()),
                    conversation_id: ConversationId::new("retained"),
                    cwd: "/work".into(),
                    home: "/home".into(),
                    launch: AgentProcessPlan {
                        program: "synthetic".into(),
                        args: Vec::new(),
                        env: Default::default(),
                    },
                },
            },
            provenance(),
        );
        let mut response = FencedReceipt::new(
            7,
            RestartAgentReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                reopened: Reopened {
                    agent_id: request.request.agent.agent_id.clone(),
                    conversation_id: request.request.agent.conversation_id.clone(),
                },
            },
        );
        assert!(DurableAgentControlReceipt::restart(&request, response.clone()).is_ok());

        response.receipt.rt_op_id = "other-restart".into();
        assert!(DurableAgentControlReceipt::restart(&request, response.clone()).is_err());
        response
            .receipt
            .rt_op_id
            .clone_from(&request.request.rt_op_id);
        response.receipt.reopened.conversation_id = ConversationId::new("different");
        assert!(DurableAgentControlReceipt::restart(&request, response.clone()).is_err());
        request.request.agent.conversation_id = ConversationId::new("");
        response.receipt.reopened.conversation_id = ConversationId::new("");
        assert!(DurableAgentControlReceipt::restart(&request, response).is_err());
    }
}
