use super::{create_sandbox_with_fence, sandbox_name};
use crate::agent_lifecycle::validation::{sandbox_error, validate_request};
use crate::agent_lifecycle::*;
use layer2_core::profiles::InMemoryProfileStore;
use layer2_core::profiles::PublicValueTestScanner;
use layer2_core::sandbox::store::{InMemorySandboxStore, SandboxEventStore, SandboxStore};
use layer2_core::sandbox::{
    CreateSandbox, FixedSandboxCredentialPrerequisite, SandboxLimits, SandboxOrigin, SandboxPolicy,
};

async fn admission(
    profiles: &PrivateProfileCreationService,
    caller: &Caller,
    title: &str,
    operation_id: &str,
) -> CreateSandbox {
    // The minimal portal request supplies only the visible Agent title. Reload
    // the serialized request as a reclaimed lifecycle worker would do.
    let request: AgentLifecycleCreateRequest =
        serde_json::from_value(json!({"name": title})).unwrap();
    validate_request(&request).unwrap();
    let request = serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
    let (_, _, profile) = profiles::create_profiles(
        profiles,
        caller,
        &request,
        None,
        operation_id,
        layer3_adapter::SandboxCapacity::default(),
        SandboxLimits {
            max_workspaces: 16,
            max_agents_per_workspace: 16,
        },
        LifecycleBehavior::PromptRepository,
        Default::default(),
        "",
    )
    .await
    .unwrap();
    CreateSandbox {
        profile,
        name: Some(sandbox_name(&request.name, operation_id)),
        confirmed_digest: None,
        origin: SandboxOrigin::Lifecycle {
            operation_id: operation_id.into(),
        },
    }
}

fn profiles(store: Arc<dyn BotProfileStore>) -> Arc<PrivateProfileCreationService> {
    PrivateProfileCreationService::new(
        store,
        ProfileCapacityBounds {
            min_cpu_millis: 100,
            max_cpu_millis: 8000,
            min_memory_mib: 128,
            max_memory_mib: 16384,
        },
        Arc::new(PublicValueTestScanner([])),
    )
}

fn owner() -> Caller {
    Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]),
    )
}

fn lease(operation_id: &str) -> LifecycleLease {
    LifecycleLease {
        id: operation_id.to_owned(),
        token: "fixture-claim".into(),
    }
}

#[tokio::test]
async fn full_sandbox_quota_is_a_typed_terminal_failure_without_another_admission() {
    let profile_store = Arc::new(InMemoryProfileStore::default());
    let profiles = profiles(profile_store.clone());
    let store = Arc::new(InMemorySandboxStore::default());
    let caller = owner();
    let service = SandboxService::new(
        store.clone(),
        profile_store,
        SandboxPolicy {
            max_sandboxes_per_owner: 1,
            ..SandboxPolicy::default()
        },
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let first = admission(&profiles, &caller, "First", "quota-first").await;
    let original = service.create_for_lifecycle(&caller, first).await.unwrap();
    let second = admission(&profiles, &caller, "Second", "quota-second").await;
    let error = create_sandbox(
        &service,
        &caller,
        second.profile,
        "Second",
        &lease("quota-second"),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        SandboxServiceError::SandboxLimitReached {
            limit: 1,
            live: 1,
            usage: Default::default()
        }
    );
    // Only Unavailable is automatically retried by the lifecycle worker.
    assert!(matches!(
        sandbox_error(error),
        AgentLifecycleProvisioningError::SandboxLimitReached {
            limit: 1,
            live: 1,
            ..
        }
    ));
    assert_eq!(
        store
            .list_sandboxes(&caller.subject, &Default::default())
            .await
            .unwrap()
            .items,
        vec![original]
    );
}

#[tokio::test]
async fn repeated_minimal_agent_creation_has_distinct_sandboxes_and_replays_after_restart() {
    let profile_store = Arc::new(InMemoryProfileStore::default());
    let profiles = profiles(profile_store.clone());
    let store = Arc::new(InMemorySandboxStore::default());
    let caller = owner();
    let service = SandboxService::new(
        store.clone(),
        profile_store.clone(),
        SandboxPolicy::default(),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let first_operation = "00000000000040008000000000000001";
    let second_operation = "00000100000040008000000000000002";
    let first_request = admission(&profiles, &caller, "New agent", first_operation).await;
    let second_request = admission(&profiles, &caller, "New agent", second_operation).await;
    let mut legacy = first_request.clone();
    legacy.name = Some("New agent sandbox".into());
    legacy.origin = SandboxOrigin::Lifecycle {
        operation_id: "legacy-operation".into(),
    };
    service.create_for_lifecycle(&caller, legacy).await.unwrap();

    let first_lease = lease(first_operation);
    let second_lease = lease(second_operation);
    let (first, second, duplicate) = tokio::join!(
        create_sandbox(
            &service,
            &caller,
            first_request.profile.clone(),
            "New agent",
            &first_lease
        ),
        create_sandbox(
            &service,
            &caller,
            second_request.profile,
            "New agent",
            &second_lease
        ),
        create_sandbox(
            &service,
            &caller,
            first_request.profile,
            "New agent",
            &first_lease
        ),
    );
    let (first, second) = (first.unwrap(), second.unwrap());
    assert_ne!(first.id, second.id);
    assert_eq!(first.name, "New agent sandbox 000000");
    assert_eq!(second.name, "New agent sandbox 000001");
    assert_eq!(first, duplicate.unwrap());

    // No available quota or credentials are required to recover a committed
    // admission whose response or child-ID persistence was lost.
    let restarted = SandboxService::new(
        store.clone(),
        profile_store,
        SandboxPolicy {
            max_sandboxes_per_owner: 0,
            ..SandboxPolicy::default()
        },
        Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired),
    );
    for (operation_id, original) in [(first_operation, first), (second_operation, second)] {
        let replay = admission(&profiles, &caller, "New agent", operation_id).await;
        assert_eq!(
            create_sandbox(
                &restarted,
                &caller,
                replay.profile,
                "New agent",
                &lease(operation_id)
            )
            .await
            .unwrap(),
            original
        );
        assert_eq!(
            store
                .sandbox_events(&original.id, 0, 20)
                .await
                .unwrap()
                .len(),
            1
        );
    }
    assert_eq!(
        store
            .list_sandboxes(&caller.subject, &Default::default())
            .await
            .unwrap()
            .items
            .len(),
        3
    );
}

#[tokio::test]
async fn lifecycle_sandbox_names_preserve_full_operation_identity_with_maximum_utf8_titles() {
    let profile_store = Arc::new(InMemoryProfileStore::default());
    let profiles = profiles(profile_store.clone());
    let service = SandboxService::new(
        Arc::new(InMemorySandboxStore::default()),
        profile_store,
        SandboxPolicy::default(),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let caller = owner();
    for (title, prefix, operation_id) in [
        (
            "a".repeat(64),
            "a".repeat(49),
            "00000000000040008000000000000011",
        ),
        (
            "测".repeat(64),
            "测".repeat(16),
            "00000000000040008000000000000012",
        ),
        (
            "🦀".repeat(64),
            "🦀".repeat(12),
            "00000000000040008000000000000013",
        ),
        (
            format!("a{}", "🦀".repeat(63)),
            format!("a{}", "🦀".repeat(12)),
            "00000000000040008000000000000014",
        ),
    ] {
        let request = admission(&profiles, &caller, &title, operation_id).await;
        let legacy = super::legacy_sandbox_name(&title);
        assert!(legacy.len() <= 64);
        assert!(title.starts_with(legacy.strip_suffix(" sandbox").unwrap()));
        let sandbox = create_sandbox(
            &service,
            &caller,
            request.profile,
            &title,
            &lease(operation_id),
        )
        .await
        .unwrap();
        assert!(sandbox.name.len() <= 64);
        assert_eq!(sandbox.name, format!("{prefix} sandbox 000000"));
        assert_eq!(sandbox.origin, request.origin);
    }
}

#[tokio::test]
async fn lifecycle_name_rollout_recovers_exact_legacy_admission_without_accepting_changed_requests()
{
    assert_lost_response_replay("New agent sandbox").await;
}

#[tokio::test]
async fn takeover_recovers_a_short_name_after_the_writer_lost_the_response() {
    assert_lost_response_replay("New agent sandbox 12ab34").await;
}

#[tokio::test]
async fn takeover_recovers_a_full_name_after_the_writer_lost_the_response() {
    assert_lost_response_replay("New agent sandbox 12ab3400000040008000000000000021").await;
}

async fn assert_lost_response_replay(name: &str) {
    use layer2_core::sandbox::{
        InitialServiceConnection, RepositoryCredentialRequirement, ServiceConnectionSelection,
    };
    let profile_store = Arc::new(InMemoryProfileStore::default());
    let profiles = profiles(profile_store.clone());
    let store = Arc::new(InMemorySandboxStore::default());
    let caller = owner();
    let service = SandboxService::new(
        store.clone(),
        profile_store.clone(),
        SandboxPolicy::default(),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let operation_id = "12ab3400000040008000000000000021";
    let mut old_request = admission(&profiles, &caller, "New agent", operation_id).await;
    old_request.name = Some(name.into());
    let original = service
        .create_for_lifecycle_with_lease(&caller, old_request.clone(), "previous-claim", None)
        .await
        .unwrap();
    let restarted = SandboxService::new(
        store.clone(),
        profile_store,
        SandboxPolicy {
            max_sandboxes_per_owner: 0,
            ..SandboxPolicy::default()
        },
        Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired),
    );
    assert_eq!(
        create_sandbox(
            &restarted,
            &caller,
            old_request.profile.clone(),
            "New agent",
            &lease(operation_id)
        )
        .await
        .unwrap(),
        original
    );
    assert_eq!(
        store
            .sandbox_events(&original.id, 0, 20)
            .await
            .unwrap()
            .len(),
        1
    );
    let connection = InitialServiceConnection {
        selection: ServiceConnectionSelection {
            service: layer2_core::ServiceId::new("api-github"),
            connection_id: "changed-connection".into(),
        },
        requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
        repository: "example/project".into(),
    };
    assert!(matches!(
        create_sandbox_with_fence(
            &restarted,
            &caller,
            old_request.profile.clone(),
            "New agent",
            &lease(operation_id),
            None,
            Some(connection),
        )
        .await,
        Err(SandboxServiceError::SandboxOriginConflict)
    ));
    let mut changed_profile = old_request.profile.clone();
    changed_profile.revision += 1;
    for (profile, title) in [
        (changed_profile, "New agent"),
        (old_request.profile, "Different title"),
    ] {
        assert!(matches!(
            create_sandbox(&restarted, &caller, profile, title, &lease(operation_id)).await,
            Err(SandboxServiceError::SandboxOriginConflict)
        ));
    }
    assert_eq!(
        store
            .list_sandboxes(&caller.subject, &Default::default())
            .await
            .unwrap()
            .items,
        vec![original]
    );
}

#[tokio::test]
async fn lifecycle_name_rollout_preserves_name_conflict_from_another_operation() {
    let profile_store = Arc::new(InMemoryProfileStore::default());
    let profiles = profiles(profile_store.clone());
    let store = Arc::new(InMemorySandboxStore::default());
    let service = SandboxService::new(
        store.clone(),
        profile_store,
        SandboxPolicy::default(),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let caller = owner();
    let operation_id = "00000000000040008000000000000031";
    let other_id = "00000000000040008000000000000032";
    let first = admission(&profiles, &caller, "New agent", other_id).await;
    let original = create_sandbox(
        &service,
        &caller,
        first.profile,
        "New agent",
        &lease(other_id),
    )
    .await
    .unwrap();
    assert_eq!(original.name, "New agent sandbox 000000");
    let profile = admission(&profiles, &caller, "New agent", operation_id)
        .await
        .profile;
    assert!(matches!(
        create_sandbox(
            &service,
            &caller,
            profile,
            "New agent",
            &lease(operation_id)
        )
        .await,
        Err(SandboxServiceError::NameConflict)
    ));
    assert_eq!(
        store
            .list_sandboxes(&caller.subject, &Default::default())
            .await
            .unwrap()
            .items,
        vec![original]
    );
}

async fn create_sandbox(
    service: &layer2_core::sandbox::SandboxService,
    caller: &layer2_core::Caller,
    profile: layer2_core::profiles::SandboxProfileRef,
    agent_name: &str,
    lease: &LifecycleLease,
) -> Result<layer2_core::sandbox::Sandbox, SandboxServiceError> {
    create_sandbox_with_fence(service, caller, profile, agent_name, lease, None, None).await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable local replica set"]
async fn stale_claim_cannot_admit_an_alternate_name_and_takeover_recovers_the_committed_child() {
    use layer2_core::sandbox::{SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError};
    use mongodb::bson::{doc, DateTime, Document};
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Count fresh attempts, including any second write rejected by the same fence.
    #[derive(Default)]
    struct Attempts(AtomicUsize);
    #[async_trait::async_trait]
    impl SandboxCredentialPrerequisite for Attempts {
        async fn check(&self, _: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    assert!(uri.starts_with("mongodb://127.0.0.1:") || uri.starts_with("mongodb://localhost:"));
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("cma_name_{}", uuid::Uuid::new_v4().simple()));
    let operations = MongoAgentLifecycleStore::open(&db).await.unwrap();
    let store = Arc::new(
        crate::store::MongoSandboxStore::open(&client, db.name())
            .await
            .unwrap(),
    );
    store.install_sandbox_admission_routing_fixture().unwrap();
    let profile_store = Arc::new(
        crate::store::MongoProfileStore::open(&client, db.name())
            .await
            .unwrap(),
    );
    let profiles = profiles(profile_store.clone());
    let attempts = Arc::new(Attempts::default());
    let service = SandboxService::new(
        store.clone(),
        profile_store,
        SandboxPolicy::default(),
        attempts.clone(),
    );
    let caller = owner();
    let input: LifecycleInput =
        serde_json::from_value(json!({"request":{"name":"New agent"}})).unwrap();
    let CreateResult::Created(id) = operations
        .create(&caller.subject, "name-replay", input)
        .await
        .unwrap()
    else {
        panic!("expected a fresh operation");
    };
    let mut request = admission(&profiles, &caller, "New agent", &id).await;
    let rows = db.collection::<Document>("agent_lifecycle_operations");
    let expire = || {
        rows.update_one(
            doc! {"_id": &id},
            doc! {"$set": {"lease_expires_at": DateTime::from_millis(0)}},
        )
    };
    let stale = operations
        .claim(&id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    expire().await.unwrap();
    assert_eq!(
        create_sandbox(
            &service,
            &caller,
            request.profile.clone(),
            "New agent",
            &stale
        )
        .await,
        Err(SandboxServiceError::SandboxOriginConflict)
    );
    assert_eq!(attempts.0.load(Ordering::SeqCst), 1);
    assert!(store
        .list_sandboxes(&caller.subject, &Default::default())
        .await
        .unwrap()
        .items
        .is_empty());

    // Simulate a short-name writer that committed, then died before mark_sandbox.
    let writer = operations
        .claim(&id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    request.name = Some(format!("New agent sandbox {}", &id[..6]));
    let original = service
        .create_for_lifecycle_with_lease(&caller, request.clone(), &writer.token, None)
        .await
        .unwrap();
    expire().await.unwrap();
    let takeover = operations
        .claim_for_member(&id, "reader", false)
        .await
        .unwrap()
        .unwrap();
    assert!(takeover.sandbox_id.is_none());
    let reader = takeover.lease().unwrap();
    assert_ne!(reader.token, writer.token);
    let recovered = create_sandbox(&service, &caller, request.profile, "New agent", &reader)
        .await
        .unwrap();
    assert_eq!(recovered.id, original.id);
    assert_eq!(recovered.name, original.name);
    operations
        .mark_sandbox(&reader, recovered.id.as_str())
        .await
        .unwrap();
    assert_eq!(
        operations
            .read_for_owner(&caller.subject, &id)
            .await
            .unwrap()
            .unwrap()
            .sandbox_id
            .as_deref(),
        Some(original.id.as_str())
    );
    assert_eq!(attempts.0.load(Ordering::SeqCst), 2);
    assert_eq!(
        store
            .sandbox_events(&original.id, 0, 20)
            .await
            .unwrap()
            .len(),
        1
    );
    db.drop().await.unwrap();
}
