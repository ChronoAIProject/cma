use super::retiring_runtime_capture::{assert_sidecars_present, seed_dispatched_teardown};
use super::*;
use crate::sandbox::binding_lifecycle_test_support::DurableLiveAgentStopper;
use crate::sandbox::worker::LiveAgentStopper;
use crate::sandbox::{LiveAgentRegistry, SandboxReconciler};
use crate::store::{
    agent_control_receipt::RESTART_PREDECESSOR_FIELD,
    agent_control_transaction::{
        restart::ACTIVE_RESTART_FIELD, restart_cancel::TEARDOWN, restart_dispatch::DISPATCH_FIELD,
        restart_teardown::FINISHED,
    },
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    SandboxReconciliationStore, SandboxRuntimeLossOutcome, SandboxRuntimeLossRequest,
};
use layer2_core::sandbox::{AgentCleanupDebt, SandboxInterruptionCause, SandboxPolicy};
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore,
    RuntimeProvisionRequest, SandboxAdapter,
};

pub(super) struct NonNativeHomes;

#[async_trait::async_trait]
impl HomeVolumeStore for NonNativeHomes {
    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(Vec::new())
    }

    async fn prepare(
        &self,
        _request: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<HomeVolumeReceipt> {
        Err(AdapterError::Unsupported("fixture".into()))
    }

    async fn verify(&self, _attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        Ok(())
    }

    async fn remove(
        &self,
        _request: &HomeVolumeRequest,
        _receipt: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        Ok(())
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn non_native_retirement_settles_restart_teardown_with_absent_inventory_and_local_debt() {
    for segmented in [false, true] {
        exercise_non_native(segmented).await;
    }
}

async fn exercise_non_native(segmented: bool) {
    let (client, name) = database("retire_non_native_restart").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let (mut stopped, mut source) = stopped_agent(&store).await;
    if segmented {
        cancellation::adopt(&client, &name, &store, &stopped).await;
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    }

    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let adapter = Arc::new(adapter.with_home_volumes(Arc::new(NonNativeHomes)));
    let mut parent = store
        .get_sandbox(&stopped.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let spec = crate::sandbox::sandbox_spec(&parent, "test").unwrap();
    let pinned_handle = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(1, spec.clone()))
        .await
        .unwrap();
    assert!(!pinned_handle.as_str().starts_with("agent-sandbox:"));
    let status = adapter.runtime_status(&pinned_handle).await.unwrap();
    let pinned_boot_id = status.boot_id;

    let expected = parent.revision;
    parent.runtime.as_mut().unwrap().runtime_id = pinned_handle.0.clone();
    parent.runtime.as_mut().unwrap().runtime_version =
        CodexSandboxSpec::default().deployment.image.uri;
    parent.runtime.as_mut().unwrap().boot_id = Some(pinned_boot_id.clone());
    parent.revision += 1;
    source.sandbox_revision = parent.revision;
    source.runtime.boot_id = pinned_boot_id;
    store.save_sandbox(expected, parent).await.unwrap();

    let now = SystemTime::now();
    let (retiring, scheduled, restart, accepted, dispatch) =
        seed_dispatched_teardown(&store, &stopped, &source, now).await;

    let new_reconciler = || {
        SandboxReconciler::new(
            store.clone(),
            adapter.clone(),
            Arc::new(SandboxPolicy::default()),
            "test".into(),
        )
    };

    // 1) Refusal while pinned non-native runtime is still present in inventory.
    new_reconciler().initialize(now).await.unwrap();
    assert_eq!(
        store.get_agent(&scheduled.id).await.unwrap(),
        Some(scheduled.clone())
    );
    assert_eq!(
        store
            .get_sandbox(&retiring.id)
            .await
            .unwrap()
            .unwrap()
            .runtime,
        retiring.runtime
    );
    assert_sidecars_present(&store, &scheduled.id).await;

    // 2) Refusal while a replacement runtime for the same Sandbox is present.
    adapter.teardown(&pinned_handle).await.unwrap();
    let replacement = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(2, spec))
        .await
        .unwrap();
    new_reconciler().initialize(now).await.unwrap();
    assert_eq!(
        store.get_agent(&scheduled.id).await.unwrap(),
        Some(scheduled.clone())
    );
    assert_eq!(
        store
            .get_sandbox(&retiring.id)
            .await
            .unwrap()
            .unwrap()
            .runtime,
        retiring.runtime
    );
    assert_sidecars_present(&store, &scheduled.id).await;

    // 3) Refusal when inventory is empty but non-local cleanup debt exists.
    adapter.teardown(&replacement).await.unwrap();
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    let mut with_external = store.get_agent(&scheduled.id).await.unwrap().unwrap();
    let original_debt = with_external.work.cleanup_debt.clone();
    with_external.work.cleanup_debt.push(AgentCleanupDebt {
        step: AgentWorkStep::DispatchFirstMessage,
        operation_id: "external-first-message".into(),
        request_sha256: "e".repeat(64),
    });
    with_external.revision += 1;
    replace_agent_fixture(&store, &with_external).await;
    new_reconciler().initialize(now).await.unwrap();
    assert_eq!(
        store.get_agent(&scheduled.id).await.unwrap(),
        Some(with_external.clone())
    );
    assert_sidecars_present(&store, &scheduled.id).await;

    // Restore local-only cleanup debt so the restart teardown is eligible.
    let mut local_only = with_external.clone();
    local_only.work.cleanup_debt = original_debt;
    local_only.revision += 1;
    replace_agent_fixture(&store, &local_only).await;

    // 4) Native runtime must NEVER take the non-native bypass even with empty inventory.
    let mut native_check = store.get_sandbox(&retiring.id).await.unwrap().unwrap();
    let saved_runtime_id = native_check.runtime.as_ref().unwrap().runtime_id.clone();
    native_check.runtime.as_mut().unwrap().runtime_id = "agent-sandbox:native:must-block".into();
    native_check.revision += 1;
    store
        .save_sandbox(retiring.revision, native_check.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .recover_runtime_loss(SandboxRuntimeLossRequest {
                sandbox_id: native_check.id.clone(),
                expected_revision: native_check.revision,
                expected_runtime: native_check.runtime.clone(),
                retain_runtime: false,
                native_retirement_finality: false,
                interruption_cause: SandboxInterruptionCause::RuntimeUnavailable,
                observed_at: rfc3339_at(SystemTime::now()),
            })
            .await
            .unwrap(),
        SandboxRuntimeLossOutcome::NotEligible
    );
    assert_sidecars_present(&store, &scheduled.id).await;

    // Restore non-native runtime binding and run reconciler against empty inventory.
    let mut restored_parent = native_check.clone();
    restored_parent.runtime.as_mut().unwrap().runtime_id = saved_runtime_id;
    restored_parent.revision += 1;
    store
        .save_sandbox(native_check.revision, restored_parent.clone())
        .await
        .unwrap();

    new_reconciler().initialize(now).await.unwrap();

    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    let settled_sandbox = reopened.get_sandbox(&retiring.id).await.unwrap().unwrap();
    assert_eq!(settled_sandbox.status, SandboxStatus::Retiring);
    assert_eq!(settled_sandbox.work.step, SandboxWorkStep::StopAgents);
    assert!(settled_sandbox.runtime.is_none());

    let settled = reopened.get_agent(&scheduled.id).await.unwrap().unwrap();
    assert_eq!(settled.status, AgentStatus::Stopped);
    assert_eq!(settled.stop_reason, Some(AgentStopReason::SandboxRetired));
    assert_eq!(settled.work.step, AgentWorkStep::None);
    assert!(settled.work.cleanup_debt.is_empty());
    assert!(settled.work.receipts.is_empty());

    let row = reopened
        .agents
        .find_one(doc! {"_id": settled.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let finished = row
        .get_document(FINISHED)
        .expect("FINISHED receipt must be recorded transactionally");
    assert_eq!(
        finished
            .get_document("proof")
            .unwrap()
            .get_str("kind")
            .unwrap(),
        "non_native_retirement_inventory"
    );
    assert_eq!(
        finished.get_i64("revision").unwrap(),
        i64::try_from(settled.revision).unwrap()
    );
    for key in [
        ACTIVE_RESTART_FIELD,
        DISPATCH_FIELD,
        TEARDOWN,
        RESTART_PREDECESSOR_FIELD,
    ] {
        assert!(!row.contains_key(key), "sidecar {key} must be cleared");
    }
    assert!(read_control_receipts(&row, &settled).is_ok());

    assert_eq!(
        reopened.prepare_agent_restart_dispatch(dispatch).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        reopened.schedule_agent_restart(restart).await.unwrap(),
        accepted
    );
    let registry = Arc::new(LiveAgentRegistry::default());
    let stop_gate = DurableLiveAgentStopper::new(store.clone(), registry)
        .stop_live_agents(&settled_sandbox, None, "non-native-retirement-stop")
        .await;
    assert!(stop_gate.is_ok(), "{stop_gate:?}");
    client.database(&name).drop().await.unwrap();
}
