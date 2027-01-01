//! The credential of a binding changes only in one transaction that fences the binding first. The
//! driver is the real one; the server is played and records every command.

use super::binding_credentials::{credential, row, Fixture, Vault, OTHER, ROWS, SECRET};
use super::played_server::{self, page, refused, take, Server};
use super::retained_decisions;
use cma_core_store::binding_credentials::SuppliedVault;
use cma_core_store::binding_custody::*;
use futures_util::future::BoxFuture;
use layer2_core::profiles::{content_digest, AgentProvider, ProfileCapacityBounds};
use layer2_core::sandbox::binding::{map_profile, BindingState, BindingWork, ProviderBinding};
use layer2_core::sandbox::lifecycle::SandboxStatus;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, Sandbox};
use layer2_core::{CoreError, SandboxId, SubjectId};
use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, Document};
use mongodb::{ClientSession, Collection};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

type Opened = <Vault<'static> as SuppliedVault>::Opened;

const BINDINGS: &str = "bindings";
const SANDBOXES: &str = "sandboxes";
const USAGE: &str = "usage";
const NOW: &str = "2026-09-22T00:00:00Z";
const BEFORE: &[&str] = &["aggregate", "update bindings", "find bindings"];

/// A binding whose Sandbox and owner are those of the stored credential.
fn binding() -> ProviderBinding {
    let profile = json!({
        "schema_version": 1,
        "metadata": {"name": "stored-binding", "owner": {"kind": "human", "subject": "owner"},
            "provider": "registered"},
        "model": {"access": "managed",
            "service": AgentProvider::default().connection_services().managed,
            "api_type": "supported", "model": "test", "thinking_effort": "medium"},
        "permission": {"action_mode": "guarded"},
        "context": {},
        "environment": {"size": {"cpu_cores": 1, "memory_gib": 2},
            "workspace": {"type": "directory", "name": "project"}}
    });
    let digest = format!("sha256:{}", content_digest(&profile).unwrap());
    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 250,
        max_cpu_millis: 8000,
        min_memory_mib: 512,
        max_memory_mib: 16384,
    };
    let provider = AgentProvider::default();
    let plan = map_profile(profile, &digest, provider, "supported", bounds).unwrap();
    let manager = SubjectId::new("manager");
    let key = "a".repeat(64);
    let mut binding =
        ProviderBinding::new("binding".into(), manager, plan, key, NOW.into()).unwrap();
    binding.sandbox_id = credential(SECRET).sandbox;
    assert_eq!(binding.owner, credential(SECRET).owner);
    binding
}

fn retiring() -> ProviderBinding {
    let mut binding = binding();
    binding.state = BindingState::Retired;
    binding.work = BindingWork::RetireCurrentSandbox;
    binding.advance_revision(NOW.into()).unwrap();
    binding
}

fn ready() -> ProviderBinding {
    let mut binding = binding();
    binding.state = BindingState::Ready;
    binding.work = BindingWork::Idle;
    binding.advance_revision(NOW.into()).unwrap();
    binding
}

fn stored<T: Serialize>(id: &str, record: &T) -> Document {
    doc! {"_id": id, "record": serialize_to_document(record).unwrap()}
}

fn record<T: DeserializeOwned>(row: &Document) -> Result<T, SandboxStoreError> {
    let record = row.get_document("record").cloned();
    let record = record.map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    deserialize_from_document(record).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

const FORM: BindingRows = BindingRows {
    version: 1,
    read: |row| record(&row),
    write: |binding| Ok(stored(&binding.binding_id, binding)),
    sandbox: |row| record(row),
};

/// Writes one row, so that its place in the transaction is seen.
fn record_saved<'a>(
    usage: &'a Collection<Document>,
    session: &'a mut ClientSession,
    sandbox: &'a Sandbox,
    previous_revision: u64,
) -> BoxFuture<'a, mongodb::error::Result<()>> {
    Box::pin(async move {
        assert_eq!(sandbox.revision, previous_revision + 1);
        let row = doc! {"_id": sandbox.id.as_str()};
        usage.insert_one(row).session(session).await.map(|_| ())
    })
}

struct Store {
    fixture: Fixture,
    bindings: Collection<Document>,
    sandboxes: Collection<Document>,
    usage: Collection<Document>,
}

impl Store {
    async fn new() -> Self {
        let fixture = Fixture::new().await;
        let database = fixture.client.database(played_server::DATABASE);
        Self {
            bindings: database.collection(BINDINGS),
            sandboxes: database.collection(SANDBOXES),
            usage: database.collection(USAGE),
            fixture,
        }
    }

    fn custody(&self) -> BindingCustody<'_, Vault<'_>> {
        BindingCustody {
            client: &self.fixture.client,
            bindings: &self.bindings,
            sandboxes: &self.sandboxes,
            credentials: self.fixture.rows(played_server::DATABASE),
            rows: FORM,
        }
    }

    fn finds(&self, collection: &'static str, answer: Document) {
        self.fixture.server.lock().unwrap().find(collection, answer);
    }

    fn holds<T: Serialize>(&self, collection: &'static str, id: &str, record: &T) {
        self.finds(collection, page(vec![stored(id, record)]));
    }
}

/// The steps since the last call. All of them belong to one transaction of one session.
fn steps(server: &Server) -> Vec<String> {
    let commands = take(server);
    let transaction = |command: &Document| {
        let session = command.get_document("lsid").unwrap().clone();
        (session, command.get_i64("txnNumber").unwrap())
    };
    let first = commands.first().expect("a transaction");
    assert_eq!(first.get_bool("startTransaction").ok(), Some(true));
    for command in &commands {
        assert_eq!(transaction(command), transaction(first));
    }
    let named = |command: &Document| {
        let (name, value) = command.iter().next().unwrap();
        match value.as_str() {
            Some(collection) => format!("{name} {collection}"),
            None => name.clone(),
        }
    };
    commands.iter().map(named).collect()
}

fn after_the_fence(steps: &[&str]) -> Vec<String> {
    BEFORE
        .iter()
        .chain(steps)
        .map(|step| step.to_string())
        .collect()
}

fn refusal<T>(answer: Result<T, CoreError>) -> String {
    let text = answer.err().expect("a refusal").to_string();
    assert!(!text.contains(SECRET) && !text.contains(OTHER), "{text}");
    text
}

#[tokio::test]
async fn a_removal_fences_the_binding_and_then_reads_its_sandbox() {
    let store = Store::new().await;
    let (custody, server, binding) = (store.custody(), &store.fixture.server, retiring());
    let id = binding.sandbox_id.clone();
    let retired = retained_decisions::sandbox();
    assert_eq!(retired.status, SandboxStatus::Retired);

    // The Sandbox is retired, or there never was one.
    for sandbox in [Some(&retired), None] {
        store.holds(BINDINGS, "binding", &binding);
        if let Some(sandbox) = sandbox {
            store.holds(SANDBOXES, id.as_str(), sandbox);
        }
        store.finds(ROWS, page(vec![row(SECRET)]));
        custody.remove(&binding, &id).await.unwrap();
        let removal = [
            "find sandboxes",
            "find materials",
            "delete materials",
            "commitTransaction",
        ];
        assert_eq!(steps(server), after_the_fence(&removal));
    }

    let changes: [fn(&mut Sandbox); 4] = [
        |sandbox| sandbox.id = SandboxId("sbx_two".into()),
        |sandbox| sandbox.owner = SubjectId::new("other"),
        |sandbox| sandbox.status = SandboxStatus::Active,
        |sandbox| sandbox.status = SandboxStatus::Paused,
    ];
    for change in changes {
        let mut sandbox = retired.clone();
        change(&mut sandbox);
        store.holds(BINDINGS, "binding", &binding);
        store.holds(SANDBOXES, id.as_str(), &sandbox);
        let text = refusal(custody.remove(&binding, &id).await);
        assert!(text.contains("binding sandbox has not retired"), "{text}");
        let untouched = ["find sandboxes", "abortTransaction"];
        assert_eq!(steps(server), after_the_fence(&untouched));
    }
    assert_eq!(store.fixture.opened(), 0, "a removal opens no secret");
}

#[tokio::test]
async fn a_lost_or_foreign_binding_keeps_every_credential() {
    let store = Store::new().await;
    let (custody, server, binding) = (store.custody(), &store.fixture.server, retiring());
    let id = binding.sandbox_id.clone();

    server.lock().unwrap().unmatched = Some(BINDINGS);
    let text = refusal(custody.remove(&binding, &id).await);
    assert!(text.contains("binding credential fence changed"), "{text}");
    let commands = server.lock().unwrap().commands.clone();
    let update = commands[1].get_array("updates").unwrap()[0].as_document();
    assert_eq!(
        update.unwrap().get_document("q").unwrap(),
        &doc! {"_id": "binding", "revision": 2_i64, "document_schema_version": 1_i64}
    );
    let lost = ["aggregate", "update bindings", "abortTransaction"];
    assert_eq!(steps(server), lost);
    server.lock().unwrap().unmatched = None;

    let mut other = binding.clone();
    other.key_sha256 = "b".repeat(64);
    store.holds(BINDINGS, "binding", &other);
    let text = refusal(custody.remove(&binding, &id).await);
    assert!(
        text.contains("binding credential identity changed"),
        "{text}"
    );
    assert_eq!(steps(server), after_the_fence(&["abortTransaction"]));

    // The row is gone, and the store does not answer.
    for (answer, expected) in [
        (page(vec![]), "binding credential identity changed"),
        (refused(), "binding credential custody is unavailable"),
    ] {
        store.finds(BINDINGS, answer);
        let text = refusal(custody.remove(&binding, &id).await);
        assert!(text.contains(expected), "{text}");
        assert_eq!(steps(server), after_the_fence(&["abortTransaction"]));
    }

    // A binding that still uses its Sandbox does not give it up.
    let used = ready();
    store.holds(BINDINGS, "binding", &used);
    let text = refusal(custody.remove(&used, &id).await);
    assert!(
        text.contains("binding does not retire credentials"),
        "{text}"
    );
    assert_eq!(steps(server), after_the_fence(&["abortTransaction"]));
}

#[tokio::test]
async fn a_removal_without_a_confirmed_commit_is_not_reported() {
    let store = Store::new().await;
    let (custody, binding) = (store.custody(), retiring());
    store.holds(BINDINGS, "binding", &binding);
    store.finds(ROWS, page(vec![row(SECRET)]));
    store
        .fixture
        .server
        .lock()
        .unwrap()
        .commits
        .push_back(refused());
    let text = refusal(custody.remove(&binding, &binding.sandbox_id).await);
    assert!(
        text.contains("binding credential custody is unavailable"),
        "{text}"
    );
}

#[tokio::test]
async fn a_credential_is_built_and_kept_only_behind_the_fence() {
    let store = Store::new().await;
    let (custody, server, binding) = (store.custody(), &store.fixture.server, binding());

    store.holds(BINDINGS, "binding", &binding);
    custody
        .retain(&binding, || Ok(credential(SECRET)))
        .await
        .unwrap();
    let kept = ["find materials", "insert materials", "commitTransaction"];
    assert_eq!(steps(server), after_the_fence(&kept));

    let built = AtomicBool::new(false);
    server.lock().unwrap().unmatched = Some(BINDINGS);
    let answer = custody.retain(&binding, || {
        built.store(true, Ordering::Relaxed);
        Ok(credential(SECRET))
    });
    refusal(answer.await);
    assert!(!built.load(Ordering::Relaxed));
    assert_eq!(
        steps(server),
        ["aggregate", "update bindings", "abortTransaction"]
    );
    server.lock().unwrap().unmatched = None;

    // A refused credential and another one in its place write nothing.
    store.holds(BINDINGS, "binding", &binding);
    let no = || {
        Err(CoreError::InvalidRequest(
            "invalid supplied agent key".into(),
        ))
    };
    let text = refusal(custody.retain(&binding, no).await);
    assert!(text.contains("invalid supplied agent key"), "{text}");
    assert_eq!(steps(server), after_the_fence(&["abortTransaction"]));
    store.holds(BINDINGS, "binding", &binding);
    store.finds(ROWS, page(vec![row(OTHER)]));
    let text = refusal(custody.retain(&binding, || Ok(credential(SECRET))).await);
    assert!(
        text.contains("binding credential identity conflicts"),
        "{text}"
    );
    assert_eq!(
        steps(server),
        after_the_fence(&["find materials", "abortTransaction"])
    );
}

/// An active Sandbox with a delivered credential, and its guarding column.
fn running(binding: &ProviderBinding) -> Document {
    let mut sandbox = retained_decisions::sandbox();
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "test".into(),
        provision_generation: Some(4),
        boot_id: None,
        bound_at: NOW.into(),
    });
    sandbox.lifecycle.runtime_generation_high_water = 4;
    sandbox.credential.source = binding.credential_source();
    sandbox.credential.key_generation = 1;
    sandbox.credential.current = Some(following(&sandbox, SECRET, 1).authority);
    sandbox.validate().unwrap();
    let mut row = stored(sandbox.id.as_str(), &sandbox);
    row.insert("runtime_generation", 4_i64);
    row
}

/// The credential that the application builds for the named generation.
fn following(sandbox: &Sandbox, secret: &str, generation: u64) -> Opened {
    let mut next = credential(secret);
    next.source = sandbox.credential.source.clone();
    next.authority.generation = generation;
    next.authority.grant_fingerprint =
        content_digest(&sandbox.credential.effective_reaches()).unwrap();
    next
}

#[tokio::test]
async fn a_rotation_writes_the_sandbox_before_any_credential() {
    let store = Store::new().await;
    let (custody, server, binding) = (store.custody(), &store.fixture.server, ready());
    let sandbox_row = running(&binding);
    let sandbox: Sandbox = record(&sandbox_row).unwrap();
    let key = || "b".repeat(64);
    let build = |next: &ProviderBinding, generation: Option<u64>| {
        assert_eq!(
            (next.key_sha256.as_str(), generation),
            (key().as_str(), Some(2))
        );
        Ok(generation.map(|generation| following(&sandbox, OTHER, generation)))
    };

    store.holds(BINDINGS, "binding", &binding);
    store.finds(SANDBOXES, page(vec![sandbox_row.clone()]));
    let next = custody
        .rotate(&binding, key(), build, &store.usage, record_saved)
        .await
        .unwrap();
    assert_eq!(next.key_sha256, key());
    let commands = server.lock().unwrap().commands.clone();
    let guarded = commands[4].get_array("updates").unwrap()[0].as_document();
    let guarded = guarded.unwrap().get_document("q").unwrap();
    assert_eq!(guarded.get_i64("runtime_generation").ok(), Some(4));
    let rotated = [
        "find sandboxes",
        "update sandboxes",
        "find materials",
        "insert materials",
        "insert usage",
        "update bindings",
        "commitTransaction",
    ];
    assert_eq!(steps(server), after_the_fence(&rotated));

    // A Sandbox that has another generation in its column reaches no credential.
    for (column, expected) in [
        (Some(5_i64), "binding credential rotation changed"),
        (Some(-4), "binding credential rotation unavailable"),
        (None, "binding credential rotation unavailable"),
    ] {
        let mut row = sandbox_row.clone();
        row.remove("runtime_generation");
        if let Some(column) = column {
            row.insert("runtime_generation", column);
        }
        store.holds(BINDINGS, "binding", &binding);
        store.finds(SANDBOXES, page(vec![row]));
        let text = refusal(
            custody
                .rotate(&binding, key(), build, &store.usage, record_saved)
                .await,
        );
        assert!(text.contains(expected), "{text}");
        let untouched = ["find sandboxes", "abortTransaction"];
        assert_eq!(steps(server), after_the_fence(&untouched));
    }

    // The guarded write met another row, so no credential is kept.
    store.holds(BINDINGS, "binding", &binding);
    store.finds(SANDBOXES, page(vec![sandbox_row.clone()]));
    server.lock().unwrap().unmatched = Some(SANDBOXES);
    let text = refusal(
        custody
            .rotate(&binding, key(), build, &store.usage, record_saved)
            .await,
    );
    assert!(
        text.contains("binding credential rotation changed"),
        "{text}"
    );
    let sent = steps(server);
    assert!(sent.contains(&"update sandboxes".to_string()));
    assert!(!sent.iter().any(|step| step.ends_with("materials")));
    assert_eq!(sent.last().unwrap(), "abortTransaction");

    store.holds(BINDINGS, "binding", &binding);
    store.finds(SANDBOXES, page(vec![sandbox_row]));
    {
        let mut script = server.lock().unwrap();
        script.unmatched = None;
        script.inserts.push_back(doc! {"ok": 1, "n": 1_i32});
        script.inserts.push_back(refused());
    }
    let text = refusal(
        custody
            .rotate(&binding, key(), build, &store.usage, record_saved)
            .await,
    );
    assert!(
        text.contains("binding credential rotation unavailable"),
        "{text}"
    );
    let aborted = [
        "find sandboxes",
        "update sandboxes",
        "find materials",
        "insert materials",
        "insert usage",
        "abortTransaction",
    ];
    assert_eq!(steps(server), after_the_fence(&aborted));
}

#[tokio::test]
async fn a_refused_key_precedes_an_exhausted_generation() {
    let store = Store::new().await;
    let binding = ready();
    let row = running(&binding);
    for refused_key in [true, false] {
        store.holds(BINDINGS, "binding", &binding);
        store.finds(SANDBOXES, page(vec![row.clone()]));
        let mut custody = store.custody();
        custody.rows.sandbox = |row| {
            let mut sandbox: Sandbox = record(row)?;
            sandbox.credential.key_generation = u64::MAX;
            Ok(sandbox)
        };
        let result = custody
            .rotate(
                &binding,
                "b".repeat(64),
                |_, generation| {
                    assert_eq!(generation, None);
                    if refused_key {
                        return Err(CoreError::InvalidRequest(
                            "invalid supplied agent key".into(),
                        ));
                    }
                    Ok(None)
                },
                &store.usage,
                record_saved,
            )
            .await;
        let text = refusal(result);
        let expected = if refused_key {
            "invalid supplied agent key"
        } else {
            "binding credential rotation changed"
        };
        assert!(text.contains(expected), "{text}");
        assert_eq!(
            steps(&store.fixture.server),
            after_the_fence(&["find sandboxes", "abortTransaction"])
        );
    }
}
