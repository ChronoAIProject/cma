use super::retiring_runtime_capture::arm_restart;
use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::agent_control_receipt::DELETE_RECEIPT_FIELD;
use crate::store::outbox_debts::DebtPayload;
use layer2_core::rfc3339_at;
use layer3_adapter::codex::{CodexAdapter, CodexSandboxSpec};
use layer3_adapter::{
    AdapterError, HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore,
    RuntimeProvisionRequest, SandboxAdapter,
};
use mongodb::bson::DateTime;

struct NonNativeHomes;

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
async fn non_native_retirement_without_release_authority_preserves_armed_restart() {
    for segmented in [false, true] {
        assert_uncovered_runtime_refuses_retirement(segmented, false).await;
    }
}

pub(super) async fn assert_uncovered_runtime_refuses_retirement(segmented: bool, delete: bool) {
    let (client, name) = database("retire_non_native_restart").await;
    crate::store::MongoOperationStore::open_for_test(&client, &name)
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let ready = ready_conversation_fixture(&store, "non-native-restart-retirement").await;
    let mut deployment = CodexSandboxSpec::default();
    let image = format!("ghcr.io/fixture/runtime@sha256:{}", "a".repeat(64));
    deployment.deployment.image.uri.clone_from(&image);
    let (adapter, _) = CodexAdapter::in_memory(deployment);
    let adapter = adapter.with_home_volumes(Arc::new(NonNativeHomes));
    let mut parent = store.get_sandbox(&ready.sandbox_id).await.unwrap().unwrap();
    // The retained binding selects the image before the deployment default.
    parent
        .runtime
        .as_mut()
        .unwrap()
        .runtime_version
        .clone_from(&image);
    let spec = crate::sandbox::sandbox_spec(&parent, "test").unwrap();
    assert_eq!(spec.runtime_image.as_deref(), Some(image.as_str()));
    let original = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(1, spec.clone()))
        .await
        .unwrap();
    assert!(!original.as_str().starts_with("agent-sandbox:"));
    let boot = adapter.runtime_status(&original).await.unwrap().boot_id;

    let previous_revision = parent.revision;
    let mut home = SandboxHome::reserve(
        &parent.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture-seed".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "retained-home".into(),
        storage_generation: "retained-generation".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.runtime = Some(RuntimeBinding {
        runtime_id: original.0.clone(),
        runtime_version: image,
        boot_id: Some(boot),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    let key_sha256 = "b".repeat(64);
    let authority = parent.credential.current.as_mut().unwrap();
    authority.provider_key_id = format!("provided-{key_sha256}");
    authority.expires_at.clear();
    parent.credential.source =
        layer2_core::sandbox::SandboxCredentialSource::Provided { key_sha256 };
    parent.revision += 1;
    let updated = store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str(), "revision": i64::try_from(previous_revision).unwrap()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);

    let (mut stopped, source) = stop_fixture_on_parent(&store, ready, &parent, NOW, MINUTE).await;
    if segmented {
        cancellation::adopt(&client, &name, &store, &stopped).await;
        stopped = store.get_agent(&stopped.id).await.unwrap().unwrap();
    }
    let now = SystemTime::now();
    let (restart, accepted, armed) = arm_restart(&store, &stopped, &source, &parent, now).await;
    let delete_request = delete.then(|| AgentDeleteRequest {
        target: AgentControlTarget::from(&armed.claimed),
        requested_at: rfc3339_at(now),
    });
    let pending = if let Some(request) = &delete_request {
        let admitted = store
            .schedule_agent_delete(request.clone())
            .await
            .unwrap()
            .into_agent();
        admitted
    } else {
        armed.claimed
    };

    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    let before = agent_row(&peer, &pending.id).await;
    assert_eq!(before.contains_key(DELETE_RECEIPT_FIELD), delete);
    if delete {
        assert_eq!(before.get_str("status").unwrap(), "deleting");
    }
    let history = peer.agent_log(&pending.id, 0, 100).await.unwrap();
    let parent_events = peer.sandbox_events(&parent.id, 0, 100).await.unwrap();
    let retire = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retire-uncovered-non-native-runtime",
        member: "fixture-retiring-manager",
        now_ms: DateTime::now().timestamp_millis(),
    };
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());

    assert_refused(&store, &retire).await;
    adapter.teardown(&original).await.unwrap();
    let replacement = adapter
        .provision_runtime(&RuntimeProvisionRequest::new(2, spec))
        .await
        .unwrap();
    assert_ne!(replacement, original);
    assert_refused(&store, &retire).await;
    adapter.teardown(&replacement).await.unwrap();
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    assert_refused(&peer, &retire).await;

    assert_eq!(
        peer.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert_eq!(agent_row(&peer, &pending.id).await, before);
    assert_eq!(peer.agent_log(&pending.id, 0, 100).await.unwrap(), history);
    assert_eq!(
        peer.sandbox_events(&parent.id, 0, 100).await.unwrap(),
        parent_events
    );
    assert!(peer
        .outbox_debts()
        .due_in(&[shard], retire.now_ms, 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        peer.schedule_agent_restart(restart.clone()).await.unwrap(),
        accepted
    );
    if let Some(request) = &delete_request {
        assert_eq!(
            peer.schedule_agent_delete(request.clone()).await.unwrap(),
            AgentControlResult::Existing(pending.clone())
        );
    }
    assert_eq!(agent_row(&peer, &pending.id).await, before);
    assert_eq!(peer.agent_log(&pending.id, 0, 100).await.unwrap(), history);

    // U4 migration can retain the original runtime and home as one pending debt.
    // The seal may then close the Agent, but the unsupported provider proof must
    // keep the parent in retirement until that exact original debt settles.
    let key = layer2_core::DeterministicKeyTree::new(parent.id.as_str(), "", 1)
        .compensation_debt_key(layer2_core::CompensationDebtKind::HomeStorageRelease);
    let original_payload = doc! {
        "legacy_runtime": mongodb::bson::serialize_to_bson(parent.runtime.as_ref().unwrap()).unwrap(),
        "legacy_home": mongodb::bson::serialize_to_bson(parent.lifecycle.home.as_ref().unwrap()).unwrap(),
        "home_pvc": &parent.lifecycle.home.as_ref().unwrap().receipt.as_ref().unwrap().storage_reference,
    };
    let debt_collection = client
        .database(&name)
        .collection::<Document>("outbox_debts");
    let mut mismatched = original_payload.clone();
    mismatched
        .get_document_mut("legacy_runtime")
        .unwrap()
        .insert("runtime_id", "fixture-replacement");
    debt_collection.insert_one(doc! {
        "_id": &key, "debt_key": &key, "sandbox_id": parent.id.as_str(),
        "owner_id": parent.owner.as_str(), "kind": "home_storage_release", "op_fence": 1_i64,
        "payload": mismatched, "status": "pending", "attempts": 0_i32,
        "next_attempt_at_ms": retire.now_ms, "created_at_ms": retire.now_ms, "shard_id": i32::from(shard),
    }).await.unwrap();
    assert_refused(&peer, &retire).await;
    assert_eq!(agent_row(&peer, &pending.id).await, before);
    debt_collection
        .update_one(
            doc! {"_id": &key},
            doc! {"$set": {"payload": &original_payload}},
        )
        .await
        .unwrap();
    let RetirementOutcome::Sealed(seal) = peer
        .seal_retirement_with_wake(&retire, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("exact inherited debt must permit the local retirement seal");
    };
    let terminal = peer.get_agent(&pending.id).await.unwrap().unwrap();
    assert_eq!(terminal.status, AgentStatus::Deleted);
    let terminal_history = peer.agent_log(&pending.id, 0, 100).await.unwrap();
    assert!(terminal_history.starts_with(&history));
    assert_eq!(
        terminal_history
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
            .count(),
        1
    );
    let terminal_row = agent_row(&peer, &pending.id).await;
    assert_eq!(
        terminal_row.get(DELETE_RECEIPT_FIELD),
        before.get(DELETE_RECEIPT_FIELD)
    );
    let debts = peer
        .outbox_debts()
        .due_in(&[shard], retire.now_ms, 10)
        .await
        .unwrap();
    assert!(debts.iter().any(|debt| debt.debt_key == key && matches!(&debt.payload, DebtPayload::MigratedHome(payload) if payload == &original_payload)));
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &seal.op_id,
        write_fence: seal.op_fence,
    };
    assert_eq!(
        peer.publish_retirement(&target, retire.now_ms, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(
        peer.get_sandbox(&parent.id).await.unwrap().unwrap().status,
        SandboxStatus::Retiring
    );
    assert_eq!(
        peer.agent_log(&terminal.id, 0, 100).await.unwrap(),
        terminal_history
    );
    client.database(&name).drop().await.unwrap();
}

async fn assert_refused(store: &MongoSandboxStore, retire: &RetireRequest<'_>) {
    assert_eq!(
        store
            .seal_retirement_with_wake(retire, |_, _| panic!("refused seal issued a wake"))
            .await,
        Err(SandboxStoreError::Corrupt(
            "original home obligations are not fully covered".into()
        ))
    );
}

async fn agent_row(store: &MongoSandboxStore, id: &AgentId) -> Document {
    store
        .agents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap()
}
