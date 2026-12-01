use super::TARGET;
use crate::sandbox::worker::lifecycle::reopen_owned::{
    ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
};
use crate::sandbox::worker::SandboxWorker;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer2_core::sandbox::agent_io::AgentCommandStore;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{AgentStore, SandboxStore};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentReopenOutcome, CredentialPlan, ReopenAgent, RuntimeIdentity,
};
use layer3_adapter::{
    AdapterError, AgentSlot, ConversationId, ReleasedRuntimeSource, RuntimeCredential,
    RuntimeHandle,
};

#[path = "runtime_update_reopen_release_race.rs"]
mod release_race;
use release_race::ReleaseRace;

// The store test entry point still calls this helper. Runtime update now uses
// one retained supervisor batch and publishes only under current custody.
pub(crate) async fn exercise_runtime_update_reopen_http() {
    let (mongo, database_name, store) = database().await;
    let at = layer2_core::now_rfc3339();
    let (parent, previous, agent, command, tombstones) = store.admit_reopen_fixture(&at).await;
    let persisted_before = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let release = ReleaseRace::new(&mongo, &database_name).await;
    assert_eq!(release.source.snapshot().agent, TARGET);

    let now = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    let lease = ActiveOpLease::successor(
        Some(&previous),
        "fixture-image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "fixture-member".into(),
        now,
    )
    .unwrap();
    let retained = parent.retained_runtime_binding().unwrap();
    let handle = RuntimeHandle::new(retained.runtime_id.clone());
    let runtime = RuntimeIdentity {
        sandbox_id: parent.id.to_string(),
        generation: parent.lifecycle.runtime_generation_high_water + 1,
        home_identity: parent
            .retained_home_recovery()
            .unwrap()
            .home_identity
            .clone(),
        boot_id: "b".repeat(32),
    };
    let conversation = ConversationId::new(agent.conversation.conversation_id.clone().unwrap());
    let authority = || ReopenAuthority {
        lease: &lease,
        originating_fence: lease.originating_fence(),
        owner_epoch: 1,
        runtime: runtime.clone(),
        attempt: ReopenAttempt::UpdateTarget,
        now_ms: now,
    };
    let batch = || {
        RetainedReopenBatch::new(
            authority(),
            CredentialPlan {
                value: RuntimeCredential::new(""),
                custody_generation: None,
                github_route: None,
            },
            tombstones.clone(),
            vec![(
                &agent,
                ReopenAgent {
                    agent_id: AgentSlot::new(agent.id.to_string()),
                    conversation_id: conversation.clone(),
                    cwd: "/home/fixture/work".into(),
                    home: "/home/fixture/agent".into(),
                    launch: AgentProcessPlan {
                        program: "fixture-agent".into(),
                        args: Vec::new(),
                        env: Default::default(),
                    },
                },
            )],
        )
        .unwrap()
    };
    let adapter = SandboxWorker::retained_reopen_fixture_runtime(runtime.clone(), true);
    let request = batch();
    let key = lease
        .effect_keys(parent.id.as_str())
        .supervisor_operation_key("update.target.restore_reopen_batch");
    assert_eq!(request.request().request.rt_op_id, key.as_str());
    let admitted = request.dispatch_identity(&handle).unwrap();
    assert!(matches!(
        request.send(&adapter, &handle, &admitted).await,
        Err(AdapterError::Unavailable(_))
    ));
    release.promote_after_refusal().await;
    assert_eq!(
        release.source.refresh().await.unwrap().agent,
        release_race::NEXT
    );

    // A lost reply replays the original payload. A changed released image does
    // not replace the retained home, target generation or conversation pins.
    let replay = || batch().send(&adapter, &handle, &admitted);
    let receipt = replay().await.unwrap();
    let current = store.get_agent(&agent.id).await.unwrap().unwrap();
    let accepted = receipt
        .verify_publication(&authority(), &handle, std::slice::from_ref(&current))
        .unwrap();
    assert_eq!(accepted.acknowledged_tombstones(), tombstones);
    let [(position, AgentReopenOutcome::Reopened(reopened))] = accepted.outcomes() else {
        panic!("the original Agent must be the only accepted slot");
    };
    assert_eq!(position.last_seq, agent.conversation.last_seq);
    assert_eq!(reopened.conversation_id, conversation);
    let stream = uuid::Uuid::from_u128(1);
    let attachment = accepted
        .attachment_identity(&agent.id, Some(stream))
        .unwrap();
    assert_eq!(attachment.runtime, handle);
    assert_eq!(attachment.boot_id, runtime.boot_id);
    assert_eq!(attachment.stream_id, Some(stream));
    assert_eq!(attachment.rt_op_id, key.as_str());

    let mut moved_cursor = current.clone();
    moved_cursor.conversation.last_seq += 1;
    assert!(matches!(
        replay()
            .await
            .unwrap()
            .verify_publication(&authority(), &handle, &[moved_cursor]),
        Err(AdapterError::Rejected(_))
    ));
    let successor = lease
        .take_over("fixture-successor".into(), lease.lease_until_ms)
        .unwrap();
    let newer_authority = ReopenAuthority {
        lease: &successor,
        owner_epoch: 2,
        now_ms: lease.lease_until_ms,
        ..authority()
    };
    assert!(matches!(
        replay().await.unwrap().verify_publication(&newer_authority, &handle, &[current]),
        Err(AdapterError::StaleFence { current_fence }) if current_fence == successor.op_fence
    ));
    assert_eq!(adapter.executions(), 1);
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(persisted_before)
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert_eq!(
        store
            .get_command(&command.receipt.envelope.command_id)
            .await
            .unwrap(),
        Some(command)
    );
    mongo.database(&database_name).drop().await.unwrap();
}
