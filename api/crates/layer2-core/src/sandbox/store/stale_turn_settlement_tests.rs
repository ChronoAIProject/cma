use super::*;
use crate::sandbox::AgentUpdateOutcomeExt;
use crate::sandbox::agent_io::AgentCommandPolicy as _;
use crate::{
    ids::{
        AgentCommandId, AgentId, AgentProfileId, AgentResponseId, SandboxId, SandboxProfileId,
        SubjectId, WorkspaceId, WorktreeId,
    },
    profiles::{
        AgentProfileContent, AgentProfileSnapshot, AgentProvider, ModelAccess, PermissionLevel,
        SandboxProfileContent, SandboxProfileSnapshot, ThinkingEffort,
    },
    sandbox::{
        agent_io::{
            AdmissionReceipt, AgentActor, AgentAuthorizationRevision, AgentCommand,
            AgentCommandEnvelope, AgentCommandSource, AgentSourceKind, CommandClaim,
            CommandWorkState, AGENT_IO_SCHEMA_VERSION,
        },
        AgentApprovalDecision, AgentMessageAssembly, AgentOperationIntent, AgentOrigin,
        AgentSettings, AgentWorkState, ConversationState, RuntimeBinding, SandboxCredentialState,
        SandboxLimits, SandboxOrigin, SandboxSignInState, SandboxWorkState,
    },
    RuntimeCapabilities, RuntimeCapability,
};
use layer3_adapter::stale_turn::SEAL_VERSION;

const NOW: &str = "2026-11-28T00:00:00Z";
const DEADLINE: &str = "2026-11-28T00:10:00Z";
const CONVERSATION: &str = "conv-stale-turn-unit";

struct Fixture {
    snapshot: AgentMessageSnapshot,
    parent: Sandbox,
    command: AdmittedAgentCommand,
    owner: OwnershipToken,
}

fn fixture(command_owner: AgentOwner) -> Fixture {
    let owner_subject = SubjectId::new("org-owner-subject");
    let agent_id = AgentId("agt_stale_unit".into());
    let sandbox_id = SandboxId("sbx_stale_unit".into());
    let command_id = AgentCommandId("cmd_stale_unit".into());
    let mut send_op = AgentOperationRecord::new(
        10,
        1,
        11,
        AgentOperationIntent::send_message("hello"),
        NOW.into(),
    )
    .unwrap();
    send_op.state = AgentOperationDelivery::WriteConfirmed;
    send_op.write_confirmed_at = Some(NOW.into());

    let agent = Agent {
        id: agent_id.clone(),
        worktree_id: WorktreeId("wkt_stale_unit".into()),
        workspace_id: WorkspaceId("wks_stale_unit".into()),
        sandbox_id: sandbox_id.clone(),
        owner: owner_subject.clone(),
        creation_key: "manual:stale-unit".into(),
        creation_fingerprint: "a".repeat(64),
        profile: AgentProfileSnapshot {
            id: AgentProfileId("agp_stale_unit".into()),
            revision: 1,
            digest: "b".repeat(64),
            content: AgentProfileContent {
                isolated_agent: false,
                model: Some("model-a".into()),
                thinking_effort: ThinkingEffort::Medium,
                permission_level: PermissionLevel::Guarded,
                skills: Vec::new(),
                system_prompt: String::new(),
            },
        },
        capabilities: RuntimeCapabilities::new([
            RuntimeCapability::Conversation,
            RuntimeCapability::Interrupt,
        ]),
        status: AgentStatus::Working,
        conversation: ConversationState {
            turn_timeout: None,
            preferences: Default::default(),
            managed_guidance_revision: 0,
            observations: Default::default(),
            settings: None,
            conversation_id: Some(CONVERSATION.into()),
            runtime_generation: Some(1),
            last_seq: 14,
            first_message: None,
            active_turn: Some(11),
            operation: Some(send_op),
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
        revision: 5,
    };

    let checkpoint = AgentMessageCheckpoint {
        version: 1,
        update_id: "44444444-4444-4444-8444-444444444444".into(),
        update_fingerprint: "c".repeat(64),
        native_conversation_id: CONVERSATION.into(),
        runtime_generation: 1,
        active_turn: Some(11),
        after_seq: 14,
        assembly: AgentMessageAssembly::default(),
        outcome: AgentUpdateOutcome::quiet(),
        output: None,
    };

    let parent = Sandbox {
        id: sandbox_id,
        owner: owner_subject.clone(),
        name: "stale-unit".into(),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId("sbp_stale_unit".into()),
            revision: 1,
            digest: "d".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                service_scopes: vec![],
                agent_provider: AgentProvider::default(),
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 4,
                max_agents_per_workspace: 4,
                workspace_profiles: vec![],
                software_install_commands: vec![],
                environment_variables: vec![],
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: Some(RuntimeBinding {
            boot_id: Some("e".repeat(32)),
            runtime_id: "agent-sandbox:member:uid".into(),
            runtime_version: "image-v1".into(),
            provision_generation: Some(1),
            bound_at: NOW.into(),
        }),
        credential: SandboxCredentialState {
            source: Default::default(),
            reaches: vec![],
            service_grants: vec![],
            service_scope: None,
            key_generation: 1,
            delivered: true,
            current: None,
            pending: None,
            revoke_debt: vec![],
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::settled(NOW.into()),
        limits: SandboxLimits {
            max_workspaces: 4,
            max_agents_per_workspace: 4,
        },
        lifecycle: Default::default(),
        last_activity_at: NOW.into(),
        created_at: NOW.into(),
        updated_at: NOW.into(),
        retired_at: None,
        purge_after: None,
        revision: 3,
    };

    let msg = AgentCommand::message("hello");
    let command = AdmittedAgentCommand {
        queued_input: None,
        receipt: AdmissionReceipt {
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: command_id.clone(),
                agent_id: agent_id.clone(),
                owner: command_owner,
                actor: AgentActor::Human {
                    subject: owner_subject,
                },
                source: AgentCommandSource {
                    kind: AgentSourceKind::Api,
                    reference: "test".into(),
                },
                correlation_id: "corr-stale".into(),
                request_fingerprint: msg.fingerprint().unwrap(),
                authorization: AgentAuthorizationRevision {
                    authority_id: "auth:org".into(),
                    policy_revision: 1,
                    grant_revision: None,
                    replay_principal: None,
                },
                command: msg,
            },
            response_id: Some(AgentResponseId("rsp_stale".into())),
            admitted_at: NOW.into(),
            agent_order: 1,
            event_cursor: 9,
        },
        key_sha256: "f".repeat(64),
        queue_deadline: DEADLINE.into(),
        status: AgentResponseStatus::InProgress,
        revision: 2,
        target_turn: None,
        work: CommandWorkState {
            dispatch: Some(CommandDispatch {
                claim: CommandClaim {
                    agent_id: agent_id.clone(),
                    command_id,
                    holder: "worker".into(),
                    fence: 1,
                },
                operation_sequence: 10,
                turn_sequence: 11,
                runtime_generation: 1,
                fenced_at: NOW.into(),
                delivery: AgentOperationDelivery::WriteConfirmed,
            }),
            ..CommandWorkState::default()
        },
    };

    Fixture {
        snapshot: AgentMessageSnapshot {
            agent,
            checkpoint: Some(checkpoint),
        },
        parent,
        command,
        owner: OwnershipToken {
            agent_id,
            instance_id: "replica-1".into(),
            epoch: 2,
            protocol: PROTOCOL_VERSION,
        },
    }
}

fn control_operation(
    sequence: u64,
    turn_sequence: u64,
    runtime_generation: u64,
    intent: AgentOperationIntent,
    state: AgentOperationDelivery,
) -> AgentOperationRecord {
    let mut op = AgentOperationRecord::new(
        sequence,
        runtime_generation,
        turn_sequence,
        intent,
        NOW.into(),
    )
    .unwrap();
    op.state = state;
    op
}

#[test]
fn requested_stop_binds_the_receipt_to_one_confirmed_interrupt() {
    let mut base = fixture(AgentOwner::Person {
        subject: SubjectId::new("org-owner-subject"),
    });
    let target =
        StaleTurnSettlement::target(&base.snapshot, &base.parent, &base.command, &base.owner)
            .unwrap();
    let seal = StaleTurnSeal {
        version: SEAL_VERSION,
        prompt_id: target.prompt().as_str().to_owned(),
        target,
        stop_receipt_id: "verified-stop".into(),
        output: SealedOutput::Empty {
            stream_id: "66666666-6666-4666-8666-666666666666".into(),
        },
    };
    let mut prepare = |id: &str, state| {
        base.snapshot.agent.conversation.operation = Some(control_operation(
            13,
            11,
            1,
            AgentOperationIntent::Interrupt,
            state,
        ));
        StaleTurnSettlement::prepare_with_stop(
            base.snapshot.clone(),
            base.parent.clone(),
            base.command.clone(),
            base.owner.clone(),
            seal.clone(),
            NOW.into(),
            Some(AgentCommandId(id.into())),
        )
    };
    for state in [
        AgentOperationDelivery::DispatchFenced,
        AgentOperationDelivery::PreWriteFailed,
        AgentOperationDelivery::RuntimeLost,
        AgentOperationDelivery::RecoveryRequired,
    ] {
        assert!(prepare("stop-one", state).is_err());
    }
    let first = prepare("stop-one", AgentOperationDelivery::WriteConfirmed).unwrap();
    let second = prepare("stop-two", AgentOperationDelivery::WriteConfirmed).unwrap();
    assert_ne!(first.proof_sha256(), second.proof_sha256());
    assert_eq!(first.mutation().agent.status, AgentStatus::Ready);
    assert_eq!(first.mutation().agent.conversation.active_turn, None);
    assert!(first
        .mutation()
        .agent_logs
        .contains(&crate::sandbox::AgentLogKind::TurnInterrupted { turn_sequence: 11 }));
}

#[test]
fn completed_turn_controls_do_not_block_stale_turn_recovery() {
    let base = fixture(AgentOwner::Person {
        subject: SubjectId::new("org-owner-subject"),
    });
    let dispatch = base.command.work.dispatch.as_ref().unwrap();
    let controls = [
        AgentOperationIntent::Interrupt,
        AgentOperationIntent::steer("try another way"),
        AgentOperationIntent::answer_approval("apr_1".into(), AgentApprovalDecision::Allow)
            .unwrap(),
    ];

    for intent in &controls {
        for settled in [
            AgentOperationDelivery::WriteConfirmed,
            AgentOperationDelivery::ExecutionObserved,
            AgentOperationDelivery::PreWriteFailed,
        ] {
            let op = control_operation(13, 11, 1, intent.clone(), settled);
            assert!(
                !StaleTurnSettlement::operation_blocks(&op, dispatch, 11, 1),
                "{intent:?} in {settled:?} must not block stale-turn recovery"
            );
            let mut snapshot = base.snapshot.clone();
            snapshot.agent.conversation.operation = Some(op);
            let target =
                StaleTurnSettlement::target(&snapshot, &base.parent, &base.command, &base.owner)
                    .unwrap();
            let seal = StaleTurnSeal {
                version: SEAL_VERSION,
                prompt_id: target.prompt().as_str().to_owned(),
                target,
                stop_receipt_id: "seal-after-control".into(),
                output: SealedOutput::Empty {
                    stream_id: "66666666-6666-4666-8666-666666666666".into(),
                },
            };
            StaleTurnSettlement::prepare(
                snapshot,
                base.parent.clone(),
                base.command.clone(),
                base.owner.clone(),
                seal,
                NOW.into(),
            )
            .unwrap();
        }

        for unsettled in [
            AgentOperationDelivery::DispatchFenced,
            AgentOperationDelivery::RecoveryRequired,
            AgentOperationDelivery::RuntimeLost,
        ] {
            let op = control_operation(13, 11, 1, intent.clone(), unsettled);
            assert!(
                StaleTurnSettlement::operation_blocks(&op, dispatch, 11, 1),
                "{intent:?} in {unsettled:?} must still hold"
            );
            let mut snapshot = base.snapshot.clone();
            snapshot.agent.conversation.operation = Some(op);
            assert_eq!(
                StaleTurnSettlement::receipt_target(
                    &snapshot,
                    &base.parent,
                    &base.command,
                    &base.owner,
                ),
                Err(SandboxStoreError::Conflict)
            );
        }
    }

    // Wrong turn, wrong generation, older sequence, or non-turn-control still block.
    let blocking = [
        control_operation(
            13,
            12,
            1,
            AgentOperationIntent::Interrupt,
            AgentOperationDelivery::WriteConfirmed,
        ),
        control_operation(
            13,
            11,
            2,
            AgentOperationIntent::Interrupt,
            AgentOperationDelivery::WriteConfirmed,
        ),
        control_operation(
            9,
            11,
            1,
            AgentOperationIntent::Interrupt,
            AgentOperationDelivery::WriteConfirmed,
        ),
        control_operation(
            13,
            11,
            1,
            AgentOperationIntent::send_message("other"),
            AgentOperationDelivery::WriteConfirmed,
        ),
        control_operation(
            13,
            11,
            1,
            AgentOperationIntent::UpdateSettings {
                settings: AgentSettings {
                    model: "model-b".into(),
                    reasoning_effort: ThinkingEffort::High,
                    permission_mode: PermissionLevel::Guarded,
                    system_prompt: None,
                },
                previous: None,
            },
            AgentOperationDelivery::WriteConfirmed,
        ),
    ];
    for op in blocking {
        assert!(StaleTurnSettlement::operation_blocks(&op, dispatch, 11, 1));
    }
}

#[test]
fn organization_owner_is_supported_for_stale_turn_recovery() {
    let matching = fixture(AgentOwner::Organization {
        subject: SubjectId::new("org-owner-subject"),
    });
    assert!(StaleTurnSettlement::owner_matches(
        &matching.command.receipt.envelope.owner,
        &matching.snapshot.agent,
    ));
    let target = StaleTurnSettlement::target(
        &matching.snapshot,
        &matching.parent,
        &matching.command,
        &matching.owner,
    )
    .unwrap();
    let seal = StaleTurnSeal {
        version: SEAL_VERSION,
        prompt_id: target.prompt().as_str().to_owned(),
        target,
        stop_receipt_id: "seal-org".into(),
        output: SealedOutput::Empty {
            stream_id: "66666666-6666-4666-8666-666666666666".into(),
        },
    };
    StaleTurnSettlement::prepare(
        matching.snapshot,
        matching.parent,
        matching.command,
        matching.owner,
        seal,
        NOW.into(),
    )
    .unwrap();

    let wrong = fixture(AgentOwner::Organization {
        subject: SubjectId::new("different-org-subject"),
    });
    assert!(!StaleTurnSettlement::owner_matches(
        &wrong.command.receipt.envelope.owner,
        &wrong.snapshot.agent,
    ));
    assert_eq!(
        StaleTurnSettlement::receipt_target(
            &wrong.snapshot,
            &wrong.parent,
            &wrong.command,
            &wrong.owner,
        ),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn a_refused_unwritten_prompt_releases_the_lane_without_execution_evidence() {
    let mut base = fixture(AgentOwner::Person {
        subject: SubjectId::new("org-owner-subject"),
    });
    let source = layer3_adapter::RuntimeOutputSource {
        stream_id: "66666666-6666-4666-8666-666666666666".into(),
        native_conversation_id: CONVERSATION.into(),
        payload_sha256: "1".repeat(64),
        cursor: 12,
    };
    base.snapshot.checkpoint.as_mut().unwrap().output = Some(source.clone());
    let target =
        StaleTurnSettlement::target(&base.snapshot, &base.parent, &base.command, &base.owner)
            .unwrap();
    let seal = StaleTurnSeal {
        version: layer3_adapter::stale_turn::UNWRITTEN_VERSION,
        prompt_id: target.prompt().as_str().into(),
        target,
        stop_receipt_id: "c".repeat(64),
        output: SealedOutput::Through { source },
    };
    let prepare = |snapshot, command| {
        StaleTurnSettlement::prepare(
            snapshot,
            base.parent.clone(),
            command,
            base.owner.clone(),
            seal.clone(),
            NOW.into(),
        )
    };
    assert!(prepare(base.snapshot.clone(), base.command.clone()).is_err());
    let op = base.snapshot.agent.conversation.operation.as_mut().unwrap();
    op.state = AgentOperationDelivery::DispatchFenced;
    op.write_confirmed_at = None;
    assert!(prepare(base.snapshot.clone(), base.command.clone()).is_err());
    base.command.work.dispatch.as_mut().unwrap().delivery = AgentOperationDelivery::DispatchFenced;
    let mut changed = base.snapshot.clone();
    changed
        .checkpoint
        .as_mut()
        .unwrap()
        .output
        .as_mut()
        .unwrap()
        .cursor += 1;
    assert!(prepare(changed, base.command.clone()).is_err());
    // The same proof ends a send whose writer stopped without a result. The
    // command record may still show the earlier state of the operation.
    let mut unclear = base.snapshot.clone();
    unclear
        .agent
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .require_recovery(
            crate::sandbox::AgentOperationFailure::new("input_write_ambiguous", "lost", NOW)
                .unwrap(),
        )
        .unwrap();
    assert!(StaleTurnSettlement::awaiting_input(
        &unclear.agent,
        &base.command
    ));
    // The claim of the send can outlive its writer. It holds the question back
    // until the command has copied that the writer ended.
    let mut claimed = base.command.clone();
    claimed.work.lease = Some(crate::sandbox::agent_io::CommandLease {
        claim: claimed.work.dispatch.as_ref().unwrap().claim.clone(),
        expires_at: "2026-11-28T00:00:30Z".into(),
    });
    let asks = |agent: &Agent, command: &AdmittedAgentCommand, now: &str| {
        StaleTurnSettlement::may_ask_now(agent, command, now)
    };
    for agent in [&base.snapshot.agent, &unclear.agent] {
        assert!(!asks(agent, &claimed, NOW));
        assert!(asks(agent, &claimed, "2026-11-28T00:00:30Z"));
        assert!(asks(agent, &base.command, NOW));
        assert!(!asks(agent, &claimed, "no time"));
    }
    claimed.work.observation = Some(crate::sandbox::agent_io::CommandObservation {
        event_cursor: unclear.agent.conversation.last_seq,
        delivery: AgentOperationDelivery::RecoveryRequired,
    });
    assert!(asks(&unclear.agent, &claimed, NOW));
    assert!(!asks(&base.snapshot.agent, &claimed, NOW));
    let mut silent = seal.clone();
    silent.prompt_id = "another prompt".into();
    assert!(StaleTurnSettlement::prepare(
        unclear.clone(),
        base.parent.clone(),
        base.command.clone(),
        base.owner.clone(),
        silent,
        NOW.into(),
    )
    .is_err());
    let ended = prepare(unclear, base.command.clone()).unwrap();
    assert!(ended.never_received());
    let op = ended.mutation().agent.conversation.operation.as_ref();
    assert_eq!(op.unwrap().state, AgentOperationDelivery::PreWriteFailed);

    let proof = prepare(base.snapshot, base.command).unwrap();
    let agent = &proof.mutation().agent;
    let op = agent.conversation.operation.as_ref().unwrap();
    assert_eq!(agent.status, AgentStatus::Ready);
    assert!(agent.conversation.active_turn.is_none());
    assert_eq!(op.state, AgentOperationDelivery::PreWriteFailed);
    assert!(op.execution_observed_at.is_none());
    assert!(!op.blocks_dispatch());
    assert!(matches!(
        &proof.mutation().agent_logs[..],
        [
            crate::sandbox::AgentLogKind::OperationDeliveryChanged {
                state: AgentOperationDelivery::PreWriteFailed,
                ..
            },
            crate::sandbox::AgentLogKind::TurnFailed { .. },
            crate::sandbox::AgentLogKind::StatusChanged { .. },
        ]
    ));
}

#[test]
fn only_the_sealed_original_prompt_can_release_its_unacknowledged_dispatch() {
    let mut base = fixture(AgentOwner::Person {
        subject: SubjectId::new("org-owner-subject"),
    });
    let operation = base.snapshot.agent.conversation.operation.as_mut().unwrap();
    operation.state = AgentOperationDelivery::DispatchFenced;
    operation.write_confirmed_at = None;
    operation.validate().unwrap();
    base.command.work.dispatch.as_mut().unwrap().delivery = AgentOperationDelivery::DispatchFenced;

    let target =
        StaleTurnSettlement::target(&base.snapshot, &base.parent, &base.command, &base.owner)
            .expect(
                "an unacknowledged original dispatch must be eligible for exact producer proof",
            );
    let seal = StaleTurnSeal {
        version: SEAL_VERSION,
        prompt_id: target.prompt().as_str().to_owned(),
        target,
        stop_receipt_id: "original-stop".into(),
        output: SealedOutput::Empty {
            stream_id: "66666666-6666-4666-8666-666666666666".into(),
        },
    };
    let prepare = |snapshot, seal| {
        StaleTurnSettlement::prepare(
            snapshot,
            base.parent.clone(),
            base.command.clone(),
            base.owner.clone(),
            seal,
            NOW.into(),
        )
    };
    let mut wrong = seal.clone();
    wrong.target.writer_epoch += 1;
    assert!(matches!(
        prepare(base.snapshot.clone(), wrong),
        Err(SandboxStoreError::Conflict)
    ));
    let mut wrong = seal.clone();
    wrong.target.turn_sequence += 1;
    wrong.prompt_id = wrong.target.prompt().as_str().into();
    assert!(matches!(
        prepare(base.snapshot.clone(), wrong),
        Err(SandboxStoreError::Conflict)
    ));
    let mut undrained = base.snapshot.clone();
    undrained
        .checkpoint
        .as_mut()
        .unwrap()
        .assembly
        .content
        .push_str("pending output");
    assert!(matches!(
        prepare(undrained, seal.clone()),
        Err(SandboxStoreError::Conflict)
    ));
    let mut replaced = base.snapshot.clone();
    replaced
        .agent
        .conversation
        .operation
        .as_mut()
        .unwrap()
        .sequence += 2;
    assert!(matches!(
        prepare(replaced, seal.clone()),
        Err(SandboxStoreError::Conflict)
    ));

    let proof = prepare(base.snapshot.clone(), seal.clone()).unwrap();
    let settled = &proof.mutation().agent;
    assert_eq!(settled.status, AgentStatus::Ready);
    assert_eq!(settled.conversation.active_turn, None);
    let operation = settled.conversation.operation.as_ref().unwrap();
    assert_eq!(operation.sequence, seal.target.operation_sequence);
    assert_eq!(operation.state, AgentOperationDelivery::ExecutionObserved);
    assert!(!operation.blocks_dispatch());
    assert!(matches!(
        &proof.mutation().agent_logs[..],
        [crate::sandbox::AgentLogKind::OperationDeliveryChanged { .. },
         crate::sandbox::AgentLogKind::TurnFailed { turn_sequence, failure },
         crate::sandbox::AgentLogKind::StatusChanged { .. }]
        if *turn_sequence == seal.target.turn_sequence && failure.class == AGENT_TURN_NO_PROGRESS
    ));
    verify_sealed_command(&base, &proof);

    let finished = AgentMessageSnapshot {
        agent: settled.clone(),
        checkpoint: Some(proof.checkpoint().clone()),
    };
    assert!(matches!(
        prepare(finished, seal),
        Err(SandboxStoreError::Conflict)
    ));
}

fn verify_sealed_command(base: &Fixture, proof: &StaleTurnSettlement) {
    use crate::sandbox::{
        agent_io::{command_ready_for_claim, CommandEvidence, CommandLane},
        AgentLogKind::*,
    };

    let mut command = base.command.clone();
    let envelope = &command.receipt.envelope;
    let mut evidence = CommandEvidence::from_trusted_message_prefix(&command).unwrap();
    let before = [
        OperationDeliveryChanged {
            operation_sequence: 10,
            operation: AgentOperationKind::SendMessage,
            state: AgentOperationDelivery::DispatchFenced,
        },
        TurnStarted {
            turn_sequence: 11,
            model: None,
            origin_key: Some(format!("command:{}", envelope.command_id)),
        },
        OwnerMessage {
            content: "hello".into(),
        },
        StatusChanged {
            from: AgentStatus::Ready,
            to: AgentStatus::Working,
        },
        ModeChanged {
            mode: "default".into(),
        },
    ];
    for (index, kind) in before.into_iter().enumerate() {
        evidence
            .observe(&AgentLogEntry {
                agent_id: envelope.agent_id.clone(),
                seq: 10 + index as u64,
                appended_at: NOW.into(),
                kind,
            })
            .unwrap();
    }
    assert_eq!(
        evidence
            .verified_status(&command, &base.snapshot.agent)
            .unwrap(),
        AgentResponseStatus::InProgress
    );
    for entry in &proof.checkpoint().outcome.appended {
        evidence.observe(entry).unwrap();
    }
    let settled = &proof.mutation().agent;
    assert!(evidence
        .apply(&mut command, &mut CommandLane::default(), settled)
        .unwrap());
    assert_eq!(command.status, AgentResponseStatus::Failed);
    assert_eq!(command.receipt, base.command.receipt);
    assert_eq!(command.work.dispatch, base.command.work.dispatch);
    assert_eq!(
        command.work.observation.as_ref().unwrap().delivery,
        AgentOperationDelivery::ExecutionObserved
    );

    let mut next = command;
    next.receipt.envelope.command_id = AgentCommandId("cmd_next".into());
    next.status = AgentResponseStatus::Queued;
    next.work = CommandWorkState::default();
    assert!(!command_ready_for_claim(
        &next,
        Some(&base.snapshot.agent),
        NOW
    ));
    assert!(command_ready_for_claim(&next, Some(settled), NOW));
}
