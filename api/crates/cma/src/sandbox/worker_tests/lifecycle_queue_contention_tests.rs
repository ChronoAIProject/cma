use super::*;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker::lifecycle::reopen_owned::{
    ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
};
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_dispatch_fixture_scope;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::agent_io::{AgentCommandStore, AgentResponseStatus};
use layer2_core::sandbox::store::{AgentLogStore, AgentStore, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, CredentialPlan, ReopenAgent, RetainedDirectoryTombstone, RuntimeIdentity,
};
use layer3_adapter::{AgentSlot, ConversationId, RuntimeCredential};
use mongodb::{bson::doc, options::ClientOptions, Client};

use super::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn lifecycle_queue_write_conflicts_release_the_original_lease_and_settle_once() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
        .expect("disposable failpoint-enabled Mongo URI is required");
    for failures in [1_i32, 5, 15] {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let app = format!("cma-lifecycle-contention-{suffix}");
        let database = format!("cma_lifecycle_contention_{suffix}");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let client = Client::with_options(options).unwrap();
        let store = Arc::new(MongoSandboxStore::open(&client, &database).await.unwrap());
        let reader = Arc::new(MongoSandboxStore::open(&admin, &database).await.unwrap());

        let at = layer2_core::now_rfc3339();
        let (reviving, admitted, agent, command, tombstones) =
            store.admit_reopen_fixture(&at).await;
        let command_id = &command.receipt.envelope.command_id;
        let shard = layer2_core::sandbox_shard_id(reviving.id.as_str());
        let original = reader
            .read_admitted_sandbox_operation(&reviving.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(original.lease, admitted);
        let source = reviving.retained_runtime_binding().unwrap();
        let handle = RuntimeHandle::new(source.runtime_id.clone());
        let runtime = RuntimeIdentity {
            sandbox_id: reviving.id.to_string(),
            generation: original.runtime_generation,
            home_identity: reviving
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            boot_id: "b".repeat(32),
        };
        let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
            runtime.clone(),
            false,
        ));
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let status = adapter.status().unwrap();
        let phases = reader.sandbox_phases("reviving");
        let original_log = reader.agent_log(&agent.id, 0, 20).await.unwrap();
        let before_dispatch_ms = phases.server_time_ms().await.unwrap();
        let first = batch(&original, &runtime, &agent, &tombstones, before_dispatch_ms);
        let effect = first.dispatch_identity(&handle).unwrap();
        let (receipt, ()) = tokio::time::timeout(Duration::from_secs(4), async {
            tokio::join!(
                retained_dispatch_fixture_scope(
                    &store,
                    &original,
                    worker.dispatch_retained_reopen(
                        &store, &original, &reviving, &handle, &status, first
                    )
                ),
                adapter.before_releasing_reply(async {}),
            )
        })
        .await
        .expect("the first batch must receive its intact acknowledgement");
        let receipt = receipt.unwrap();
        assert_eq!(adapter.executions(), 1);
        let before_publish_ms = phases.server_time_ms().await.unwrap();
        assert!(before_publish_ms < original.lease.lease_until_ms);

        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": { "times": failures },
                "data": { "failCommands": ["update"], "appName": &app,
                    "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"] },
            })
            .await
            .unwrap();
        let result = receipt
            .publish(&store, &original, before_publish_ms, &at)
            .await;
        admin
            .database("admin")
            .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
            .await
            .expect("disable the fixture failpoint before inspecting the transaction");
        assert!(
            matches!(result, Err(SandboxStoreError::Unavailable(_))),
            "Phase C must report the injected conflict: {result:?}"
        );

        let after_conflict = reader.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(after_conflict.status, SandboxStatus::Reviving);
        assert_eq!(after_conflict.lifecycle.home, reviving.lifecycle.home);
        assert_eq!(after_conflict.retained_runtime_binding(), Some(source));
        assert_eq!(
            reader.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        assert_eq!(
            reader.agent_log(&agent.id, 0, 20).await.unwrap(),
            original_log
        );
        assert_eq!(
            reader.get_command(command_id).await.unwrap(),
            Some(command.clone())
        );
        assert_eq!(
            reader
                .read_admitted_sandbox_operation(&reviving.id, shard)
                .await
                .unwrap(),
            Some(original.clone()),
        );

        wait_until_server_due(
            &admin,
            SystemTime::UNIX_EPOCH + Duration::from_millis(original.lease.lease_until_ms as u64),
        )
        .await;
        let claimed = phases
            .claim_expired_operation(
                &original,
                &original.lease.owner_member,
                original.owner_epoch,
            )
            .await
            .unwrap();
        let Confirmed::Applied(retry) = claimed else {
            panic!("the expired holder must release custody: {claimed:?}");
        };
        assert!(retry.lease.op_fence > original.lease.op_fence);
        assert_eq!(retry.lease.op_id, original.lease.op_id);
        assert_eq!(retry.lease.originating_fence(), original.lease.op_fence);
        assert_eq!(retry.lease.deadline_at_ms, original.lease.deadline_at_ms);
        assert_eq!(retry.runtime_generation, original.runtime_generation);

        let retry_ms = phases.server_time_ms().await.unwrap();
        let repeated = batch(&retry, &runtime, &agent, &tombstones, retry_ms);
        let repeated_effect = repeated.dispatch_identity(&handle).unwrap();
        assert_eq!(repeated_effect.payload_sha256, effect.payload_sha256);
        let restarted = retained_worker(store.clone(), adapter.clone()).await;
        let (receipt, ()) = tokio::time::timeout(Duration::from_secs(4), async {
            tokio::join!(
                retained_dispatch_fixture_scope(
                    &store,
                    &retry,
                    restarted.dispatch_retained_reopen(
                        &store,
                        &retry,
                        &after_conflict,
                        &handle,
                        &status,
                        repeated
                    )
                ),
                adapter.before_releasing_reply(async {}),
            )
        })
        .await
        .expect("the successor must recover the same runtime acknowledgement");
        assert_eq!(
            receipt
                .unwrap()
                .publish(&store, &retry, retry_ms, &at)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        assert_eq!(adapter.executions(), 1);

        let active = reader.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        assert_eq!(active.lifecycle.home, reviving.lifecycle.home);
        let binding = active.runtime.as_ref().unwrap();
        assert_eq!(binding.runtime_id, source.runtime_id);
        assert_eq!(binding.runtime_version, source.runtime_version);
        assert_eq!(binding.provision_generation, Some(retry.runtime_generation));
        assert_eq!(binding.boot_id.as_deref(), Some(runtime.boot_id.as_str()));
        let retained = reader.get_agent(&agent.id).await.unwrap().unwrap();
        assert_eq!(retained.status, AgentStatus::Ready);
        assert_eq!(
            retained.conversation.conversation_id,
            agent.conversation.conversation_id
        );
        assert_eq!(
            retained.conversation.last_seq,
            agent.conversation.last_seq + 2
        );
        let log = reader.agent_log(&agent.id, 0, 20).await.unwrap();
        assert_eq!(log.len(), original_log.len() + 2);
        assert_eq!(&log[..original_log.len()], original_log.as_slice());
        assert_eq!(
            log[original_log.len()].kind,
            layer2_core::sandbox::AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: retry.runtime_generation,
            }
        );
        let resolved = reader.get_command(command_id).await.unwrap().unwrap();
        assert_eq!(resolved.receipt, command.receipt);
        assert_eq!(resolved.queue_deadline, command.queue_deadline);
        assert_eq!(resolved.work, command.work);
        assert_eq!(resolved.status, AgentResponseStatus::Queued);
        assert_eq!(resolved.revision, command.revision + 1);
        let events = reader.sandbox_events(&reviving.id, 0, 50).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event.kind, SandboxEventKind::Revived))
                .count(),
            1
        );
        client.database(&database).drop().await.unwrap();
    }
}

fn batch(
    ctx: &OperationContext,
    runtime: &RuntimeIdentity,
    agent: &Agent,
    tombstones: &[RetainedDirectoryTombstone],
    now_ms: i64,
) -> RetainedReopenBatch {
    RetainedReopenBatch::new(
        ReopenAuthority {
            lease: &ctx.lease,
            originating_fence: ctx.lease.originating_fence(),
            owner_epoch: ctx.owner_epoch,
            runtime: runtime.clone(),
            attempt: ReopenAttempt::Revive,
            now_ms,
        },
        CredentialPlan {
            github_public_only: false,
            value: RuntimeCredential::new(""),
            custody_generation: None,
            github_route: None,
        },
        tombstones.to_vec(),
        vec![(
            agent,
            ReopenAgent {
                agent_id: AgentSlot::new(agent.id.to_string()),
                conversation_id: ConversationId::new(
                    agent.conversation.conversation_id.as_deref().unwrap(),
                ),
                cwd: "/home/test/work".into(),
                home: "/home/test/agent".into(),
                launch: AgentProcessPlan {
                    program: "fixture-agent".into(),
                    args: Vec::new(),
                    env: Default::default(),
                },
            },
        )],
    )
    .unwrap()
}

async fn wait_until_server_due(client: &Client, due: SystemTime) {
    let server = client
        .database("admin")
        .run_command(doc! {"hello":1_i32})
        .await
        .unwrap();
    let now = server.get_datetime("localTime").unwrap().to_system_time();
    let remaining = due.duration_since(now).unwrap_or_default();
    assert!(remaining <= Duration::from_secs(40));
    // Acquisition uses Mongo's clock, so the persisted owner must actually expire.
    tokio::time::sleep(remaining + Duration::from_millis(20)).await;
}
