use super::*;
use crate::store::agent_access_fixtures as fixtures;
use layer2_core::sandbox::{AgentStatus, AgentStopReason, FirstMessageRecord};

fn open_pair() -> (Agent, Agent) {
    let sandbox = fixtures::sandbox("prepared-claim");
    let workspace = fixtures::workspace(&sandbox, "prepared-claim");
    let mut completed = fixtures::admission(&workspace, "prepared-claim")
        .materialize(&workspace)
        .unwrap()
        .agent;
    completed
        .work
        .schedule(AgentWorkStep::OpenConversation, fixtures::NOW.into());
    let mut claimed = completed.clone();
    claimed
        .work
        .claim(
            "worker".into(),
            fixtures::NOW,
            "2026-09-05T00:01:00Z".into(),
        )
        .unwrap();
    claimed.revision += 1;
    (completed, claimed)
}

#[test]
fn prepared_claim_accepts_only_the_next_claim_and_owner_startup_metadata() {
    let (completed, mut claimed) = open_pair();
    assert!(same_prepared_open(&completed, &claimed));
    claimed.title = Some("Owner title".into());
    claimed.conversation.first_message =
        Some(FirstMessageRecord::new(&claimed.creation_key, "Run once", fixtures::NOW).unwrap());
    claimed.conversation.last_seq += 1;
    claimed.revision += 1;
    assert!(same_prepared_open(&completed, &claimed));
    for variant in 0..9 {
        let mut changed = claimed.clone();
        match variant {
            0 => changed.work.lease = None,
            1 => {
                changed.work.lease.as_mut().unwrap().fence += 1;
                changed.work.next_fence += 1;
            }
            2 => changed.work.step = AgentWorkStep::FenceInteraction,
            3 => changed.requested_stop_reason = Some(AgentStopReason::Owner),
            4 => changed.status = AgentStatus::Stopped,
            5 => changed.profile.content.system_prompt = "Changed settings".into(),
            6 => changed.work.warm_conversation_id = Some("different-conversation".into()),
            7 => changed.sandbox_id = layer2_core::SandboxId::generate(),
            8 => changed.conversation.conversation_id = Some("already-open".into()),
            _ => unreachable!(),
        }
        assert!(
            !same_prepared_open(&completed, &changed),
            "variant {variant}"
        );
    }
}

#[test]
fn prepared_transfer_binds_the_original_boot_slot_and_conversation() {
    use super::super::prepared_open_ready::verify_prepared_transfer;
    use crate::store::agent_access_fixtures as seed;
    use layer2_core::ids::{AgentCommandId, AgentResponseId};
    use layer2_core::resource_access::{ResourceActor, ResourceOwner};
    use layer2_core::sandbox::agent_io::{
        AdmissionReceipt, AgentAuthorizationRevision, AgentCommand, AgentCommandEnvelope,
        AgentCommandSource, AgentSourceKind, AGENT_IO_SCHEMA_VERSION,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
    use layer2_core::sandbox::{RuntimeBinding, SandboxHome};
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, CredentialPlan, MutationProvenance,
        PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt, PrepareAgentResourcesRequest,
        PrepareAgentResourcesResponse, PreparedAgentResources, RuntimeIdentity, WorktreeTarget,
    };
    use layer3_adapter::{ConversationId, HomeVolumePolicy, HomeVolumeReceipt, RuntimeCredential};

    let mut sandbox = seed::sandbox("prepared-transfer");
    let workspace = seed::workspace(&sandbox, "prepared-transfer");
    let created = seed::admission(&workspace, "prepared-transfer")
        .materialize(&workspace)
        .unwrap();
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture".into(),
            capacity_gib: 64,
            template_name: "fixture-seed".into(),
            template_generation: "fixture-v1".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-volume".into(),
        storage_generation: "fixture-volume-v1".into(),
    })
    .unwrap();
    let home_identity = home.attachment().unwrap().identity().unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
    let boot_id = "c".repeat(32);
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: "prepared-runtime".into(),
        runtime_version: "fixture-image".into(),
        boot_id: Some(boot_id.clone()),
        provision_generation: Some(4),
        bound_at: seed::NOW.into(),
    });
    let lease = |key: &str, kind| {
        ActiveOpLease::successor(None, key.into(), kind, "fixture-owner".into(), 1_000).unwrap()
    };
    let transfer_lease = lease(
        "prepared-sandbox-transfer",
        MajorOpKind::ClaimPreparedSandbox,
    );
    let mut startup = AgentStartupClaim {
        lease: lease("original-agent-start", MajorOpKind::StartAgent),
        receiver_epoch: Some(5),
        agent: created.agent,
        sandbox,
        sandbox_fence: Some(transfer_lease.op_fence),
        workspace,
        workspace_fence: None,
        worktree: created.worktree,
        first_command: None,
        first_command_hold: None,
    };
    let conversation_id = ConversationId::new("retained-prepared-conversation");
    startup.lease.op_fence = 9;
    startup.agent.work.warm_conversation_id = Some(conversation_id.to_string());
    let command_id = AgentCommandId("prepared-original-command".into());
    let command = AgentCommand::message("Run the prepared task once");
    startup.first_command = Some(AdmissionReceipt {
        envelope: AgentCommandEnvelope {
            continuation: None,
            schema_version: AGENT_IO_SCHEMA_VERSION,
            command_id: command_id.clone(),
            agent_id: startup.agent.id.clone(),
            owner: ResourceOwner::Person {
                subject: startup.agent.owner.clone(),
            },
            actor: ResourceActor::Human {
                subject: startup.agent.owner.clone(),
            },
            source: AgentCommandSource {
                kind: AgentSourceKind::Api,
                reference: startup.lease.op_id.clone(),
            },
            correlation_id: startup.lease.op_id.clone(),
            authorization: AgentAuthorizationRevision {
                authority_id: "prepared-startup".into(),
                policy_revision: 1,
                grant_revision: None,
                replay_principal: None,
            },
            request_fingerprint: command.fingerprint().unwrap(),
            command,
        },
        response_id: Some(AgentResponseId("prepared-original-response".into())),
        admitted_at: seed::NOW.into(),
        agent_order: 1,
        event_cursor: 1,
    });
    let hold = format!("command:{command_id}");
    startup.first_command_hold = Some(hold.clone());
    let options = crate::sandbox::runtime_mapping::runtime_options(
        &startup.agent,
        &startup.sandbox,
        &startup.worktree,
    );
    let key = transfer_lease
        .effect_keys(startup.sandbox.id.as_str())
        .supervisor_operation_key("prepare_agent_resources");
    let request = PrepareAgentResourcesRequest::new_v4(
        transfer_lease.op_fence,
        PrepareAgentResourcesPayload {
            rt_op_id: key.to_string(),
            credential: CredentialPlan {
                value: RuntimeCredential::new("fixture-credential"),
                custody_generation: Some(1),
                github_route: None,
            },
            resources: AgentResourcePlan {
                agent_id: options.slot.clone(),
                worktree: WorktreeTarget {
                    workspace: startup.workspace.name.clone(),
                    name: startup.worktree.name.clone(),
                },
                base: startup.workspace.resolved_commit.clone().unwrap(),
                files: vec![],
                symlinks: vec![],
                skills: vec![],
            },
            conversation_id: conversation_id.clone(),
            launch: AgentProcessPlan {
                program: "fixture-agent".into(),
                args: vec![],
                env: Default::default(),
            },
        },
        MutationProvenance {
            originating_fence: transfer_lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: startup.sandbox.id.to_string(),
                generation: 4,
                home_identity,
                boot_id,
            },
            workspace_id: Some(startup.workspace.id.to_string()),
        },
    );
    let response = PrepareAgentResourcesResponse::new(
        transfer_lease.op_fence,
        PrepareAgentResourcesReceipt {
            rt_op_id: key.to_string(),
            resources: PreparedAgentResources {
                agent_id: options.slot,
                worktree_path: startup.worktree.path.clone(),
                branch: startup.worktree.branch.clone(),
                base_commit: request.request.resources.base.clone(),
                home: options.home_directory,
            },
            conversation_id,
            output_stream_id: uuid::Uuid::from_u128(11),
        },
    );
    let verified =
        verify_prepared_transfer(&startup, &transfer_lease, &request, &response).unwrap();
    assert_eq!(verified.attachment.rt_op_id, key.as_str());
    assert_eq!(verified.attachment.authority_fence, transfer_lease.op_fence);
    assert_eq!(
        verified.attachment.stream_id,
        Some(response.receipt.output_stream_id)
    );
    assert_eq!(verified.conversation_generation, 1);
    assert_eq!(verified.command_id.as_ref(), Some(&command_id));
    assert_eq!(verified.command_hold.as_deref(), Some(hold.as_str()));
    assert_eq!(verified.startup_operation_id, startup.lease.op_id);
    assert_eq!(verified.startup_fence, startup.lease.op_fence);
    assert_eq!(
        verify_prepared_transfer(&startup, &transfer_lease, &request, &response).unwrap(),
        verified
    );
    let mut replay_request = request.clone();
    replay_request.request.credential.value = RuntimeCredential::new("redelivered-fixture-key");
    assert_eq!(
        verify_prepared_transfer(&startup, &transfer_lease, &replay_request, &response).unwrap(),
        verified
    );
    let successor_lease = transfer_lease
        .take_over("replacement-member".into(), 2_000)
        .unwrap();
    let mut recovered = startup.clone();
    recovered.sandbox_fence = Some(successor_lease.op_fence);
    replay_request.authority_fence = successor_lease.op_fence;
    let mut replay_response = response.clone();
    replay_response.authority_fence = successor_lease.op_fence;
    let replay = verify_prepared_transfer(
        &recovered,
        &successor_lease,
        &replay_request,
        &replay_response,
    )
    .unwrap();
    assert_eq!(replay.request_sha256, verified.request_sha256);
    assert_eq!(replay.attachment.rt_op_id, verified.attachment.rt_op_id);
    assert_eq!(replay.attachment.authority_fence, successor_lease.op_fence);
    assert_eq!(replay.attachment.stream_id, verified.attachment.stream_id);
    assert_eq!(replay.command_id.as_ref(), Some(&command_id));
    assert_eq!(replay.command_hold, verified.command_hold);
    assert_eq!(replay.startup_operation_id, verified.startup_operation_id);
    assert_eq!(replay.startup_fence, verified.startup_fence);
    let mut stale = response.clone();
    stale.receipt.conversation_id = ConversationId::new("other-conversation");
    assert_eq!(
        verify_prepared_transfer(&startup, &transfer_lease, &request, &stale),
        Err(SandboxStoreError::Conflict)
    );
    let mut replaced_hold = startup.clone();
    replaced_hold.first_command_hold = Some("command:successor".into());
    assert_eq!(
        verify_prepared_transfer(&replaced_hold, &transfer_lease, &request, &response),
        Err(SandboxStoreError::Conflict)
    );
    let mut successor = startup.clone();
    successor.sandbox_fence = Some(transfer_lease.op_fence + 1);
    assert_eq!(
        verify_prepared_transfer(&successor, &transfer_lease, &request, &response),
        Err(SandboxStoreError::Conflict)
    );
    let wrong_agent = layer2_core::AgentId::generate();
    startup.first_command.as_mut().unwrap().envelope.agent_id = wrong_agent;
    assert_eq!(
        verify_prepared_transfer(&startup, &transfer_lease, &request, &response),
        Err(SandboxStoreError::Conflict)
    );
}
