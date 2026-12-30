//! Shared owner accounting; the immutable baseline is installed separately.
use super::MongoDocumentHooks;
use crate::document_artifacts::*;
use mongodb::{
    bson::{doc, Document},
    options::{ReadConcern, WriteConcern},
    Client, ClientSession, Collection, Database,
};
use std::{sync::Arc, time::Duration};

pub const QUOTA_COLLECTION: &str = "cma_document_quotas";
pub const IO: Duration = Duration::from_secs(3);
pub(super) const STATE: &str = "activation";

pub struct MongoDocumentQuotaStore {
    hooks: Arc<dyn MongoDocumentHooks>,
    pub(super) rows: Collection<Document>,
    client: Client,
    enabled: bool,
    require_ready: bool,
    generation_writes: bool,
    storage_namespace: Option<String>,
    limits: [u64; 3],
}
impl MongoDocumentQuotaStore {
    // formal: no decision — Construct the supplied ports and their initial settings.
    pub fn new(database: &Database, enabled: bool, hooks: Arc<dyn MongoDocumentHooks>) -> Self {
        Self {
            hooks,
            rows: database.collection_with_options(
                QUOTA_COLLECTION,
                mongodb::options::CollectionOptions::builder()
                    .read_concern(ReadConcern::majority())
                    .write_concern(WriteConcern::majority())
                    .build(),
            ),
            client: database.client().clone(),
            enabled,
            require_ready: false,
            generation_writes: false,
            storage_namespace: None,
            limits: [
                OWNER_DOCUMENT_LIMIT,
                OWNER_DOCUMENT_BYTES,
                OWNER_DOCUMENT_OBJECT_LIMIT,
            ],
        }
    }

    // formal: no decision — Set the baseline requirement.
    pub(super) fn with_required_baseline(mut self, required: bool) -> Self {
        self.require_ready = required;
        self
    }

    // formal: no decision — Set the generation-write option.
    pub(super) fn with_generation_writes(mut self, enabled: bool) -> Self {
        self.generation_writes = enabled;
        self
    }

    // formal: no decision — Set the configured storage namespace.
    pub(super) fn with_storage_namespace(mut self, namespace: Option<String>) -> Self {
        self.storage_namespace = namespace;
        self
    }

    // formal: blocked — Read quota and reclaim state from the same snapshot.
    async fn read_snapshot(
        &self,
        owner: &cma_types::SubjectId,
        deletion: Option<&DocumentTombstone>,
    ) -> Result<DocumentQuotaSnapshot, DocumentError> {
        if !self.enabled {
            return Ok(DocumentQuotaSnapshot::Disabled);
        }
        // Check the activation, owner counters and optional deletion in one
        // snapshot so reclaim cannot produce mixed pre/post-refund data.
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let Some(state) = self
            .rows
            .find_one(doc! {"_id": STATE})
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .filter(ready)
        else {
            return Ok(DocumentQuotaSnapshot::NotReady);
        };
        self.validate_binding(&state)?;
        let hash = digest(owner.as_str().as_bytes());
        let owner = self
            .rows
            .find_one(doc! {"_id": owner_id(&hash)})
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let usage = match owner {
            Some(owner) => owner_usage(&owner)?,
            None => [0; 3],
        };
        let reclaim_state = if let Some(deletion) = deletion {
            if deletion.owner_hash != hash {
                return Err(DocumentError::NotFound);
            }
            let obligation = super::deletion::obligation(deletion, &state)?;
            let recorded = self
                .rows
                .find_one(doc! {"_id": &obligation["_id"]})
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            if recorded.as_ref() != Some(&obligation) {
                return Err(DocumentError::Unavailable);
            }
            let id = format!("document:{hash}:{}", deletion.receipt.id);
            let slot = self
                .rows
                .find_one(doc! {"_id": id})
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            Some(match slot {
                Some(slot) => {
                    validate_row(&slot, "document")?;
                    DocumentReclaimState::Pending
                }
                None => DocumentReclaimState::Released,
            })
        } else {
            None
        };
        Ok(DocumentQuotaSnapshot::Ready {
            usage,
            limits: self.limits,
            reclaim_state,
        })
    }

    // formal: blocked — Require the storage namespace to match the active inventory.
    fn validate_binding(&self, state: &Document) -> Result<bool, DocumentError> {
        let stored = self.generation_writes || generation_enabled(state)?;
        let (enabled, bind) = crate::rules::binding_policy(
            self.generation_writes,
            stored,
            state.contains_key("storage_namespace_sha256"),
        );
        if bind {
            super::reclamation_binding::Binding::read(
                state,
                self.storage_namespace
                    .as_deref()
                    .ok_or(DocumentError::Unavailable)?,
            )?;
        }
        Ok(enabled)
    }

    // formal: blocked — Select the quota gate and retry bounded transactions.
    async fn reserve_bounded(
        &self,
        source: &DocumentSourceReservation,
    ) -> Result<Option<DocumentSourceFence>, DocumentError> {
        let state = self
            .rows
            .find_one(doc! {"_id": STATE})
            .max_time(IO)
            .await
            .map_err(unavailable)?;
        if !crate::rules::activation(
            self.enabled,
            self.require_ready,
            self.generation_writes,
            state.as_ref().map(ready),
        )? {
            return Ok(None);
        }
        for attempt in 0..32 {
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            session
                .start_transaction()
                .read_concern(ReadConcern::snapshot())
                .write_concern(WriteConcern::majority())
                .max_commit_time(IO)
                .await
                .map_err(unavailable)?;
            let outcome = match self.hooks.open_barrier(&mut session).await {
                Ok(()) => self.reserve_transaction(source, &mut session).await,
                Err(error) => Err(QuotaError::Driver(error)),
            };
            match outcome {
                Ok(fence) => match self.hooks.commit_guarded(&mut session).await {
                    Ok(()) => return Ok(fence),
                    Err(error)
                        if crate::rules::retry_commit(
                            retryable(&error),
                            error.contains_label("UnknownTransactionCommitResult"),
                        ) => {}
                    Err(_) => return Err(DocumentError::Unavailable),
                },
                Err(QuotaError::Domain(error)) => {
                    let _ = self.hooks.abort_guarded(&mut session).await;
                    return Err(error);
                }
                Err(QuotaError::Driver(error)) if retryable(&error) => {}
                Err(_) => {
                    let _ = self.hooks.abort_guarded(&mut session).await;
                    return Err(DocumentError::Unavailable);
                }
            }
            let _ = self.hooks.abort_guarded(&mut session).await;
            tokio::time::sleep(Duration::from_millis((attempt + 1).min(16))).await;
        }
        Err(DocumentError::Unavailable)
    }

    // formal: blocked — Resolve existing charges before applying the ordered reservation plan.
    async fn reserve_transaction(
        &self,
        source: &DocumentSourceReservation,
        session: &mut ClientSession,
    ) -> Result<Option<DocumentSourceFence>, QuotaError> {
        let state = self
            .rows
            .find_one(doc! { "_id": STATE })
            .session(&mut *session)
            .await?
            .ok_or(DocumentError::Unavailable)?;
        if !ready(&state) {
            return Err(DocumentError::Unavailable.into());
        }
        let enabled = self.validate_binding(&state)?;
        if enabled && !generation_enabled(&state)? {
            self.rows
                .update_one(
                    doc! { "_id": STATE, "phase": "ready" },
                    doc! { "$set": { "source_generations": true } },
                )
                .session(&mut *session)
                .await?;
        }
        let owner_id = owner_id(&source.owner_hash);
        self.rows.update_one(doc! {"_id": &owner_id}, doc! {
            "$inc": {"fence": 1_i64},
            "$setOnInsert": {"document_schema_version": 1_i64, "kind": "owner", "documents": 0_i64, "bytes": 0_i64, "objects": 0_i64}
        }).upsert(true).session(&mut *session).await?;
        let owner = self
            .rows
            .find_one(doc! {"_id": &owner_id})
            .session(&mut *session)
            .await?
            .ok_or(DocumentError::Corrupt)?;
        let usage = owner_usage(&owner)?;
        let deleted = self.rows.find_one(doc! {"_id": super::deletion::obligation_id(&source.owner_hash, &source.document_id)})
            .session(&mut *session).await?.is_some();
        crate::rules::permit_charge(deleted)?;
        let object = object_row(source)?;
        let existing = self
            .rows
            .find_one(doc! {"_id": object.get_str("_id").map_err(|_| DocumentError::Corrupt)?})
            .session(&mut *session)
            .await?;
        if crate::rules::existing_charge(existing.map(|row| row == object))? {
            return self.reserve_authority(source, true, enabled, session).await;
        }
        let document = document_row(source);
        let existing = self
            .rows
            .find_one(doc! {"_id": document.get_str("_id").map_err(|_| DocumentError::Corrupt)?})
            .session(&mut *session)
            .await?;
        let new_document = !crate::rules::existing_charge(existing.map(|row| row == document))?;
        use crate::rules::ChargeEffect::*;
        let plan =
            crate::rules::charge_plan(usage, self.limits, new_document, source.bytes, enabled)?;
        for effect in plan {
            match effect {
                Skip => {}
                InsertDocument => {
                    self.rows
                        .insert_one(&document)
                        .session(&mut *session)
                        .await?;
                }
                OpenSlot => super::reclamation_slots::open(&self.rows, source, session).await?,
                InsertObject => {
                    self.rows.insert_one(&object).session(&mut *session).await?;
                }
                ChargeOwner {
                    documents,
                    bytes,
                    objects,
                } => {
                    self.rows.update_one(doc! {"_id": &owner_id}, doc! {"$inc": {
                        "documents": documents as i64, "bytes": bytes as i64, "objects": objects as i64,
                    }}).session(&mut *session).await?;
                }
                ReserveAuthority { generations } => {
                    return self
                        .reserve_authority(source, false, generations, session)
                        .await;
                }
            }
        }
        Err(DocumentError::Corrupt.into())
    }

    // formal: blocked — Reserve the current source authority and validate its fence.
    async fn reserve_authority(
        &self,
        source: &DocumentSourceReservation,
        charged: bool,
        enabled: bool,
        session: &mut ClientSession,
    ) -> Result<Option<DocumentSourceFence>, QuotaError> {
        super::object_reservations::reserve(&self.rows, source, charged, enabled, session)
            .await?
            .map(|authority| DocumentSourceFence::new(authority.generation, authority.reservation))
            .transpose()
            .map_err(QuotaError::from)
    }
}

#[async_trait::async_trait]
impl DocumentQuotaStore for MongoDocumentQuotaStore {
    // formal: blocked — Apply the deadline to the quota snapshot.
    async fn snapshot(
        &self,
        owner: &cma_types::SubjectId,
        deletion: Option<&DocumentTombstone>,
    ) -> Result<DocumentQuotaSnapshot, DocumentError> {
        tokio::time::timeout(IO, self.read_snapshot(owner, deletion))
            .await
            .map_err(|_| DocumentError::Unavailable)?
    }
    // formal: blocked — Resolve the current reservation and apply the storage generation policy.
    async fn reserve(&self, source: &DocumentSourceReservation) -> Result<(), DocumentError> {
        self.reserve_source(source).await.map(|_| ())
    }
    // formal: blocked — Validate and reserve a source within the configured deadline.
    async fn reserve_source(
        &self,
        source: &DocumentSourceReservation,
    ) -> Result<Option<DocumentSourceFence>, DocumentError> {
        source.validate()?;
        tokio::time::timeout(IO, self.reserve_bounded(source))
            .await
            .map_err(|_| DocumentError::Unavailable)?
    }
}

// formal: blocked — Interpret the optional activation flag and reject a malformed value.
pub(super) fn generation_enabled(state: &Document) -> Result<bool, DocumentError> {
    crate::rules::generation_flag(
        state.contains_key("source_generations"),
        state.get_bool("source_generations").ok(),
    )
}

// formal: blocked — Check the complete installed inventory and activation state.
pub(super) fn ready(state: &Document) -> bool {
    validate_row(state, "activation").is_ok()
        && state.get_str("phase").ok() == Some("ready")
        && state.get_str("inventory_sha256").is_ok_and(valid_digest)
        && state
            .get_str("activation_id")
            .is_ok_and(super::quota_baseline::valid_activation)
        && crate::rules::baseline_imported(
            state.get_i64("baseline_rows").ok(),
            state.get_i64("next_row").ok(),
        )
}
// formal: blocked — Check the schema version and row kind.
pub(super) fn validate_row(row: &Document, kind: &str) -> Result<(), DocumentError> {
    crate::rules::row_kind(
        row.get_i64("document_schema_version").ok(),
        row.get_str("kind").ok(),
        kind,
    )
}
// formal: blocked — Decode the three bounded owner counters.
fn owner_usage(row: &Document) -> Result<[u64; 3], DocumentError> {
    validate_row(row, "owner")?;
    crate::rules::owner_counters(
        row.get_i64("documents").ok(),
        row.get_i64("bytes").ok(),
        row.get_i64("objects").ok(),
    )
}
// formal: blocked — Reject missing, mistyped and negative stored counters.
pub(super) fn number(row: &Document, key: &str) -> Result<u64, DocumentError> {
    crate::rules::counter(row.get_i64(key).ok())
}
// formal: no decision — Format the ledger owner key.
pub(super) fn owner_id(hash: &str) -> String {
    format!("owner:{hash}")
}
// formal: no decision — Build the document charge row from the reservation.
pub(super) fn document_row(source: &DocumentSourceReservation) -> Document {
    doc! {"_id": format!("document:{}:{}", source.owner_hash, source.document_id), "document_schema_version": 1_i64, "kind": "document"}
}
// formal: blocked — Validate the source before constructing the charge row.
pub(super) fn object_row(source: &DocumentSourceReservation) -> Result<Document, DocumentError> {
    source.validate()?;
    Ok(
        doc! {"_id": format!("object:{}:{}:{}", source.owner_hash, source.document_id, source.sha256),
        "document_schema_version": 1_i64, "kind": "object", "bytes": source.bytes as i64},
    )
}
// formal: no decision — Format the source range for the document.
pub(super) fn object_range(source: &DocumentSourceReservation) -> Document {
    let prefix = format!("object:{}:{}:", source.owner_hash, source.document_id);
    doc! { "_id": { "$gte": &prefix, "$lt": format!("{prefix}g") }, "kind": "object" }
}

// formal: blocked — Reconstruct and validate the charged source identity.
pub(super) fn source_from_charge(
    row: &Document,
) -> Result<DocumentSourceReservation, DocumentError> {
    let key = row.get_str("_id").map_err(|_| DocumentError::Corrupt)?;
    let mut parts = key.split(':');
    let (Some("object"), Some(owner), Some(document), Some(digest), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err(DocumentError::Corrupt);
    };
    let source = DocumentSourceReservation {
        owner_hash: owner.to_owned(),
        document_id: document.to_owned(),
        sha256: digest.to_owned(),
        bytes: number(row, "bytes")?,
    };
    if object_row(&source)? != *row {
        return Err(DocumentError::Corrupt);
    }
    Ok(source)
}

// formal: no decision — Translate the driver failure into the storage unavailable refusal.
pub(super) fn unavailable(_: mongodb::error::Error) -> DocumentError {
    DocumentError::Unavailable
}
// formal: blocked — Classify driver errors for the quota retry path.
fn retryable(error: &mongodb::error::Error) -> bool {
    let write_code = match error.kind.as_ref() {
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(e)) => {
            Some(e.code)
        }
        _ => None,
    };
    crate::rules::quota_retryable(
        error.contains_label("TransientTransactionError"),
        write_code,
    )
}
pub(super) enum QuotaError {
    Domain(DocumentError),
    Driver(mongodb::error::Error),
}
impl From<DocumentError> for QuotaError {
    // formal: no decision — Wrap the supplied value in its corresponding error or recipient type.
    fn from(error: DocumentError) -> Self {
        Self::Domain(error)
    }
}
impl From<mongodb::error::Error> for QuotaError {
    // formal: no decision — Wrap the supplied value in its corresponding error or recipient type.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

#[cfg(test)]
#[path = "quota_mongo_tests.rs"]
mod tests;

impl MongoDocumentQuotaStore {
    // formal: blocked — Validate activation and project the current installation status.
    pub async fn cli_status(&self, dry_run: bool) -> Result<serde_json::Value, &'static str> {
        let state = self
            .rows
            .find_one(doc! {"_id": STATE})
            .max_time(IO)
            .await
            .map_err(|_| "quota status unavailable")?;
        match state {
            None => Ok(serde_json::json!({"phase": "unprepared", "dry_run": dry_run})),
            Some(state) => {
                validate_row(&state, "activation").map_err(|_| "unsupported quota status")?;
                let phase = state
                    .get_str("phase")
                    .map_err(|_| "unsupported quota phase")?;
                if !matches!(phase, "preparing" | "ready") {
                    return Err("unsupported quota phase");
                }
                Ok(serde_json::json!({"phase": phase, "dry_run": dry_run,
                "installed_rows": state.get_i64("next_row").unwrap_or(0),
                "baseline_rows": state.get_i64("baseline_rows").unwrap_or(0)}))
            }
        }
    }
}
