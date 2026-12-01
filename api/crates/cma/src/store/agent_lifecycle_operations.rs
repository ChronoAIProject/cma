//! Durable Agent lifecycle operation records.
//!
//! The lifecycle worker deliberately keeps its request, phase gates and
//! outcome in Mongo.  A process restart can therefore reclaim an unfinished
//! operation without replaying the HTTP request or losing the user-visible
//! progress history.

use std::time::{Duration, SystemTime};

use futures_util::TryStreamExt;
use layer1_public::rest::{
    AgentLifecycleConnectionRequired, AgentLifecycleCreateRequest, AgentLifecycleEventView,
    AgentLifecycleOperationView,
};
use layer2_core::{now_rfc3339, Capability, StoreError, SubjectId};
use mongodb::{
    bson::{doc, Bson, DateTime},
    error::{Error, ErrorKind, WriteFailure},
    options::{IndexOptions, ReturnDocument},
    Collection, Database, IndexModel,
};
use serde::{Deserialize, Serialize};

use super::{durability::majority_collection, schema, schema::DOCUMENT_SCHEMA_VERSION};

mod admission;
pub(crate) mod canary_admission;
pub(crate) mod canary_key;
pub(crate) use canary_admission::CanaryProfiles;
#[cfg(test)]
mod operator_stop_tests;
pub(super) mod released;
pub(super) use admission::pending_filter;
pub(crate) use admission::LifecycleCreateError;

pub(crate) const COLLECTION: &str = "agent_lifecycle_operations";
const OWNER_KEY_INDEX: &str = "agent_lifecycle_owner_key";
// Renewable claims advance a durable fence on every acquisition. A
// crashed worker becomes eligible for periodic discovery after this bound.
const LEASE: Duration = Duration::from_secs(90);
pub(crate) const HEARTBEAT: Duration = Duration::from_secs(20);
pub(crate) const DISCOVERY_BATCH: usize = 16;
const MAX_EVENTS: i32 = 32;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LifecycleBehavior {
    #[default]
    Legacy,
    PromptRepository,
    /// This admission cannot allocate before verifying the GitHub connection.
    ManagedRepository,
    /// Generic URL-only source admission. The durable pin chooses the source mode.
    RepositoryChoice,
    PublicRepository,
}

impl LifecycleBehavior {
    pub(crate) fn uses_repository_profile(self) -> bool {
        matches!(
            self,
            Self::PromptRepository
                | Self::ManagedRepository
                | Self::RepositoryChoice
                | Self::PublicRepository
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublicRepositoryPin {
    pub url: String,
    pub commit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct LifecycleInput {
    /// Replaying an admitted operation must preserve its original profile and setup.
    #[serde(default)]
    pub behavior: LifecycleBehavior,
    /// Exact managed instructions for new immutable profiles; absent in old operations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_agent_instructions: Option<String>,
    /// Exact setup message captured at admission; absent records retain the old builder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_message: Option<String>,
    pub request: AgentLifecycleCreateRequest,
    pub resolved_image: Option<String>,
    /// New admissions pin deployment capacity; legacy records used policy minima.
    #[serde(default)]
    pub capacity: Option<layer3_adapter::SandboxCapacity>,
    /// Initial inactivity policy for the operation's new private Sandbox Profile.
    /// Retained admissions without this field preserve their original idle policy.
    #[serde(default)]
    pub sandbox_availability: layer2_core::profiles::SandboxProfileAvailability,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    /// Original authenticated actor; old records retain unknown attribution.
    #[serde(default)]
    pub actor: Option<layer2_core::resource_access::ResourceActor>,
}

pub(crate) struct LifecycleAdmission {
    input: LifecycleInput,
    parent: Option<layer2_core::SandboxId>,
}

impl From<LifecycleInput> for LifecycleAdmission {
    fn from(input: LifecycleInput) -> Self {
        Self {
            input,
            parent: None,
        }
    }
}

impl From<(LifecycleInput, Option<layer2_core::SandboxId>)> for LifecycleAdmission {
    fn from((input, parent): (LifecycleInput, Option<layer2_core::SandboxId>)) -> Self {
        Self { input, parent }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct LifecycleEvent {
    pub sequence: u64,
    pub phase: String,
    pub status: String,
    pub message: String,
    pub occurred_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct LifecycleRecord {
    #[serde(rename = "_id")]
    pub id: String,
    pub owner: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ingress_scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    payload_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    terminal_receipt: Option<super::creation_outcomes::TerminalReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_wire: Option<CreationWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation_fence: Option<layer2_core::sandbox::store::CreationFence>,
    pub input: LifecycleInput,
    /// Present when the operation's resolved image passed the durable lane fence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_lane: Option<layer2_core::released_runtime::ReleasedLane>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    canary_admission: Option<canary_admission::CanaryAdmission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fresh_machine_origin: Option<super::fresh_machine_origin::Admission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    canary_manifest_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    canary_redemption_key: Option<canary_admission::CanaryRedemptionKey>,
    pub status: String,
    pub phase: String,
    pub events: Vec<LifecycleEvent>,
    #[serde(default)]
    pub sandbox_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shard_id: Option<u16>,
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_access_pin: Option<RepositoryAccessPin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_repository: Option<PublicRepositoryPin>,
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<layer1_public::rest::AgentLifecycleFailure>,
    #[serde(default)]
    pub connection: Option<AgentLifecycleConnectionRequired>,
    pub lease_expires_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    op_lease: Option<mongodb::bson::Document>,
    #[serde(default)]
    pub lease_token: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    /// Confirmed pre-allocation quota refusals that scheduled another attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_quota_refusals: Option<u32>,
    #[serde(default)]
    pub retry_at: Option<DateTime>,
    pub created_at: DateTime,
    pub updated_at: DateTime,
    pub document_schema_version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepositoryAccessPin {
    pub(crate) owner: String,
    pub(crate) repository: String,
    pub(crate) commit: String,
    pub(crate) runtime_image: String,
    pub(crate) connection: layer2_core::sandbox::InitialServiceConnection,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreationWire {
    pub(crate) deployment: String,
    pub(crate) digest: String,
}

#[derive(Debug, Clone)]
pub(crate) enum CreateResult {
    Created(String),
    Existing(Box<LifecycleRecord>),
}

#[derive(Debug, Clone)]
pub(crate) struct LifecycleLease {
    pub id: String,
    pub token: String,
}

#[derive(Clone)]
pub(crate) struct MongoAgentLifecycleStore {
    pub(super) creation_writer_epoch: Option<String>,
    pub(super) creation_terminal_settlement_enabled: bool,
    pub(crate) fresh_machine_image_origin_enabled: bool,
    operations: Collection<LifecycleRecord>,
    admission_settings: Collection<mongodb::bson::Document>,
    pub(crate) global_sandbox_limit: u16,
    pub(super) released_lanes: Option<super::released_runtimes::MongoReleasedRuntimes>,
}

impl MongoAgentLifecycleStore {
    pub(crate) async fn open(database: &Database) -> Result<Self, StoreError> {
        schema::initialize_collections(database, &[COLLECTION]).await?;
        let operations = majority_collection(database, COLLECTION);
        admission::ensure_scope_index(&operations).await?;
        operations
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "owner": 1, "key": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(OWNER_KEY_INDEX.to_owned())
                            .unique(true)
                            .build(),
                    )
                    .build(),
            )
            .await
            .map_err(|error| {
                StoreError::Unavailable(format!("lifecycle operation index: {error}"))
            })?;
        operations
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "status": 1, "lease_expires_at": 1, "created_at": 1 })
                    .build(),
            )
            .await
            .map_err(driver)?;
        operations
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "status": 1, "retry_at": 1, "created_at": 1 })
                    .build(),
            )
            .await
            .map_err(driver)?;
        operations
            .create_index(
                IndexModel::builder()
                    .keys(doc! {"status":1,"creation_fence.epoch":1,"_id":1})
                    .options(
                        IndexOptions::builder()
                            .name("creation_terminal_recovery".to_owned())
                            .build(),
                    )
                    .build(),
            )
            .await
            .map_err(driver)?;
        canary_admission::ensure_admission_indexes(&operations).await?;
        Ok(Self {
            creation_writer_epoch: None,
            creation_terminal_settlement_enabled: false,
            fresh_machine_image_origin_enabled: false,
            operations,
            admission_settings: majority_collection(database, super::settings::SETTINGS),
            global_sandbox_limit: 0,
            released_lanes: None,
        })
    }

    pub(crate) fn canary_database(&self) -> Database {
        self.operations
            .client()
            .database(&self.operations.namespace().db)
    }

    /// Claim queued work or an expired worker, including legacy records whose
    /// phase-ready event incorrectly overwrote the global running status.
    pub(crate) async fn claim(&self, id: &str) -> Result<Option<LifecycleRecord>, StoreError> {
        self.claim_matching(id, doc! {
            "$or": [
                { "status": "queued", "$expr": due_or_unset("retry_at") },
                { "status": { "$in": ["running", "ready"] }, "$expr": due_or_unset("lease_expires_at") },
            ],
        }).await
    }

    pub(crate) async fn claim_connection_wait(
        &self,
        id: &str,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        self.claim_matching(
            id,
            doc! {
                "status": "waiting_for_connection", "$expr": due_or_unset("retry_at"),
            },
        )
        .await
    }

    async fn claim_matching(
        &self,
        id: &str,
        mut filter: mongodb::bson::Document,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        filter.insert("_id", id);
        filter.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        // Resolve both eligibility and the granted duration where the CAS runs.
        // A delayed request must never acquire using its sender's old clock.
        let holder = std::process::id().to_string();
        let update = vec![
            doc! { "$set": {
                "attempts": { "$add": [{ "$ifNull": ["$attempts", 0_i64] }, 1_i64] },
                "op_lease": {
                    "holder": &holder,
                    "op_fence": { "$add": [{ "$max": [
                        { "$ifNull": ["$op_lease.op_fence", 0_i64] },
                        { "$ifNull": ["$attempts", 0_i64] },
                    ] }, 1_i64] },
                },
            } },
            doc! {
                "$set": {
                    "status": "running",
                    "updated_at": "$$NOW",
                    "lease_expires_at": { "$add": ["$$NOW", LEASE.as_millis() as i64] },
                    "lease_token": { "$concat": ["claim:", &holder, ":", { "$toString": "$op_lease.op_fence" }] },
                    "connection": Bson::Null,
                    "retry_at": Bson::Null,
                },
            },
        ];
        self.operations
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .await
            .map_err(driver)
    }

    pub(crate) async fn pending(&self) -> Result<Vec<String>, StoreError> {
        self.discover(pending_filter(
            DateTime::from_system_time(SystemTime::now()),
        ))
        .await
    }

    pub(crate) async fn pending_connection_waits(&self) -> Result<Vec<String>, StoreError> {
        self.discover(
            doc! { "status": "waiting_for_connection", "$expr": due_or_unset("retry_at"),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            },
        )
        .await
    }

    async fn discover(&self, filter: mongodb::bson::Document) -> Result<Vec<String>, StoreError> {
        let mut cursor = self
            .operations
            .find(filter)
            .sort(doc! { "created_at": 1, "_id": 1 })
            .limit(DISCOVERY_BATCH as i64)
            .await
            .map_err(driver)?;
        let mut ids = Vec::new();
        while let Some(record) = cursor.try_next().await.map_err(driver)? {
            ids.push(record.id);
        }
        Ok(ids)
    }

    /// Replays compare only caller input; resolved latest image and captured
    /// capabilities are immutable admission data, not a second request.
    pub(crate) async fn replay(
        &self,
        owner: &SubjectId,
        key: &str,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        self.lookup_ingress(owner, key, request).await
    }

    pub(crate) async fn read_for_owner(
        &self,
        owner: &SubjectId,
        id: &str,
    ) -> Result<Option<LifecycleRecord>, StoreError> {
        self.operations
            .find_one(doc! { "_id": id, "owner": owner.as_str() })
            .await
            .map_err(driver)
            .and_then(|record| {
                record
                    .map(|record| {
                        schema::require_current(record.document_schema_version)?;
                        Ok(record)
                    })
                    .transpose()
            })
    }
}

#[path = "agent_lifecycle_writes.rs"]
mod writes;

#[cfg(test)]
#[path = "agent_lifecycle_lease_tests.rs"]
mod lease_tests;

#[cfg(test)]
#[path = "agent_lifecycle_progress_tests.rs"]
mod progress_tests;

impl LifecycleRecord {
    pub(crate) fn lease(&self) -> Result<LifecycleLease, StoreError> {
        Ok(LifecycleLease {
            id: self.id.clone(),
            token: self.lease_token.clone().ok_or_else(|| {
                StoreError::Malformed("claimed lifecycle has no lease token".into())
            })?,
        })
    }

    pub(crate) fn view(&self) -> AgentLifecycleOperationView {
        AgentLifecycleOperationView {
            callback_url: None,
            id: self.id.clone(),
            accepted_at: self.created_at.try_to_rfc3339_string().ok(),
            status: self.status.clone(),
            phase: self.phase.clone(),
            agent_id: self.agent_id.clone(),
            error: self.error.clone(),
            failure: self.failure.clone(),
            connection: self.connection.clone(),
            events: self
                .events
                .iter()
                .map(|event| AgentLifecycleEventView {
                    sequence: event.sequence,
                    phase: event.phase.clone(),
                    status: event.status.clone(),
                    message: event.message.clone(),
                    occurred_at: event.occurred_at.clone(),
                })
                .collect(),
        }
    }
}

fn driver(error: Error) -> StoreError {
    crate::startup::observe_mongo_request_error(&error);
    StoreError::Unavailable(format!("Agent lifecycle operation store: {error}"))
}

fn is_duplicate_key(error: &Error) -> bool {
    matches!(
        error.kind.as_ref(),
        ErrorKind::Write(WriteFailure::WriteError(write)) if write.code == 11_000
    )
}

// Expression type checks require a scalar date. Query $type/null predicates
// traverse arrays, which must not turn a malformed lease into authority.
fn due_or_unset(field: &str) -> mongodb::bson::Document {
    let path = format!("${field}");
    doc! { "$or": [
        { "$in": [{ "$type": &path }, ["missing", "null"]] },
        { "$and": [
            { "$eq": [{ "$type": &path }, "date"] },
            { "$lte": [&path, "$$NOW"] },
        ] },
    ] }
}
