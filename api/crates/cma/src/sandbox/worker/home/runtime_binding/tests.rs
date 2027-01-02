use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use cma_core_store::create_rollback::create_allocation_dispatch::cold_allocation_dispatch;
use cma_operation_runner::fenced_timeout::provision_runtime_binding::bind_provision_runtime;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::SandboxStatus;
use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, RetainedAgentSettings, SandboxSpec,
};
use mongodb::bson::{self, doc};
use mongodb::event::{command::CommandEvent, EventHandler};
use tokio::sync::mpsc;

use super::{
    AdapterError, MongoSandboxStore, PhaseBError, RuntimeBindingEffects, RuntimeHandle,
    RuntimeProvisionRequest, RuntimeStatus, SandboxAdapter,
};
use crate::sandbox::worker::fenced_timeout::QuiescenceTarget;
use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture, LeaseTiming};

struct StatusAdapter<'a> {
    handle: &'a RuntimeHandle,
    observed: layer3_adapter::Result<RuntimeStatus>,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl SandboxAdapter for StatusAdapter<'_> {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<RuntimeStatus> {
        assert_eq!(handle, self.handle);
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.observed.clone()
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("a status read must use the already returned runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: RetainedAgentSettings,
        _: &str,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("a status read must not reconnect an Agent")
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("a status read must not query resources")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("a status read must not tear down the runtime")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn post_pod_status_refusals_skip_progress_and_stale_save_drops_the_binding() {
    let saves = Arc::new(AtomicUsize::new(0));
    let events = {
        let saves = saves.clone();
        EventHandler::callback(move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            if event.command.get_str("comment").ok() == Some("lifecycle.transition") {
                saves.fetch_add(1, Ordering::SeqCst);
            }
        })
    };
    let fixture = Fixture::open_observed(
        "CHRONO_TEST_MONGODB_URI",
        LeaseTiming::ActiveBudget,
        Some(events),
    )
    .await;
    let mut parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    parent.status = SandboxStatus::Provisioning;
    let fixture_runtime = parent.runtime.take().unwrap();
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let mut ctx = fixture.ctx.clone();
    ctx.sandbox_id = parent.id.clone();
    ctx.lease = ActiveOpLease::successor(
        None,
        format!("create:{}", parent.id),
        MajorOpKind::ProvisionSandbox,
        "binding-owner".into(),
        fixture.now_ms,
    )
    .unwrap();
    ctx.runtime_generation = fixture_runtime.provision_generation.unwrap();
    ctx.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: format!("sbx-{}", parent.id),
        claim: None,
        controller: None,
    };
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    parent.validate().unwrap();
    let key = doc! { "_id": parent.id.as_str() };
    let mut stored_lease = ctx.lease.clone();
    stored_lease.op_fence += 1;
    let stored = doc! {
        "_id": parent.id.as_str(),
        "status": "provisioning",
        "owner": parent.owner.as_str(),
        "revision": i64::try_from(parent.revision).unwrap(),
        "owner_epoch": i64::try_from(ctx.owner_epoch).unwrap(),
        "runtime_generation": i64::try_from(ctx.runtime_generation).unwrap(),
        "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.resource_id())),
        "op_attempt": i64::from(ctx.attempt),
        "op_lease": bson::serialize_to_document(&stored_lease).unwrap(),
        "op_quiescence_target": bson::serialize_to_document(&ctx.quiescence_target).unwrap(),
        "op_create_allocation_dispatch": cold_allocation_dispatch(&ctx).unwrap(),
        "record": bson::serialize_to_document(&parent).unwrap(),
    };
    fixture.rows.insert_one(stored.clone()).await.unwrap();

    let status: RuntimeStatus = serde_json::from_value(serde_json::json!({
        "sandbox_id": parent.id.as_str(),
        "generation": ctx.runtime_generation,
        "home_identity": home.identity().unwrap(),
        "boot_id": fixture_runtime.boot_id.unwrap(),
        "installation_ready": false,
        "credential_ready": false,
        "restore_pending": false,
        "agent_processes": 0,
    }))
    .unwrap();
    let image = fixture_runtime.runtime_version;
    let handle = RuntimeHandle(fixture_runtime.runtime_id);
    for (attachment, observed, expected, reads, attempts) in [
        (None, Ok(status.clone()), PhaseBError::Fatal, 0, 0),
        (
            Some(home.clone()),
            Err(AdapterError::Unavailable(
                "fixture status unavailable".into(),
            )),
            PhaseBError::RetryAfter(Duration::from_millis(250)),
            1,
            0,
        ),
        (Some(home), Ok(status), PhaseBError::CustodyLost, 1, 1),
    ] {
        let request = RuntimeProvisionRequest::new(
            ctx.runtime_generation,
            SandboxSpec {
                sandbox_id: parent.id.to_string(),
                runtime_image: Some(image.clone()),
                home_volume: attachment.map(Box::new),
                ..SandboxSpec::default()
            },
        );
        let adapter = StatusAdapter {
            handle: &handle,
            observed,
            reads: AtomicUsize::new(0),
        };
        let effects = RuntimeBindingEffects {
            adapter: &adapter,
            store: &fixture.store,
            ctx: &ctx,
        };
        let actual = bind_provision_runtime(
            &effects,
            &request,
            handle.clone(),
            image.clone(),
            ctx.runtime_generation,
            parent.clone(),
        )
        .await;
        assert_eq!(actual.unwrap_err(), expected);
        assert_eq!(adapter.reads.load(Ordering::SeqCst), reads);
        assert_eq!(saves.load(Ordering::SeqCst), attempts);
        assert_eq!(
            fixture.rows.find_one(key.clone()).await.unwrap(),
            Some(stored.clone())
        );
    }
    fixture.drop_database().await;
}
