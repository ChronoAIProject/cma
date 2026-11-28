use super::*;
use crate::store::RepositoryAccessPin;
use layer1_public::rest::{AgentLifecycleRepositoryRecovery, RepositoryAccessRefusal};
use layer2_core::sandbox::{
    store::InMemorySandboxStore, InitialServiceConnection, RepositoryCredentialRequirement,
    ServiceConnectionSelection,
};

struct RecoveryFixture {
    db: mongodb::Database,
    uri: String,
    operations: Arc<MongoAgentLifecycleStore>,
    owner: CallerContext,
}

impl RecoveryFixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
        let db = client.database(&format!(
            "repository_recovery_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let operations = Arc::new(MongoAgentLifecycleStore::open(&db).await.unwrap());
        let mut owner = fixture::context("owner");
        owner.caller.authorization =
            Authorization::new([Capability::UseOwnSandboxes, Capability::CreateSandbox]);
        Self {
            db,
            uri,
            operations,
            owner,
        }
    }

    async fn wait(&self, key: &str, reason: Option<RepositoryAccessRefusal>) -> String {
        let input = LifecycleInput {
            behavior: LifecycleBehavior::PromptRepository,
            managed_agent_instructions: None,
            setup_message: None,
            request: request(json!({
                "name": "Repository recovery",
                "initial_message": "Read the source",
                "repository":{"url":"https://github.com/example/project","ref":"main","operation":"public_repository_write"}
            })),
            resolved_image: None,
            capacity: None,
            sandbox_availability: Default::default(),
            capabilities: self.owner.caller.authorization.iter().collect(),
            actor: Some(self.owner.actor.clone()),
        };
        let CreateResult::Created(id) = self
            .operations
            .create(&self.owner.caller.subject, key, input)
            .await
            .unwrap()
        else {
            panic!("new waiting fixture");
        };
        self.rewait(&id, reason).await;
        id
    }

    async fn rewait(&self, id: &str, reason: Option<RepositoryAccessRefusal>) {
        let record = self.operations.claim(id).await.unwrap().unwrap();
        self.operations
            .wait_for_connection(
                &record.lease().unwrap(),
                vec![crate::trigger::GITHUB_SERVICE.into()],
                json!({"type":"sandbox_profile","profile":{"id":"owned-profile","revision":1}}),
                reason,
            )
            .await
            .unwrap();
    }

    async fn snapshot(&self, id: &str) -> crate::store::RepositoryWait {
        self.operations
            .repository_wait(&self.owner.caller.subject, id)
            .await
            .unwrap()
            .unwrap()
    }
}

fn pin(connection: &str) -> RepositoryAccessPin {
    RepositoryAccessPin {
        owner: "owner".into(),
        repository: "https://github.com/example/project".into(),
        commit: "a".repeat(40),
        runtime_image: "repository-fixture".into(),
        connection: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: ServiceId::new(crate::trigger::GITHUB_SERVICE),
                connection_id: connection.into(),
            },
            requirement: RepositoryCredentialRequirement::PublicRepositoryWrite,
            repository: "example/project".into(),
        },
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn repository_recovery_compare_and_swap_allows_one_selection_and_fences_repeated_waits() {
    let f = RecoveryFixture::new().await;
    let id = f
        .wait(
            "original-key",
            Some(RepositoryAccessRefusal::InsufficientScope),
        )
        .await;
    let second = MongoAgentLifecycleStore::open(
        &mongodb::Client::with_uri_str(&f.uri)
            .await
            .unwrap()
            .database(f.db.name()),
    )
    .await
    .unwrap();
    let owner = &f.owner.caller.subject;
    let stale = f.snapshot(&id).await;
    let old_token = stale.record.repository_wait_token().unwrap();
    f.operations.resume_connection(owner, &id).await.unwrap();
    assert!(second
        .resume_verified_repository(&stale, &pin("left"))
        .await
        .unwrap()
        .is_none());
    f.rewait(&id, Some(RepositoryAccessRefusal::InsufficientScope))
        .await;
    let left = f.snapshot(&id).await;
    let right = second.repository_wait(owner, &id).await.unwrap().unwrap();
    assert_ne!(left.record.repository_wait_token().unwrap(), old_token);
    assert!(second
        .resume_verified_repository(&stale, &pin("left"))
        .await
        .unwrap()
        .is_none());

    let barrier = tokio::sync::Barrier::new(2);
    let (a, b) = tokio::join!(
        async {
            barrier.wait().await;
            f.operations
                .resume_verified_repository(&left, &pin("left"))
                .await
                .unwrap()
        },
        async {
            barrier.wait().await;
            second
                .resume_verified_repository(&right, &pin("right"))
                .await
                .unwrap()
        }
    );
    assert_ne!(a.is_some(), b.is_some());
    let accepted = a.or(b).unwrap();
    let observed = second.read_for_owner(owner, &id).await.unwrap().unwrap();
    assert_eq!(
        observed.repository_access_pin,
        accepted.repository_access_pin
    );
    assert_eq!(
        observed.repository_commit.as_deref(),
        Some("a".repeat(40).as_str())
    );
    assert_eq!(observed.key, "original-key");
    assert_eq!(observed.fingerprint, stale.record.fingerprint);
    assert_eq!(
        serde_json::to_value(observed.input).unwrap(),
        serde_json::to_value(stale.record.input).unwrap()
    );
    assert_eq!(observed.status, "queued");
    assert!(observed.connection.is_none());
    assert!(observed.agent_id.is_none() && observed.sandbox_id.is_none());
    assert!(second
        .resume_verified_repository(&right, &pin("right"))
        .await
        .unwrap()
        .is_none());
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn repository_recovery_verifies_an_explicit_choice_and_observes_a_lost_ack() {
    let f = RecoveryFixture::new().await;
    let id = f.wait("original-operation", None).await;
    let provider = crate::trigger::GithubRepositoryFixture::start().await;
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(
        crate::store::MongoProfileStore::open(f.db.client(), f.db.name())
            .await
            .unwrap(),
    );
    let service = fixture::facade(store, profiles, f.operations.clone())
        .with_managed_repository_preflight(true);
    let _slots = service
        .worker_slots
        .clone()
        .acquire_many_owned(crate::store::DISCOVERY_BATCH as u32)
        .await
        .unwrap();
    assert!(service
        .managed_repository_runtime_images
        .set((
            "repository-fixture".into(),
            vec!["repository-fixture".into()]
        ))
        .is_ok());
    assert!(service
        .managed_repository_broker
        .set(provider.broker())
        .is_ok());
    let caller = &f.owner.caller;
    let original = f.snapshot(&id).await;
    let token = original.record.repository_wait_token().unwrap();
    let selection = |connection_id: &str| AgentLifecycleRepositoryRecovery {
        connection_id: connection_id.into(),
        wait_token: token.clone(),
    };
    assert!(service
        .read(caller, &id)
        .await
        .unwrap()
        .repository_wait_token
        .is_none());
    assert!(service
        .verify_repository_connection(caller, &f.owner, &id, selection("selected"))
        .await
        .is_err());
    assert!(service.repository_connection_recovery.set(true).is_ok());

    let foreign = fixture::context("foreign");
    assert!(matches!(
        service
            .verify_repository_connection(caller, &foreign, &id, selection("selected"))
            .await,
        Err(AgentLifecycleProvisioningError::Forbidden)
    ));
    assert!(service
        .verify_repository_connection(caller, &f.owner, &id, selection("sibling"))
        .await
        .is_err());
    assert_eq!(
        service
            .read(caller, &id)
            .await
            .unwrap()
            .repository_wait_token,
        Some(token.clone())
    );
    assert!(f.snapshot(&id).await.record.repository_access_pin.is_none());
    // Lose the first success response, then repeat exactly the same selection.
    service
        .verify_repository_connection(caller, &f.owner, &id, selection("selected"))
        .await
        .unwrap();
    let result = service
        .verify_repository_connection(caller, &f.owner, &id, selection("selected"))
        .await
        .unwrap();
    assert_eq!(result.id, id);
    assert_eq!(result.status, "queued");
    let observed = f.snapshot(&id).await.record;
    assert_eq!(observed.repository_access_pin.unwrap(), pin("selected"));
    assert_eq!(observed.attempts, original.record.attempts);
    assert!(observed
        .input
        .request
        .repository
        .unwrap()
        .connection_id
        .is_none());
    assert!(service
        .verify_repository_connection(caller, &f.owner, &id, selection("sibling"))
        .await
        .is_err());
    f.db.drop().await.unwrap();
}
