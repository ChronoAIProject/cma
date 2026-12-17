use super::*;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_controls::atomic_pause_revive::retained_command_epoch;
use crate::store::sandbox_transactions::{atomic_update::ActiveImageUpdate, ApplyError};
use crate::store::{AuthEncryptionKey, MongoAgentAccessToolSource};
use base64::Engine as _;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady};
use layer3_adapter::hosted::{HostedAccessToolSource, NumberedAccessToolOpen};
use layer3_adapter::wire::v4::MutationProvenance;
use layer3_adapter::{AdapterError, AgentOpenRequest, RuntimeHandle};

const TARGET: &str =
    "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn access_tools(store: &Arc<MongoSandboxStore>) -> Arc<MongoAgentAccessToolSource> {
    let encoded = base64::engine::general_purpose::STANDARD.encode([9_u8; 32]);
    let key = AuthEncryptionKey::from_base64(&encoded).unwrap();
    MongoAgentAccessToolSource::new(store.clone(), "https://control.example.test", &key).unwrap()
}

pub(super) async fn enroll_startup_access(
    store: &Arc<MongoSandboxStore>,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    provenance: &MutationProvenance,
) {
    let tools = access_tools(store);
    let runtime = RuntimeHandle(claim.sandbox.runtime.as_ref().unwrap().runtime_id.clone());
    let options = crate::sandbox::runtime_options(&claim.agent, &claim.sandbox, &claim.worktree);
    let attachment = AgentOpenRequest::new(proof.effect_key.clone(), options.clone(), None);
    let open = NumberedAccessToolOpen {
        attachment: &attachment,
        payload_sha256: &proof.open_request_sha256,
        provenance,
        authority_fence: claim.lease.op_fence,
    };
    let binding = tools
        .resolve_numbered(&runtime, &open)
        .await
        .unwrap()
        .expect("the live initial StartAgent may enroll its exact Open");
    tools
        .confirm_numbered_open(&binding, &open, &proof.conversation_id)
        .await
        .unwrap();

    let before = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    assert_eq!(before.status, AgentStatus::Starting);
    assert_eq!(before.operation_lease(), Some(&claim.lease));
    let premature =
        AgentOpenRequest::new("e".repeat(64), options, Some(proof.conversation_id.clone()));
    assert!(matches!(
        tools
            .resolve(&runtime, &premature, open.authority_fence)
            .await,
        Err(AdapterError::Rejected(_))
    ));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn revived_setup_resolves_before_image_update_admission() {
    let f = Box::pin(Fixture::for_retained_setup()).await;
    let id = &f.source.receipt.envelope.command_id;
    let active = f
        .store
        .get_sandbox(&f.agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        active.runtime.as_ref().unwrap().provision_generation,
        Some(1)
    );
    assert_eq!(f.agent.conversation.runtime_generation, Some(1));
    let original_access = f
        .store
        .agent_access_tools
        .find_one(doc! {
            "agent_id": f.agent.id.as_str(),
            "record.scope.runtime.provision_generation": 1_i64,
        })
        .await
        .unwrap()
        .unwrap();
    let revived =
        Box::pin(
            f.store
                .pause_and_revive_setup_fixture(&f.client, &f.database, &active, &f.agent),
        )
        .await;
    assert_eq!(revived.status, SandboxStatus::Active);
    let runtime = revived.runtime.as_ref().unwrap();
    assert_eq!(runtime.provision_generation, Some(2));
    assert_ne!(runtime.boot_id, active.runtime.as_ref().unwrap().boot_id);
    let agent = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Ready);
    assert!(agent.operation_lease().is_none());
    assert_eq!(agent.conversation.runtime_generation, Some(2));
    assert_eq!(
        agent.conversation.conversation_id,
        f.agent.conversation.conversation_id
    );
    let queued = f.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(queued.receipt, f.source.receipt);
    assert_eq!(queued.status, AgentResponseStatus::Queued);
    assert!(queued.work.dispatch.is_none());
    assert_eq!(f.sends.load(Ordering::SeqCst), 0);

    // Both admissions must use the receiver elected by Revive. A stale
    // epoch would mask the unresolved setup command in the first attempt.
    let row = f
        .store
        .sandboxes
        .find_one(doc! {"_id": revived.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let epoch = retained_command_epoch(&row).unwrap();
    assert!(epoch > 0);
    let at = layer2_core::now_rfc3339();
    let mut session = f.client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let now = f
        .store
        .sandbox_phases("active")
        .server_time_ms()
        .await
        .unwrap();
    assert!(matches!(
        f.store
            .stage_active_image_update_with_agents(scope, &revived, update_request(now, &at, epoch))
            .await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(
        f.store.get_sandbox(&revived.id).await.unwrap().as_ref(),
        Some(&revived)
    );

    let tools = access_tools(&f.store);
    let row = f
        .store
        .agents
        .find_one(doc! {"_id":agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let attachment = row.get_document("runtime_attachment").unwrap();
    let fence = u64::try_from(attachment.get_i64("authority_fence").unwrap()).unwrap();
    let conversation = agent.conversation.conversation_id.as_deref().unwrap();
    assert_eq!(attachment.get_i64("conversation_generation").unwrap(), 2);
    assert_eq!(
        attachment.get_str("boot_id").unwrap(),
        runtime.boot_id.as_deref().unwrap()
    );
    assert_eq!(attachment.get_str("conversation_id").unwrap(), conversation);
    assert_eq!(
        attachment.get_str("runtime_id").unwrap(),
        runtime.runtime_id
    );
    let worktree = f
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let effect_id = attachment.get_str("rt_op_id").unwrap();
    assert_eq!(effect_id.len(), 64);
    assert!(effect_id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let request = AgentOpenRequest::new(
        effect_id,
        crate::sandbox::runtime_options(&agent, &revived, &worktree),
        Some(conversation.to_owned()),
    );
    let runtime_handle = RuntimeHandle(runtime.runtime_id.clone());
    assert!(matches!(
        tools.resolve(&runtime_handle, &request, fence + 1).await,
        Err(AdapterError::Rejected(_))
    ));
    let binding = tools
        .resolve(&runtime_handle, &request, fence)
        .await
        .expect("the published Revive attachment must authorize access-tool resolve")
        .expect("the previously confirmed access tool must remain enrolled");
    tools
        .confirm_open(&binding, conversation)
        .await
        .expect("the published Revive attachment must authorize confirmation");
    let bearer = tools.setup_fixture_bearer(&agent.id, &runtime_handle).await;
    tools
        .authenticate_setup(&bearer)
        .await
        .expect("the confirmed Revive attachment must authorize discovery");
    assert_eq!(
        f.store
            .agent_access_tools
            .find_one(doc! {
                "_id": original_access.get("_id").unwrap().clone(),
            })
            .await
            .unwrap(),
        Some(original_access),
    );

    f.worker.run_one(id).await.unwrap();
    let dispatched = f.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(dispatched.receipt, f.source.receipt);
    assert_eq!(
        dispatched
            .work
            .dispatch
            .as_ref()
            .unwrap()
            .runtime_generation,
        2
    );
    let mut assembly = AgentMessageAssembly::default();
    DurableAgentUpdateRecorder::new(f.store.clone())
        .record_update(
            &agent.id,
            2,
            &mut assembly,
            &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    f.store.reconcile_command(id).await.unwrap();
    let completed = f.store.get_command(id).await.unwrap().unwrap();
    assert_eq!(completed.receipt, f.source.receipt);
    assert_eq!(completed.status, AgentResponseStatus::Completed);
    assert_eq!(f.sends.load(Ordering::SeqCst), 1);

    let at = layer2_core::now_rfc3339();
    let now = f
        .store
        .sandbox_phases("active")
        .server_time_ms()
        .await
        .unwrap();
    let current = f.store.get_sandbox(&revived.id).await.unwrap().unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let (commit, rotating, lease, target) = f
        .store
        .stage_active_image_update_with_agents(scope, &current, update_request(now, &at, epoch))
        .await
        .unwrap();
    commit.commit_transaction().await.unwrap();
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(rotating.in_flight_operation(), Some(&lease));
    assert_eq!(target.original, *runtime);
    assert_eq!(target.target_image, TARGET);
    assert_eq!(target.generation, 3);
    assert_eq!(
        f.store.get_sandbox(&revived.id).await.unwrap(),
        Some(rotating)
    );
    f.close().await;
}

fn update_request(now: i64, at: &str, owner_epoch: u64) -> ActiveImageUpdate<'_> {
    ActiveImageUpdate {
        request_id: "fixture-revived-setup-update",
        operation_id: "fixture-revived-setup-update-operation",
        target_image: TARGET,
        owner_member: "fixture-member",
        owner_epoch,
        admitted_at_ms: now,
        at,
    }
}
