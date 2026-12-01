use super::*;
use crate::agent_lifecycle::repository_preflight::RepositoryReadiness;
use layer1_public::rest::AgentLifecycleRepository;
use layer2_core::{
    profiles::authoring::AuthoringSourceError,
    sandbox::{SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError},
    ServiceId,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[path = "agent_lifecycle_managed_repository_tests.rs"]
pub(super) mod managed;

struct Probe {
    result: Result<String, AuthoringSourceError>,
    reads: AtomicUsize,
}

#[async_trait]
impl RepositoryReadiness for Probe {
    async fn resolve_for_runtime(
        &self,
        owner: &SubjectId,
        repository: &AgentLifecycleRepository,
    ) -> Result<String, AuthoringSourceError> {
        assert_eq!(owner.as_str(), "owner");
        assert_eq!(repository.url, "https://github.com/example/project");
        assert_eq!(repository.reference.as_deref(), Some("proof/fixed"));
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.result.clone()
    }
}

#[derive(Clone)]
pub(super) struct Connections(pub(super) Arc<AtomicBool>);

#[async_trait]
impl SandboxCredentialPrerequisite for Connections {
    async fn check(&self, _: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        Ok(())
    }

    async fn check_services(
        &self,
        owner: &SubjectId,
        services: &[ServiceId],
    ) -> Result<(), SandboxCredentialPrerequisiteError> {
        assert_eq!(owner.as_str(), "owner");
        let github = ServiceId::new("api-github");
        if !services.contains(&github) || self.0.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(SandboxCredentialPrerequisiteError::ConnectionsRequired {
                services: vec![github],
            })
        }
    }
}

pub(super) async fn read_operation_when(
    operations: &MongoAgentLifecycleStore,
    id: &str,
    ready: impl Fn(&crate::store::LifecycleRecord) -> bool,
) -> crate::store::LifecycleRecord {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let record = operations
                .read_for_owner(&SubjectId::new("owner"), id)
                .await
                .unwrap()
                .unwrap();
            if ready(&record) {
                break record;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn missing_github_does_not_block_another_creation_for_the_same_owner() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "repository_wait_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let operations = Arc::new(MongoAgentLifecycleStore::open(&database).await.unwrap());
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(&client, database.name())
            .await
            .unwrap(),
    );
    let store = Arc::new(layer2_core::sandbox::store::InMemorySandboxStore::default());
    let service = fixture::facade_with_limit(
        store,
        profiles,
        operations.clone(),
        1,
        Connections(Arc::new(AtomicBool::new(false))),
    )
    .with_task_experience(fixture::task_policy());
    service.resume_pending();
    let mut owner = fixture::context("owner");
    owner.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let repository = request(json!({
        "name": "Repository task", "initial_message": "Inspect the synthetic source.",
        "repository": {"url":"https://github.com/example/project"},
    }));
    let first = service
        .create(
            &owner.caller,
            Some(&owner),
            None,
            repository,
            "repository-key",
        )
        .await
        .unwrap();
    let waiting = read_operation_when(&operations, &first.id, |row| {
        row.status == "waiting_for_connection"
    })
    .await;
    assert!(waiting.sandbox_id.is_none() && waiting.agent_id.is_none());
    let connection = waiting.connection.unwrap();
    assert_eq!(connection.services, [crate::trigger::GITHUB_SERVICE]);
    assert_eq!(connection.target["type"], "sandbox_profile");
    assert_eq!(
        service
            .sandbox
            .capacity(&owner.caller)
            .await
            .unwrap()
            .available,
        1
    );

    let mut other_client = owner.clone();
    other_client.credential.credential_id = "independent-credential".into();
    let independent = request(json!({
        "name": "Independent task", "initial_message": "Write a short outline.",
    }));
    let second = service
        .create(
            &other_client.caller,
            Some(&other_client),
            None,
            independent,
            "independent-key",
        )
        .await
        .unwrap();
    assert_ne!(first.id, second.id);
    let allocated =
        read_operation_when(&operations, &second.id, |row| row.sandbox_id.is_some()).await;
    assert!(allocated.connection.is_none());
    let original = operations
        .read_for_owner(&owner.caller.subject, &first.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(original.status, "waiting_for_connection");
    assert_eq!(original.attempts, waiting.attempts);
    assert!(original.sandbox_id.is_none());
    service
        .drain_handle()
        .drain(Duration::from_secs(5))
        .await
        .unwrap();
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
async fn repository_preflight_waits_for_repair_before_refusing_and_pins_connected_success() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let mut owner = fixture::context("owner");
    owner.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let request = request(json!({
        "name": "Repository draft", "initial_message": "Inspect the synthetic source.",
        "repository": {"url":"https://github.com/example/project", "ref":"proof/fixed"},
    }));
    let commit = "a".repeat(40);
    for (key, result, expected) in [
        (
            "refused",
            Err(AuthoringSourceError::ReferenceNotFound),
            Some("failed"),
        ),
        (
            "unavailable",
            Err(AuthoringSourceError::Unavailable("fixture timeout".into())),
            Some("queued"),
        ),
        ("allowed", Ok(commit.clone()), None),
    ] {
        // Keep a queued retry with an unavailable probe isolated from the next probe.
        let database = client.database(&format!(
            "repository_preflight_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let operations = Arc::new(MongoAgentLifecycleStore::open(&database).await.unwrap());
        let profiles = Arc::new(
            crate::store::MongoProfileStore::open(&client, database.name())
                .await
                .unwrap(),
        );
        let probe = Arc::new(Probe {
            result,
            reads: AtomicUsize::new(0),
        });
        let connection = Connections(Arc::new(AtomicBool::new(false)));
        let service = fixture::facade_with_limit(
            Arc::new(InMemorySandboxStore::default()),
            profiles,
            operations.clone(),
            4,
            connection.clone(),
        )
        .with_task_experience(fixture::task_policy())
        .with_repository_preflight(probe.clone());
        service.resume_pending();
        let receipt = service
            .create(&owner.caller, Some(&owner), None, request.clone(), key)
            .await
            .unwrap();

        let waiting = read_operation_when(&operations, &receipt.id, |record| {
            record.status == "waiting_for_connection"
        })
        .await;
        assert!(waiting.sandbox_id.is_none() && waiting.agent_id.is_none());
        assert!(waiting.repository_commit.is_none());
        let requirement = serde_json::to_value(waiting.connection.unwrap()).unwrap();
        assert_eq!(requirement["services"], json!(["api-github"]));
        assert_eq!(requirement["target"]["type"], "sandbox_profile");
        assert_eq!(probe.reads.load(Ordering::SeqCst), 0);
        assert_eq!(
            service.sandbox.capacity(&owner.caller).await.unwrap().live,
            0
        );

        connection.0.store(true, Ordering::SeqCst);
        fixture::release_connection_wait(&database, &receipt.id).await;
        let replay = service
            .create(&owner.caller, Some(&owner), None, request.clone(), key)
            .await
            .unwrap();
        assert_eq!(replay.id, receipt.id);
        let after = read_operation_when(&operations, &receipt.id, |record| {
            probe.reads.load(Ordering::SeqCst) == 1
                && expected.map_or_else(
                    || record.sandbox_id.is_some(),
                    |status| record.status == status && record.connection.is_none(),
                )
        })
        .await;
        match key {
            "refused" => {
                assert!(after.error.unwrap().contains("repository_ref_not_found"));
                assert!(after.sandbox_id.is_none());
            }
            "allowed" => {
                assert_eq!(after.repository_commit.as_deref(), Some(commit.as_str()));
                assert_eq!(
                    after.input.request.repository.unwrap().reference.as_deref(),
                    Some("proof/fixed")
                );
                assert!(after.sandbox_id.is_some());
            }
            _ => assert!(after.error.is_none() && after.repository_commit.is_none()),
        }
        let live = service.sandbox.capacity(&owner.caller).await.unwrap().live;
        assert_eq!(live, if expected.is_none() { 1 } else { 0 });
        service
            .drain_handle()
            .drain(Duration::from_secs(5))
            .await
            .unwrap();
        database.drop().await.unwrap();
    }
}

pub(super) async fn url_only_private_repository_uses_default_connection_and_repairs_before_allocation(
) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "repository_choice_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let operations = Arc::new(MongoAgentLifecycleStore::open(&database).await.unwrap());
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(&client, database.name())
            .await
            .unwrap(),
    );
    let store = Arc::new(InMemorySandboxStore::default());
    let image = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
    let provider = crate::trigger::GithubRepositoryFixture::start().await;
    provider.set_default_private_read(false);
    let probe = Arc::new(managed::PublicProbe(AtomicUsize::new(0)));
    let service = fixture::facade_with_limit(
        store,
        profiles.clone(),
        operations.clone(),
        4,
        layer2_core::sandbox::FixedSandboxCredentialPrerequisite::Ready,
    )
    .with_task_experience(fixture::task_policy())
    .with_released_runtime(Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
        image.clone(),
        None,
    )))
    .with_managed_repository_preflight(true)
    .with_public_repository_images([image.clone()].into_iter().collect(), true)
    .with_public_repository_probe(probe.clone());
    assert!(service
        .managed_repository_runtime_images
        .set((image.clone(), vec![image]))
        .is_ok());
    assert!(service
        .managed_repository_broker
        .set(provider.broker())
        .is_ok());
    service.resume_pending();
    let mut owner = fixture::context("owner");
    owner.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
    let input = request(json!({
        "name":"Private source", "initial_message":"Read the source",
        "repository":{"url":"https://github.com/example/private-project"}
    }));
    let first = service
        .create(
            &owner.caller,
            Some(&owner),
            None,
            input.clone(),
            "private-repair",
        )
        .await
        .unwrap();
    let held = read_operation_when(&operations, &first.id, |row| {
        row.status == "waiting_for_connection"
    })
    .await;
    assert_eq!(held.input.behavior, LifecycleBehavior::RepositoryChoice);
    assert!(
        held.sandbox_id.is_none()
            && held.public_repository.is_none()
            && held.repository_access_pin.is_none()
    );
    let connection = held.connection.unwrap();
    assert_eq!(
        connection.repository_access,
        Some(layer1_public::rest::RepositoryAccessRefusal::InsufficientScope)
    );
    let repair = connection.repository_scope_repair.unwrap();
    assert_eq!(repair.connection_id, "selected");
    assert_eq!(repair.required_scope, "repo");
    assert_eq!(
        service.sandbox.capacity(&owner.caller).await.unwrap().live,
        0
    );

    provider.set_default_private_read(true);
    fixture::release_connection_wait(&database, &first.id).await;
    let replay = service
        .create(
            &owner.caller,
            Some(&owner),
            None,
            input.clone(),
            "private-repair",
        )
        .await
        .unwrap();
    assert_eq!(replay.id, first.id);
    let direct = service
        .create(&owner.caller, Some(&owner), None, input, "private-ready")
        .await
        .unwrap();
    for receipt in [replay, direct] {
        let allocated =
            read_operation_when(&operations, &receipt.id, |row| row.sandbox_id.is_some()).await;
        assert!(allocated.public_repository.is_none());
        let pin = allocated.repository_access_pin.unwrap();
        assert_eq!(pin.connection.selection.connection_id, "selected");
        assert_eq!(
            pin.connection.requirement,
            layer2_core::sandbox::RepositoryCredentialRequirement::PrivateRepositoryRead
        );
        assert_eq!(pin.commit, "a".repeat(40));
        let sandbox = service
            .sandbox
            .read(&owner.caller, &SandboxId(allocated.sandbox_id.unwrap()))
            .await
            .unwrap();
        let reference = &sandbox.profile.content.workspace_profiles[0];
        let revision = layer2_core::profiles::WorkspaceProfileStore::workspace_profile_revision(
            &*profiles,
            &reference.id,
            reference.revision,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            revision.content.location,
            layer2_core::profiles::WorkspaceLocation::RepositorySnapshot {
                url: "https://github.com/example/private-project".into(),
                reference: Some("a".repeat(40)),
                connection_id: Some("selected".into()),
            }
        );
    }
    assert_eq!(
        service.sandbox.capacity(&owner.caller).await.unwrap().live,
        2
    );
    assert_eq!(probe.0.load(Ordering::SeqCst), 3);
    service
        .drain_handle()
        .drain(Duration::from_secs(5))
        .await
        .unwrap();
    database.drop().await.unwrap();
}
