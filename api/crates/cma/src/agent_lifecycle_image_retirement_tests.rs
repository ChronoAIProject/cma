use super::*;
use layer1_public::rest::AgentLifecycleImageReference;
use layer2_core::sandbox::store::InMemorySandboxStore;
use layer2_core::sandbox::{FixedSandboxCredentialPrerequisite, SandboxPolicy};

struct PublishedImage(String);

#[async_trait]
impl ImageResolver for PublishedImage {
    async fn resolve(
        &self,
        _: Option<&str>,
        _: &AgentLifecycleImageReference,
    ) -> Result<String, AgentLifecycleProvisioningError> {
        Ok(self.0.clone())
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mixed_replicas_preserve_an_admitted_agent_image_pin() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "cma_image_retirement_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(&client, db.name())
            .await
            .unwrap(),
    );
    let sandboxes = Arc::new(InMemorySandboxStore::default());
    let reference = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let build = |resolver: Arc<dyn ImageResolver>| {
        fixture::facade_with_resolver(
            sandboxes.clone(),
            profiles.clone(),
            operations.clone(),
            SandboxPolicy::default().max_sandboxes_per_owner,
            FixedSandboxCredentialPrerequisite::SetupRequired,
            resolver,
        )
    };
    let legacy = build(Arc::new(PublishedImage(reference.clone())));
    let retired = build(Arc::new(RetiredImageResolver));
    // Keep admission independent of the background worker while checking the
    // two replica facades against a shared, real operation store.
    let permits = crate::store::DISCOVERY_BATCH as u32;
    let _legacy_workers = legacy.worker_slots.acquire_many(permits).await.unwrap();
    let _retired_workers = retired.worker_slots.acquire_many(permits).await.unwrap();
    let mut context = fixture::context("owner");
    context.caller.authorization =
        Authorization::new([Capability::CreateSandbox, Capability::UseOwnSandboxes]);
    let caller = &context.caller;
    let request: AgentLifecycleCreateRequest = serde_json::from_value(json!({
        "name": "Image fixture",
        "image": {"id":"fixture-image","version":"fixture-version"}
    }))
    .unwrap();
    let first = legacy
        .create(caller, Some(&context), None, request.clone(), "existing")
        .await
        .unwrap();
    let replayed = retired
        .create(caller, Some(&context), None, request.clone(), "existing")
        .await
        .unwrap();
    assert_eq!(replayed.id, first.id);
    let persisted = operations
        .replay(&caller.subject, "existing", &request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted.input.resolved_image, Some(reference));

    let fresh = retired.create(caller, Some(&context), None, request.clone(), "fresh");
    assert!(matches!(
        fresh.await,
        Err(AgentLifecycleProvisioningError::ImageSelectionUnsupported)
    ));
    assert!(operations
        .replay(&caller.subject, "fresh", &request)
        .await
        .unwrap()
        .is_none());
    db.drop().await.unwrap();
}

pub(super) async fn retained_public_pin_requires_current_allocation_policy() {
    use super::repository_preflight::{managed::PublicProbe, read_operation_when, Connections};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("public_policy_{}", uuid::Uuid::new_v4().simple()));
    let operations = Arc::new(MongoAgentLifecycleStore::open(&database).await.unwrap());
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(&client, database.name())
            .await
            .unwrap(),
    );
    let store = Arc::new(InMemorySandboxStore::default());
    let image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let probe = Arc::new(PublicProbe(AtomicUsize::new(0)));
    let facade = |qualified, managed, writer| {
        fixture::facade_with_limit(
            store.clone(),
            profiles.clone(),
            operations.clone(),
            4,
            Connections(Arc::new(AtomicBool::new(false))),
        )
        .with_task_experience(fixture::task_policy())
        .with_released_runtime(Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
            image.clone(),
            None,
        )))
        .with_managed_repository_preflight(managed)
        .with_public_repository_images(
            if qualified {
                [image.clone()].into_iter().collect()
            } else {
                Default::default()
            },
            writer,
        )
        .with_public_repository_probe(probe.clone())
    };
    let admitted = facade(true, true, true);
    let _slots = admitted
        .worker_slots
        .clone()
        .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
        .await
        .unwrap();
    let mut owner = fixture::context("owner");
    owner.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let receipt = admitted
        .create(
            &owner.caller,
            Some(&owner),
            None,
            request(json!({"name":"Public source", "repository":{"url":"https://github.com/example/project"}})),
            "public-policy",
        )
        .await
        .unwrap();
    let record = operations.claim(&receipt.id).await.unwrap().unwrap();
    let pending = || {
        let mut input = super::work(&record, false);
        input.runtime_image = record.input.resolved_image.clone();
        input
    };
    let mut original = pending();
    admitted
        .preflight_repository(&owner.caller, &mut original, None, None)
        .await
        .unwrap();
    let pin = read_operation_when(&operations, &receipt.id, |row| {
        row.public_repository.is_some()
    })
    .await
    .public_repository
    .unwrap();
    assert_eq!(probe.0.load(Ordering::SeqCst), 1);

    for (qualified, managed, writer) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        let restarted = facade(qualified, managed, writer);
        let mut replay = pending();
        assert!(matches!(
            restarted
                .preflight_repository(&owner.caller, &mut replay, None, Some(&pin))
                .await,
            Err(AgentLifecycleProvisioningError::RepositoryAccessRequired { .. })
        ));
        assert!(replay.existing_sandbox_id.is_none());
        let capacity = restarted.sandbox.capacity(&owner.caller).await.unwrap();
        assert_eq!(capacity.live, 0);
    }
    assert_eq!(probe.0.load(Ordering::SeqCst), 1);

    let (_, _, profile) = profiles::create_profiles(
        admitted.profiles.as_ref(),
        &owner.caller,
        &original.request,
        original.runtime_image.clone(),
        &original.key,
        original.capacity,
        original.limits,
        original.behavior,
        original.sandbox_availability,
        &original.lease.id,
    )
    .await
    .unwrap();
    let sandbox = admission::create_sandbox_with_fence(
        admitted.sandbox.as_ref(),
        &owner.caller,
        profile,
        &original.request.name,
        &original.lease,
        None,
        None,
    )
    .await
    .unwrap();
    let restarted = facade(false, false, false);
    let mut replay = pending();
    restarted
        .preflight_repository(&owner.caller, &mut replay, None, Some(&pin))
        .await
        .unwrap();
    assert_eq!(
        replay.existing_sandbox_id.as_deref(),
        Some(sandbox.id.as_str())
    );
    let reconciled =
        read_operation_when(&operations, &receipt.id, |row| row.sandbox_id.is_some()).await;
    assert_eq!(reconciled.sandbox_id.as_deref(), Some(sandbox.id.as_str()));
    assert_eq!(reconciled.public_repository, Some(pin));
    let capacity = restarted.sandbox.capacity(&owner.caller).await.unwrap();
    assert_eq!(capacity.live, 1);
    assert_eq!(probe.0.load(Ordering::SeqCst), 1);
    database.drop().await.unwrap();
}

pub(super) async fn public_repository_lost_before_allocation_preserves_pin_and_waits() {
    use super::repository_preflight::{managed::PublicProbe, read_operation_when, Connections};
    use mongodb::bson::{doc, Document};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("public_recheck_{}", uuid::Uuid::new_v4().simple()));
    let operations = Arc::new(MongoAgentLifecycleStore::open(&database).await.unwrap());
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(&client, database.name())
            .await
            .unwrap(),
    );
    let store = Arc::new(InMemorySandboxStore::default());
    let image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let probe = Arc::new(PublicProbe(AtomicUsize::new(0)));
    let service = fixture::facade_with_limit(
        store,
        profiles,
        operations.clone(),
        4,
        Connections(Arc::new(AtomicBool::new(false))),
    )
    .with_task_experience(fixture::task_policy())
    .with_released_runtime(Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
        image.clone(),
        None,
    )))
    .with_managed_repository_preflight(true)
    .with_public_repository_images([image].into_iter().collect(), true)
    .with_public_repository_probe(probe.clone());
    let mut owner = fixture::context("owner");
    owner.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let slots = service
        .worker_slots
        .clone()
        .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
        .await
        .unwrap();
    let input = request(
        json!({"name":"Public source", "initial_message":"Read local source", "repository":{"url":"https://github.com/example/unavailable"}}),
    );
    let receipt = service
        .create(
            &owner.caller,
            Some(&owner),
            None,
            input.clone(),
            "public-recheck",
        )
        .await
        .unwrap();
    let pinned = crate::store::PublicRepositoryPin {
        url: "https://github.com/example/unavailable".into(),
        commit: "a".repeat(40),
    };
    database
        .collection::<Document>("agent_lifecycle_operations")
        .update_one(
            doc! {"_id": &receipt.id},
            doc! {"$set":{"public_repository":{"url": &pinned.url, "commit": &pinned.commit}}},
        )
        .await
        .unwrap();
    drop(slots);
    service.resume_pending();
    service
        .create(&owner.caller, Some(&owner), None, input, "public-recheck")
        .await
        .unwrap();
    let row = read_operation_when(&operations, &receipt.id, |row| {
        row.status == "waiting_for_connection"
    })
    .await;
    assert_eq!(row.public_repository, Some(pinned));
    assert!(row.sandbox_id.is_none());
    assert_eq!(
        service.sandbox.capacity(&owner.caller).await.unwrap().live,
        0
    );
    assert_eq!(probe.0.load(Ordering::SeqCst), 1);
    service
        .drain_handle()
        .drain(Duration::from_secs(5))
        .await
        .unwrap();
    database.drop().await.unwrap();
}
