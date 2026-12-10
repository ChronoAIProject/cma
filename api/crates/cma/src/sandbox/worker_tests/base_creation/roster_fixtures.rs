//! Real cold Creates whose Workspace pins two exact Agent Profile revisions,
//! with faults applied between admission and Phase B or Phase C.
mod rollback;
use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::public_pause::assert_public_pause_admitted;
use super::*;
use layer2_core::profiles::{AgentProfileRef, WorkspaceProfileSnapshot};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentStore, PageRequest, SandboxEventStore, SandboxStoreError, WorkspaceStore,
};
use layer2_core::sandbox::{AgentOrigin, SandboxEventKind, WorkspaceStatus};
use layer2_core::DEFAULT_AGENT_PROFILE_ID;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReadConcern;
use rollback::{applied_commit, CommittedRollback};
pub(super) use rollback::{
    assert_failed_create, assert_rollback_fenced, drive_rollback_commit,
    journal_original_allocation, run_until_rollback_fenced,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The second pinned Agent Profile: an exact copy of the default revision.
pub(super) const SECOND_AGENT_PROFILE_ID: &str = "agp_roster_second";

/// The admitted cold Workspace a pinned Create will publish.
pub(super) struct PinnedCreate {
    pub(super) sandbox: Sandbox,
    pub(super) workspace: String,
    pub(super) profile: WorkspaceProfileSnapshot,
    pub(super) operation: ActiveOpLease,
}

fn revisions(fixture: &FencedNativeFixture) -> mongodb::Collection<Document> {
    fixture
        .database()
        .collection::<Document>("agent_profile_revisions")
}

/// Admit a real cold Create of the default Workspace, then pin a second exact
/// revision beside the default one before Phase B reads the Workspace.
pub(super) async fn two_slot_create(fixture: &FencedNativeFixture) -> PinnedCreate {
    let sandbox = fixture.create_with_default_profile_agent().await;
    let operation = sandbox.in_flight_operation().unwrap().clone();
    let default = revisions(fixture)
        .find_one(doc! {"profile_id": DEFAULT_AGENT_PROFILE_ID})
        .await
        .unwrap()
        .unwrap();
    let mut second = default.clone();
    let id = match default.get("_id") {
        Some(Bson::String(id)) => {
            Bson::String(id.replace(DEFAULT_AGENT_PROFILE_ID, SECOND_AGENT_PROFILE_ID))
        }
        _ => Bson::String(format!("{SECOND_AGENT_PROFILE_ID}:copy")),
    };
    second.insert("_id", id);
    second.insert("profile_id", SECOND_AGENT_PROFILE_ID);
    second
        .get_document_mut("record")
        .unwrap()
        .insert("profile_id", SECOND_AGENT_PROFILE_ID);
    revisions(fixture).insert_one(second).await.unwrap();
    // Slot admission also requires the unfenced Agent Profile aggregate.
    let profiles = fixture.database().collection::<Document>("agent_profiles");
    let mut aggregate = profiles
        .find_one(doc! {"_id": DEFAULT_AGENT_PROFILE_ID})
        .await
        .unwrap()
        .unwrap();
    aggregate.insert("_id", SECOND_AGENT_PROFILE_ID);
    if let Ok(record) = aggregate.get_document_mut("record") {
        if record.contains_key("id") {
            record.insert("id", SECOND_AGENT_PROFILE_ID);
        }
    }
    profiles.insert_one(aggregate).await.unwrap();
    let sandboxes = fixture.database().collection::<Document>("sandboxes");
    let row = sandboxes
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let seed = row.get_document("op_create_workspace").unwrap();
    let workspace = seed.get_str("id").unwrap().to_owned();
    let mut profile: WorkspaceProfileSnapshot =
        mongodb::bson::deserialize_from_document(seed.get_document("profile").unwrap().clone())
            .unwrap();
    let pinned = profile.content.agent_profiles[0].revision;
    profile.content.agent_profiles.push(AgentProfileRef::new(
        layer2_core::AgentProfileId(SECOND_AGENT_PROFILE_ID.into()),
        pinned,
    ));
    profile.digest = layer2_core::profiles::content_digest(&profile.content).unwrap();
    let updated = sandboxes
        .update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$set": {
                "op_create_workspace.profile": mongodb::bson::serialize_to_bson(&profile).unwrap(),
            }},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
    // The production Phase B read resolves both exact pins.
    assert_eq!(
        fixture
            .store
            .read_pinned_agent_revisions(&profile)
            .await
            .unwrap()
            .len(),
        2
    );
    PinnedCreate {
        sandbox,
        workspace,
        profile,
        operation,
    }
}

/// Remove the exact second revision Create resolves, or corrupt its nested
/// record digest so the decoder refuses it. Returns the refusal reason.
pub(super) async fn break_second_revision(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    missing: bool,
) -> &'static str {
    let pin = &create.profile.content.agent_profiles[1];
    let exact = doc! {"profile_id": pin.id.as_str(), "revision": i64::from(pin.revision)};
    let rows = revisions(fixture);
    let majority = || {
        rows.find_one(exact.clone())
            .read_concern(ReadConcern::majority())
    };
    let before = majority().await.unwrap().unwrap();
    if missing {
        let deleted = rows.delete_one(exact.clone()).await.unwrap();
        assert_eq!(deleted.deleted_count, 1);
        assert!(majority().await.unwrap().is_none());
        return "missing";
    }
    let record = before.get_document("record").unwrap();
    let previous = record.get_str("digest").unwrap();
    let bad = if previous == "0".repeat(64) {
        "1".repeat(64)
    } else {
        "0".repeat(64)
    };
    let updated = rows
        .update_one(exact.clone(), doc! {"$set": {"record.digest": &bad}})
        .await
        .unwrap();
    assert_eq!((updated.matched_count, updated.modified_count), (1, 1));
    let persisted = majority().await.unwrap().unwrap();
    let digest = persisted.get_document("record").unwrap().get_str("digest");
    assert_eq!(digest.unwrap(), bad);
    "undecodable"
}

pub(super) fn binding_id(owner: &str, creation_key: &str) -> String {
    layer2_core::profiles::content_digest(&(owner, creation_key)).unwrap()
}

pub(super) fn slot_key(create: &PinnedCreate, index: u16) -> String {
    format!("workspace-profile:{}:{index}", create.workspace)
}

/// Hold a slot's creation key under another admission identity, as a changed
/// pin would, so that slot's admission is refused inside Phase C.
pub(super) async fn conflict_slot(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    index: u16,
) {
    let seeded = held_binding(create, index);
    let bindings = fixture
        .database()
        .collection::<Document>("agent_reuse_bindings");
    bindings.insert_one(seeded.clone()).await.unwrap();
    assert_eq!(majority_binding(fixture, create, index).await, seeded);
}

/// The entire binding document that holds a slot's creation key elsewhere.
fn held_binding(create: &PinnedCreate, index: u16) -> Document {
    let key = slot_key(create, index);
    doc! {
        "_id": binding_id(create.sandbox.owner.as_str(), &key),
        "document_schema_version": 1_i64,
        "owner": create.sandbox.owner.as_str(),
        "creation_key": key,
        "fingerprint": "0".repeat(64),
    }
}

/// The one majority-committed binding row for a slot's creation key.
async fn majority_binding(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    index: u16,
) -> Document {
    use futures_util::TryStreamExt as _;
    let filter = doc! {
        "owner": create.sandbox.owner.as_str(),
        "creation_key": slot_key(create, index),
    };
    let bindings = fixture
        .database()
        .collection::<Document>("agent_reuse_bindings");
    let rows = bindings.find(filter).read_concern(ReadConcern::majority());
    let rows: Vec<Document> = rows.await.unwrap().try_collect().await.unwrap();
    let [row] = <[Document; 1]>::try_from(rows).unwrap_or_else(|rows| panic!("{rows:?}"));
    row
}

pub(super) async fn lift_conflict(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    index: u16,
) {
    let key = slot_key(create, index);
    let deleted = fixture
        .database()
        .collection::<Document>("agent_reuse_bindings")
        .delete_one(doc! {"_id": binding_id(create.sandbox.owner.as_str(), &key)})
        .await
        .unwrap();
    assert_eq!(deleted.deleted_count, 1);
}

async fn majority_count(fixture: &FencedNativeFixture, collection: &str, filter: Document) -> u64 {
    fixture
        .database()
        .collection::<Document>(collection)
        .count_documents(filter)
        .read_concern(ReadConcern::majority())
        .await
        .unwrap()
}

/// Majority readback after a refused or rolled-back publication: no Agent,
/// Worktree or Ready Workspace exists, the staged slot 0 binding was rolled
/// back, and the refusing slot's entire preexisting binding is untouched.
pub(super) async fn assert_nothing_published(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    refused_slot: Option<u16>,
) {
    let sandbox = doc! {"sandbox_id": create.sandbox.id.as_str()};
    assert_eq!(majority_count(fixture, "agents", sandbox.clone()).await, 0);
    assert_eq!(
        majority_count(fixture, "worktrees", sandbox.clone()).await,
        0
    );
    let mut ready = sandbox;
    ready.insert("status", "ready");
    assert_eq!(majority_count(fixture, "workspaces", ready).await, 0);
    let owner = create.sandbox.owner.as_str();
    let staged = doc! {"_id": binding_id(owner, &slot_key(create, 0))};
    assert_eq!(
        majority_count(fixture, "agent_reuse_bindings", staged).await,
        0
    );
    if let Some(index) = refused_slot {
        // The refusing slot's preexisting binding is byte-for-byte unchanged.
        let held = majority_binding(fixture, create, index).await;
        assert_eq!(held, held_binding(create, index));
    }
}

/// Every observable state withholds Pause until the complete roster exists,
/// and an unfinished Create keeps its original operation and deadline.
pub(super) async fn observe_withheld(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
) -> Sandbox {
    let current = fixture.stored(&create.sandbox.id).await;
    assert_ne!(current.status, SandboxStatus::Active, "published Active");
    assert!(current.pause_eligibility().is_err());
    if current.status == SandboxStatus::Provisioning {
        let operation = current.in_flight_operation().unwrap();
        assert_eq!(operation.op_id, create.operation.op_id);
        assert_eq!(operation.deadline_at_ms, create.operation.deadline_at_ms);
    }
    current
}

pub(super) fn now_ms() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

/// Keep running the Create until it settles, asserting each observation.
pub(super) async fn run_until_failed(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    worker: &SandboxWorker,
    bound: Duration,
) -> (Option<i64>, CommittedRollback) {
    let deadline = SystemTime::now() + bound;
    let mut last_refusal = None;
    loop {
        let current = observe_withheld(fixture, create).await;
        if current.status == SandboxStatus::Failed {
            return (last_refusal, applied_commit(create));
        }
        assert!(
            SystemTime::now() < deadline,
            "Create never settled: {current:?}"
        );
        let result = worker.run_one(&create.sandbox.id, SystemTime::now()).await;
        if matches!(result, Err(SandboxStoreError::AgentCreationConflict)) {
            last_refusal = Some(now_ms());
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The recovered Create publishes Active, one Agent and Worktree per slot and
/// a single Create completion together.
pub(super) async fn assert_complete_roster(fixture: &FencedNativeFixture, create: &PinnedCreate) {
    let active = fixture
        .drive(
            &create.sandbox.id,
            SandboxStatus::Active,
            NATIVE_POOL_FIXTURE_IMAGE,
        )
        .await;
    assert!(active.pause_eligibility().is_ok());
    let agents = fixture
        .store
        .list_agents(&active.owner, &PageRequest::default())
        .await
        .unwrap()
        .items
        .into_iter()
        .filter(|agent| agent.sandbox_id == active.id)
        .collect::<Vec<_>>();
    assert_eq!(agents.len(), 2, "{agents:?}");
    for (index, profile) in [DEFAULT_AGENT_PROFILE_ID, SECOND_AGENT_PROFILE_ID]
        .into_iter()
        .enumerate()
    {
        let index = u16::try_from(index).unwrap();
        let slot = agents
            .iter()
            .filter(|agent| agent.origin == AgentOrigin::WorkspaceProfile { index })
            .collect::<Vec<_>>();
        let [agent] = slot.as_slice() else {
            panic!("one Agent per slot: {agents:?}");
        };
        assert_eq!(agent.profile.id.as_str(), profile);
        assert_eq!(agent.workspace_id.as_str(), create.workspace);
        assert_eq!(agent.creation_key, slot_key(create, index));
    }
    let sandbox = doc! {"sandbox_id": active.id.as_str()};
    assert_eq!(majority_count(fixture, "worktrees", sandbox).await, 2);
    let workspaces = fixture
        .store
        .list_workspaces(&active.id, &PageRequest::default())
        .await
        .unwrap()
        .items;
    assert!(workspaces
        .iter()
        .any(|workspace| workspace.status == WorkspaceStatus::Ready
            && workspace.id.as_str() == create.workspace));
    let events = fixture
        .store
        .sandbox_events(&active.id, 0, 200)
        .await
        .unwrap();
    let completions = events
        .iter()
        .filter(|event| {
            matches!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Active,
                }
            )
        })
        .count();
    assert_eq!(completions, 1);
    assert_public_pause_admitted(fixture, &active.id).await;
}

/// The pins of the Workspace the Create admitted, read back from its seed.
pub(super) async fn admitted_pins(
    fixture: &FencedNativeFixture,
    sandbox: &Sandbox,
) -> Vec<AgentProfileRef> {
    let rows = fixture.database().collection::<Document>("sandboxes");
    let row = rows.find_one(doc! {"_id": sandbox.id.as_str()}).await;
    let row = row.unwrap().unwrap();
    let seed = row.get_document("op_create_workspace").unwrap();
    let profile = seed.get_document("profile").unwrap().clone();
    let profile: WorkspaceProfileSnapshot =
        mongodb::bson::deserialize_from_document(profile).unwrap();
    profile.content.agent_profiles
}
