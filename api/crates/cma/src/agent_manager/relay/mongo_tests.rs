use super::*;
use layer2_core::agent_ownership::{observed_transport, transport_observation_scope};
use layer3_adapter::{
    hosted::HostedControlTransport,
    owner_control::{OwnerControlRoute, OwnerControlRouter},
    wire::{RequestFrame, ResponseFrame},
    BrowserObservation, BrowserOperation, BrowserReceipt, BrowserRequest, BrowserState,
    RuntimeHandle,
};
use std::sync::Mutex;

#[path = "settings_http_tests.rs"]
mod settings;

#[path = "drain_tests.rs"]
mod drain;

#[path = "tests/file_handoff.rs"]
mod file_handoff;

#[path = "shared_stream_tests.rs"]
mod shared_streams;

#[path = "preferences_tests.rs"]
mod preferences;

struct BrowserStatusTransport(Mutex<Vec<OwnershipToken>>);
#[async_trait::async_trait]
impl HostedControlTransport for BrowserStatusTransport {
    async fn exchange(
        &self,
        _: &RuntimeHandle,
        request: RequestFrame,
    ) -> layer3_adapter::Result<ResponseFrame> {
        let RequestFrame::Browser(request) = request else {
            panic!("unexpected control")
        };
        assert_eq!(request.operation, BrowserOperation::Status);
        self.0.lock().unwrap().push(
            layer2_core::agent_ownership::execution_owner()
                .expect("browser status has current owner authority"),
        );
        Ok(ResponseFrame::Browser(BrowserReceipt {
            agent_id: request.agent_id,
            boot_id: request.boot_id,
            observation: BrowserObservation::idle(BrowserState::Ready),
        }))
    }
    async fn retire(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        unreachable!()
    }
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn maintenance_control_uses_owner_and_captures_epoch_with_real_mongo_lineage() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{database, fixture};
    for count in [2, 3] {
        let (mongo, name, durable) = database().await;
        let (sandbox, agent) = fixture(&durable, "maintenance-relay").await;
        let durable = Arc::new(durable);
        let (store, instances) = cluster(count).await;
        store.set_parent(agent.id.clone(), sandbox.id.clone());
        let (owner, authority) = acquire(&store, &instances, &agent.id).await;
        let adapter = Arc::new(layer3_adapter::codex::CodexAdapter::with_backend(
            layer3_adapter::hosted::InMemoryHostedBackend::default(),
            Default::default(),
        ));
        let hydrator = crate::sandbox::runtime_attachment::RuntimeHydrator::shared(
            adapter,
            "fixture",
            durable.clone(),
        );
        let mut transports = Vec::new();
        for instance in &instances {
            let transport = Arc::new(BrowserStatusTransport(Mutex::default()));
            instance.relay.install_controls(
                durable.clone(),
                hydrator.clone(),
                vec![(OwnerControlRoute::new("synthetic"), transport.clone())],
            );
            transports.push(transport);
        }
        let runtime = RuntimeHandle(sandbox.runtime.unwrap().runtime_id);
        let frame = BrowserRequest {
            agent_id: layer3_adapter::AgentSlot::new(agent.id.to_string()),
            sandbox_id: sandbox.id.to_string(),
            runtime_generation: 1,
            boot_id: "synthetic-boot".into(),
            operation: BrowserOperation::Status,
            observer: None,
            context_id: None,
        };
        let request = RequestFrame::Browser(frame.clone());
        for instance in &instances {
            transport_observation_scope(async {
                let result = instance
                    .relay
                    .route("synthetic", &runtime, &request)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    result,
                    ResponseFrame::Browser(BrowserReceipt {
                        agent_id: frame.agent_id.clone(),
                        boot_id: frame.boot_id.clone(),
                        observation: BrowserObservation::idle(BrowserState::Ready),
                    })
                );
                assert_eq!(observed_transport(&agent.id), Some(authority.token.clone()));
            })
            .await;
        }
        for (index, transport) in transports.iter().enumerate() {
            assert_eq!(
                transport.0.lock().unwrap().len(),
                if index == owner { count } else { 0 }
            );
        }
        assert!(instances[(owner + 1) % count]
            .relay
            .route(
                "synthetic",
                &RuntimeHandle("wrong-runtime".into()),
                &request
            )
            .await
            .unwrap()
            .is_err());
        // Only never-adopted prepared Agents may use legacy control. A released
        // permanent epoch must still refuse fallback if its aggregate is absent.
        let unadopted = RequestFrame::Browser(BrowserRequest {
            agent_id: layer3_adapter::AgentSlot::new("prepared-unadopted"),
            ..frame
        });
        assert!(instances[0]
            .relay
            .route("synthetic", &runtime, &unadopted)
            .await
            .is_none());
        mongo
            .database(&name)
            .collection::<mongodb::bson::Document>("agents")
            .delete_one(mongodb::bson::doc! {"_id": agent.id.as_str()})
            .await
            .unwrap();
        instances[owner]
            .coordinator
            .handoff(&authority, async { Ok(()) })
            .await
            .unwrap();
        assert!(store.owner(&agent.id).await.unwrap().is_none());
        assert!(instances[0]
            .relay
            .route("synthetic", &runtime, &request)
            .await
            .unwrap()
            .is_err());
        mongo.database(&name).drop().await.unwrap();
    }
}

#[path = "tests/file_read_retry/mod.rs"]
mod file_read_retry;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn local_commit_wakes_before_next_tick() {
    use crate::sandbox::native_retire::{
        RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
    };
    use futures_util::FutureExt as _;
    use layer2_core::sandbox::store::SandboxStore;
    use mongodb::bson::DateTime;

    let (mongo, name, store) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let parent = crate::auth::test_resources::sandbox("sbx-poke-commit", "poke-owner");
    store.create_sandbox(parent.clone()).await.unwrap();
    let (_, instances) = cluster(1).await;
    let (wake, lanes) = poke_contracts::configure(&instances[0]).await;
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-poke-retire",
        member: &instances[0].coordinator.instance_id,
        now_ms: DateTime::now().timestamp_millis(),
    };
    let emit =
        |id: &layer2_core::SandboxId, outcome: &RetirementOutcome| wake.retirement(id, outcome);
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&request, emit)
        .await
        .unwrap()
    else {
        panic!("expected a confirmed seal");
    };
    assert!(lanes[3].notified().now_or_never().is_some());
    assert!(lanes[..3]
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));
    assert_eq!(
        store
            .seal_retirement_with_wake(&request, emit)
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );
    assert!(lanes[3].notified().now_or_never().is_some());

    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert!(matches!(
        store
            .publish_retirement(&target, request.now_ms, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let terminal = store
        .seal_retirement_with_wake(&request, emit)
        .await
        .unwrap();
    assert!(matches!(terminal, RetirementOutcome::Retired { .. }));
    assert!(lanes
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));
    mongo.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn uncommitted_write_never_wakes() {
    use crate::sandbox::native_retire::RetireRequest;
    use futures_util::FutureExt as _;
    use layer2_core::sandbox::store::SandboxStore;
    use mongodb::bson::{doc, DateTime, Document};

    let (mongo, name, store) =
        crate::store::sandbox_maintenance::mongo_integration_tests::database().await;
    let db = mongo.database(&name);
    let parent = crate::auth::test_resources::sandbox("sbx-poke-abort", "poke-owner");
    store.create_sandbox(parent.clone()).await.unwrap();
    let rows = db.collection::<Document>("sandboxes");
    let key = doc! {"_id": parent.id.as_str()};
    let before = rows.find_one(key.clone()).await.unwrap().unwrap();
    db.run_command(
        doc! {"collMod": "sandboxes", "validator": {"retirement_seal": {"$exists": false}}},
    )
    .await
    .unwrap();

    let (_, instances) = cluster(1).await;
    let (wake, lanes) = poke_contracts::configure(&instances[0]).await;
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-aborted-retire",
        member: &instances[0].coordinator.instance_id,
        now_ms: DateTime::now().timestamp_millis(),
    };
    let error = store
        .seal_retirement_with_wake(&request, |id, outcome| wake.retirement(id, outcome))
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("Document failed validation"),
        "{error}"
    );
    assert_eq!(rows.find_one(key).await.unwrap(), Some(before));
    assert!(lanes
        .iter()
        .all(|lane| lane.notified().now_or_never().is_none()));
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_poke_is_recovered_within_three_seconds() {
    crate::sandbox::worker::exercise_scoped_sandbox_discovery_after_lost_wake().await;
}
