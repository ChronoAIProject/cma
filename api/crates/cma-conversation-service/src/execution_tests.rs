use cma_conversation_domain::command_attempt::CommandAttempt;
use cma_conversation_domain::command_readiness::CommandReadiness;
use layer2_core::sandbox::agent_io::AgentCommandPolicy as _;
use super::*;
use layer2_core::ids::AgentCommandId;
use layer2_core::profiles::{
    AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
    SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort,
};
use layer2_core::sandbox::{
    AgentOrigin, AgentWorkState, ConversationState, FirstMessageDelivery, FirstMessageRecord,
    SandboxCredentialState, SandboxLimits, SandboxOrigin, SandboxSignInState, SandboxWorkState,
};
use layer2_core::{
    AgentId, AgentProfileId, RuntimeCapabilities, SandboxId, SandboxProfileId, SubjectId,
    WorkspaceId, WorktreeId,
};

const NOW: &str = "2026-09-06T00:00:00Z";
const DEADLINE: &str = "2026-09-06T00:05:00Z";

fn active_sandbox() -> Sandbox {
    Sandbox {
        id: SandboxId::generate(),
        owner: SubjectId::new("owner"),
        name: "active".into(),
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
                service_scopes: Vec::new(),
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 1,
                max_agents_per_workspace: 8,
                workspace_profiles: Vec::new(),
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: Vec::new(),
            key_generation: 0,
            delivered: true,
            current: None,
            pending: None,
            revoke_debt: Vec::new(),
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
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

fn ready_agent(sandbox: &Sandbox) -> Agent {
    Agent {
        id: AgentId("agt_inspect_test".into()),
        worktree_id: WorktreeId("wkt_inspect_test".into()),
        workspace_id: WorkspaceId("wks_inspect_test".into()),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        creation_key: "inspect-key".into(),
        creation_fingerprint: "b".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_inspect_test".into()),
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
            conversation_id: Some("conv-1".into()),
            runtime_generation: Some(1),
            last_seq: 1,
            first_message: None,
            active_turn: None,
            operation: None,
            queued_messages: Vec::new(),
        },
        work: AgentWorkState::settled(NOW.into()),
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

fn admitted(
    agent: &Agent,
    command: AgentCommand,
    target_turn: Option<u64>,
) -> AdmittedAgentCommand {
    let fingerprint = command.fingerprint().unwrap();
    AdmittedAgentCommand {
        queued_input: None,
        receipt: AdmissionReceipt {
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: AgentCommandId::generate(),
                agent_id: agent.id.clone(),
                owner: AgentOwner::Person {
                    subject: agent.owner.clone(),
                },
                actor: AgentActor::Human {
                    subject: agent.owner.clone(),
                },
                source: AgentCommandSource {
                    kind: AgentSourceKind::UserInterface,
                    reference: "ui".into(),
                },
                correlation_id: "corr".into(),
                request_fingerprint: fingerprint,
                authorization: AgentAuthorizationRevision {
                    replay_principal: None,
                    authority_id: "fixture".into(),
                    policy_revision: 1,
                    grant_revision: None,
                },
                command,
            },
            response_id: None,
            admitted_at: NOW.into(),
            agent_order: 1,
            event_cursor: 1,
        },
        key_sha256: "d".repeat(64),
        queue_deadline: DEADLINE.into(),
        status: AgentResponseStatus::Queued,
        revision: 1,
        target_turn,
        work: Default::default(),
    }
}

#[test]
fn session_capacity_refusal_is_terminal_before_runtime_dispatch() {
    assert!(matches!(
        classify(AgentOperationError::SessionCapacityUnavailable),
        CommandAttempt::Reject(CommandFailureCode::SessionCapacityUnavailable)
    ));
}

#[test]
fn inspect_target_defers_ordinary_appends_while_first_message_is_unsettled() {
    let mut sandbox = active_sandbox();
    let mut agent = ready_agent(&sandbox);
    let append = admitted(&agent, AgentCommand::message("follow-up"), None);

    for state in [
        FirstMessageDelivery::Queued,
        FirstMessageDelivery::DispatchFenced,
        FirstMessageDelivery::WriteConfirmed,
        FirstMessageDelivery::ExecutionObserved,
        FirstMessageDelivery::RecoveryRequired,
    ] {
        let mut first = FirstMessageRecord::new(&agent.creation_key, "hello", NOW).unwrap();
        first.state = state;
        agent.conversation.first_message = Some(first);
        assert_eq!(
            inspect_lineage_target(&agent, &sandbox, &append),
            Err(CommandReadiness::WaitingForActiveTurn),
            "state {state:?} must wait without claiming or reviving"
        );
    }

    // Active-turn controls targeting the running first-message turn are not blocked.
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(2);
    let interrupt = admitted(&agent, AgentCommand::Interrupt, Some(2));
    assert_eq!(inspect_lineage_target(&agent, &sandbox, &interrupt), Ok(()));

    // Settled first message allows ordinary appends immediately.
    agent.status = AgentStatus::Ready;
    agent.conversation.active_turn = None;
    for terminal in [
        FirstMessageDelivery::Completed,
        FirstMessageDelivery::Failed,
    ] {
        agent.conversation.first_message.as_mut().unwrap().state = terminal;
        assert_eq!(inspect_lineage_target(&agent, &sandbox, &append), Ok(()));
    }

    // Paused sandbox still proceeds so revival can run.
    agent.conversation.first_message.as_mut().unwrap().state = FirstMessageDelivery::Queued;
    sandbox.status = SandboxStatus::Paused;
    assert_eq!(inspect_lineage_target(&agent, &sandbox, &append), Ok(()));

    // Retirement supersedes the same admitted append, including a retry that
    // previously qualified for revival.
    sandbox.status = SandboxStatus::Retiring;
    assert_eq!(
        inspect_lineage_target(&agent, &sandbox, &append),
        Err(CommandReadiness::Reject(
            CommandFailureCode::AgentUnavailable
        ))
    );
}

#[test]
fn inspect_target_short_circuits_paused_message_directly_to_preparation() {
    let mut sandbox = active_sandbox();
    sandbox.status = SandboxStatus::Paused;
    let mut agent = ready_agent(&sandbox);
    agent.status = AgentStatus::Paused;
    let message = admitted(&agent, AgentCommand::message("wake up"), None);
    assert_eq!(
        inspect_lineage_target(&agent, &sandbox, &message),
        Err(CommandReadiness::NeedsPreparation)
    );

    let mut startup = message.clone();
    startup.receipt.envelope.authorization.authority_id =
        format!("agent-startup:{}", "a".repeat(64));
    assert_eq!(inspect_lineage_target(&agent, &sandbox, &startup), Ok(()));

    let interrupt = admitted(&agent, AgentCommand::Interrupt, Some(1));
    assert_eq!(
        inspect_lineage_target(&agent, &sandbox, &interrupt),
        Err(CommandReadiness::Reject(
            CommandFailureCode::TargetTurnChanged
        ))
    );

    sandbox.status = SandboxStatus::Retiring;
    assert_eq!(
        inspect_lineage_target(&agent, &sandbox, &message),
        Err(CommandReadiness::Reject(
            CommandFailureCode::AgentUnavailable
        ))
    );
}

#[test]
fn paired_successor_waits_for_the_turn_while_its_interrupt_can_claim() {
    let sandbox = active_sandbox();
    let mut agent = ready_agent(&sandbox);
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(2);
    let mut message = AgentCommand::message("follow-up");
    if let AgentCommand::Message { order, .. } = &mut message {
        *order = AgentInputOrder::InterruptAfterTurn { turn_sequence: 2 };
    }
    let cancel = admitted(&agent, AgentCommand::Interrupt, Some(2));
    let mut successor = admitted(&agent, message, None);
    for source in [AgentSourceKind::Api, AgentSourceKind::UserInterface] {
        successor.receipt.envelope.source.kind = source;
        assert_eq!(
            inspect_lineage_target(&agent, &sandbox, &successor),
            Err(CommandReadiness::WaitingForActiveTurn),
            "the replacement cannot claim or revive a working Agent"
        );
        assert_eq!(inspect_lineage_target(&agent, &sandbox, &cancel), Ok(()));
    }
    agent.status = AgentStatus::Ready;
    agent.conversation.active_turn = None;
    assert_eq!(inspect_lineage_target(&agent, &sandbox, &successor), Ok(()));
    assert_eq!(
        inspect_lineage_target(&agent, &sandbox, &cancel),
        Err(CommandReadiness::Reject(
            CommandFailureCode::TargetTurnChanged
        ))
    );
}

#[test]
fn unavailable_lineage_refusal_precedes_revival_or_control_target_checks() {
    let mut sandbox = active_sandbox();
    sandbox.status = SandboxStatus::Paused;
    let mut agent = ready_agent(&sandbox);
    agent.status = AgentStatus::Paused;
    agent.requested_stop_reason = Some(layer2_core::sandbox::AgentStopReason::Owner);

    let message = admitted(&agent, AgentCommand::message("wake up"), None);
    let interrupt = admitted(&agent, AgentCommand::Interrupt, Some(1));
    for command in [&message, &interrupt] {
        assert_eq!(
            inspect_lineage_target(&agent, &sandbox, command),
            Err(CommandReadiness::Reject(
                CommandFailureCode::AgentUnavailable
            ))
        );
    }

    agent.requested_stop_reason = None;
    agent.work.pre_restart_command_order = Some(message.receipt.agent_order);
    assert_eq!(
        inspect_lineage_target(&agent, &sandbox, &message),
        Err(CommandReadiness::Reject(
            CommandFailureCode::AgentUnavailable
        ))
    );
    agent.work.pre_restart_command_order = None;
    assert_eq!(
        inspect_lineage_target(&agent, &sandbox, &message),
        Err(CommandReadiness::NeedsPreparation)
    );
}

#[test]
fn legacy_failure_projection_preserves_revalidation_and_budget() {
    use layer2_core::budget::BudgetError;

    let revalidation = ResourceCommandAuthorizationError::Resource(ResourceAccessError::Access(
        AccessError::RevalidationRequired,
    ));
    assert_eq!(authority_readiness(revalidation), CommandReadiness::Retry);
    assert_eq!(
        classify(AgentOperationError::Budget(BudgetError::OwnerExhausted)),
        CommandAttempt::Reject(CommandFailureCode::OwnerBudgetExhausted)
    );
    assert_eq!(
        classify(AgentOperationError::Budget(BudgetError::InvalidPolicy)),
        CommandAttempt::Reject(CommandFailureCode::BudgetUnavailable)
    );
}
