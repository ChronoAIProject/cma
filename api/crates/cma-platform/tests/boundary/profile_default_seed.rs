use std::sync::Mutex;

use cma_platform::platform::{
    DEFAULT_AGENT_PROFILE_ID, DEFAULT_PROFILE_REVISION, DEFAULT_SANDBOX_PROFILE_ID,
    DEFAULT_WORKSPACE_PROFILE_ID,
};
use cma_platform::profiles::{
    default_profiles::{
        default_profile_matches, DefaultProfileBackend, DefaultProfileBootstrap,
        DefaultProfileKind, DefaultProfileSpec, SYSTEM_OWNER,
    },
    AgentProfileRef, PermissionLevel, ProfileCapacityBounds, ProfileStoreError, ProfileVisibility,
    PublicValueTestScanner, ThinkingEffort, WorkspaceProfileRef,
};
use cma_types::{ServiceId, StoreError};
use mongodb::{
    bson::{doc, Bson, Document},
    Collection, Database,
};
use serde::de::DeserializeOwned;

const BASELINE_SERVICES: &[&str] = &["chrono-llm-public", "ornn-api"];

fn bounds() -> ProfileCapacityBounds {
    ProfileCapacityBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 8_000,
        min_memory_mib: 128,
        max_memory_mib: 16_384,
    }
}

#[tokio::test]
async fn records_are_public_deterministic_and_reference_each_other() {
    let spec = DefaultProfileSpec {
        cpu_millis: 1_000,
        memory_mib: 1_024,
        agent_model: "model-a".into(),
        agent_effort: ThinkingEffort::High,
    };
    let first = spec
        .records(bounds(), &PublicValueTestScanner([]), BASELINE_SERVICES)
        .await
        .unwrap();
    let second = spec
        .records(bounds(), &PublicValueTestScanner([]), BASELINE_SERVICES)
        .await
        .unwrap();
    assert_eq!(first.agent, second.agent);
    assert_eq!(first.agent_revision, second.agent_revision);
    assert_eq!(first.workspace_revision, second.workspace_revision);
    assert_eq!(first.sandbox_revision, second.sandbox_revision);
    assert_eq!(first.agent.owner.as_str(), SYSTEM_OWNER);
    assert_eq!(first.agent.visibility, ProfileVisibility::Public);
    assert_eq!(
        first.agent.draft.permission_level,
        PermissionLevel::Autonomous
    );
    assert_eq!(first.agent.draft.thinking_effort, ThinkingEffort::High);
    assert_eq!(
        first
            .sandbox
            .draft
            .service_scopes
            .iter()
            .map(ServiceId::as_str)
            .collect::<Vec<_>>(),
        ["chrono-llm-public", "ornn-api"]
    );
    assert_eq!(
        first.workspace.draft.agent_profiles,
        vec![AgentProfileRef::new(
            first.agent.id,
            DEFAULT_PROFILE_REVISION
        )]
    );
    assert_eq!(
        first.sandbox.draft.workspace_profiles,
        vec![WorkspaceProfileRef::new(
            first.workspace.id,
            DEFAULT_PROFILE_REVISION
        )]
    );
}

#[tokio::test]
async fn used_default_profiles_remain_valid_without_accepting_configuration_drift() {
    let spec = DefaultProfileSpec {
        cpu_millis: 1_000,
        memory_mib: 1_024,
        agent_model: "model-a".into(),
        agent_effort: ThinkingEffort::High,
    };
    let expected = spec
        .records(bounds(), &PublicValueTestScanner([]), BASELINE_SERVICES)
        .await
        .unwrap();
    for count in [1, 10, i64::MAX as u64] {
        let mut agent = expected.agent.clone();
        agent.uses_count = count;
        assert!(default_profile_matches(
            agent.clone(),
            &expected.agent,
            |p| &mut p.uses_count
        ));
        assert_eq!(agent.uses_count, count);
        agent.draft.model = Some("different-model".into());
        assert!(!default_profile_matches(agent, &expected.agent, |p| &mut p.uses_count));

        let mut workspace = expected.workspace.clone();
        workspace.uses_count = count;
        assert!(default_profile_matches(
            workspace.clone(),
            &expected.workspace,
            |p| &mut p.uses_count
        ));
        workspace.draft_version += 1;
        assert!(!default_profile_matches(
            workspace,
            &expected.workspace,
            |p| &mut p.uses_count
        ));

        let mut sandbox = expected.sandbox.clone();
        sandbox.uses_count = count;
        assert!(default_profile_matches(
            sandbox.clone(),
            &expected.sandbox,
            |p| &mut p.uses_count
        ));
        sandbox.draft.cpu_millis += 100;
        assert!(!default_profile_matches(sandbox, &expected.sandbox, |p| {
            &mut p.uses_count
        }));
    }
}

#[tokio::test]
async fn deployment_reservation_must_fit_publication_bounds() {
    let spec = DefaultProfileSpec {
        cpu_millis: 99,
        memory_mib: 1_024,
        agent_model: "model-a".into(),
        agent_effort: ThinkingEffort::High,
    };
    assert!(spec
        .records(bounds(), &PublicValueTestScanner([]), BASELINE_SERVICES)
        .await
        .is_err());
}

#[derive(Debug, PartialEq)]
enum Operation {
    Insert(String, Document, Document),
    Find(String, Document),
}

#[derive(Default)]
struct BootstrapRecorder(Mutex<Vec<Operation>>);

#[async_trait::async_trait]
impl DefaultProfileBackend for BootstrapRecorder {
    async fn insert_seed(
        &self,
        collection: &Collection<Document>,
        filter: Document,
        update: Document,
    ) -> mongodb::error::Result<()> {
        self.0
            .lock()
            .unwrap()
            .push(Operation::Insert(collection.name().into(), filter, update));
        Ok(())
    }

    async fn find_seed(
        &self,
        collection: &Collection<Document>,
        filter: Document,
    ) -> mongodb::error::Result<Option<Document>> {
        self.0
            .lock()
            .unwrap()
            .push(Operation::Find(collection.name().into(), filter));
        Ok(None)
    }

    fn require_version(&self, _: &Document) -> Result<(), String> {
        unreachable!("a missing document cannot be checked")
    }

    fn read_record<T: DeserializeOwned>(&self, _: &Document) -> Result<T, String> {
        unreachable!("a missing document cannot be decoded")
    }

    fn log_held_document(&self, _: &str, _: Option<&Bson>) {
        unreachable!("a missing document cannot be held")
    }

    fn replace_held_profiles(&self, _: Vec<String>) {
        unreachable!("a missing document stops verification")
    }
}

fn kind<'a, P, R>(
    profiles: &'a Collection<Document>,
    revisions: &'a Collection<Document>,
    encode_profile: fn(&P) -> Result<Document, ProfileStoreError>,
) -> DefaultProfileKind<'a, P, R> {
    DefaultProfileKind {
        profiles,
        revisions,
        encode_profile,
        read_profile: |_| unreachable!("a missing profile cannot be decoded"),
        read_revision: |_| unreachable!("a missing revision cannot be decoded"),
    }
}

fn collections(database: &Database, names: [&str; 2]) -> [Collection<Document>; 2] {
    names.map(|name| database.collection(name))
}

#[tokio::test]
async fn bootstrap_inserts_all_six_documents_before_the_first_verification_read() {
    let database = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap()
        .database("bootstrap_boundary");
    let [agents, agent_revisions] = collections(&database, ["agents", "agent_revisions"]);
    let [workspaces, workspace_revisions] =
        collections(&database, ["workspaces", "workspace_revisions"]);
    let [sandboxes, sandbox_revisions] = collections(&database, ["sandboxes", "sandbox_revisions"]);
    let backend = BootstrapRecorder::default();
    let bootstrap = DefaultProfileBootstrap {
        backend: &backend,
        agent: kind(
            &agents,
            &agent_revisions,
            |p: &cma_platform::profiles::AgentProfile| {
                Ok(doc! { "_id": p.id.as_str(), "typed_codec": "agent" })
            },
        ),
        workspace: kind(
            &workspaces,
            &workspace_revisions,
            |p: &cma_platform::profiles::WorkspaceProfile| {
                Ok(doc! { "_id": p.id.as_str(), "typed_codec": "workspace" })
            },
        ),
        sandbox: kind(
            &sandboxes,
            &sandbox_revisions,
            |p: &cma_platform::profiles::SandboxProfile| {
                Ok(doc! { "_id": p.id.as_str(), "typed_codec": "sandbox" })
            },
        ),
        schema_version: 7,
        baseline_services: BASELINE_SERVICES,
        contain_documents: true,
    };
    let spec = DefaultProfileSpec {
        cpu_millis: 1_000,
        memory_mib: 1_024,
        agent_model: "model-a".into(),
        agent_effort: ThinkingEffort::High,
    };
    assert!(matches!(
        bootstrap.seed_default_profiles(&spec, bounds(), &PublicValueTestScanner([])).await,
        Err(StoreError::Malformed(message))
        if message == format!("default profile document {DEFAULT_AGENT_PROFILE_ID} is missing")
    ));
    let operations = backend.0.into_inner().unwrap();
    let (first_read, writes) = operations.split_last().unwrap();
    assert_eq!(
        first_read,
        &Operation::Find("agents".into(), doc! { "_id": DEFAULT_AGENT_PROFILE_ID })
    );
    let expected = [
        ("agents", DEFAULT_AGENT_PROFILE_ID, "agent"),
        ("agent_revisions", DEFAULT_AGENT_PROFILE_ID, ""),
        ("workspaces", DEFAULT_WORKSPACE_PROFILE_ID, "workspace"),
        ("workspace_revisions", DEFAULT_WORKSPACE_PROFILE_ID, ""),
        ("sandboxes", DEFAULT_SANDBOX_PROFILE_ID, "sandbox"),
        ("sandbox_revisions", DEFAULT_SANDBOX_PROFILE_ID, ""),
    ];
    assert_eq!(writes.len(), expected.len());
    for (operation, (name, profile_id, codec)) in writes.iter().zip(expected) {
        let Operation::Insert(collection, filter, update) = operation else {
            panic!("expected an insert in {name}");
        };
        assert_eq!(collection, name);
        let id = if codec.is_empty() {
            format!("{profile_id}:0000000001")
        } else {
            profile_id.to_owned()
        };
        assert_eq!(filter, &doc! { "_id": &id });
        assert_eq!(update.len(), 1);
        let row = update.get_document("$setOnInsert").unwrap();
        assert_eq!(row.get_str("_id").unwrap(), id);
        if codec.is_empty() {
            assert_eq!(row.get_i64("document_schema_version").unwrap(), 7);
            assert_eq!(row.get_i64("revision").unwrap(), 1);
            assert_eq!(row.get_str("profile_id").unwrap(), profile_id);
            assert!(row.get_document("record").is_ok());
        } else {
            assert_eq!(row.get_str("typed_codec").unwrap(), codec);
            assert_eq!(row.get_i64("last_revision").unwrap(), 1);
            assert_eq!(
                row.get_str("latest_published_at").unwrap(),
                "2026-09-05T00:00:00Z"
            );
        }
    }
}
