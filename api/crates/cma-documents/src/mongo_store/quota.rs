//! Shared owner accounting; the immutable baseline is installed separately.
use super::MongoDocumentHooks;
use crate::document_artifacts::*;
use crate::rules::mongo_quota::{
    document_charge_probe, generation_probe, owner_admission, quota_attempt_action,
    quota_attempt_budget, quota_binding_plan, quota_observed_usage, quota_read, quota_retry_delay,
    reservation_generation_write, reservation_write, DocumentChargeObservation, DocumentChargeProbe,
    GenerationObservation, GenerationProbe, QuotaAttemptAction, QuotaAttemptError, QuotaRead,
    ReservationWrite, ReserveSource,
};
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

    // formal: core — MongoDB start_session with snapshot and Collection::find_one supply activation, owner counters, obligation and slot from one read view. quota_read and quota_observed_usage choose the snapshot and exact counters. quota_tombstone_owner runs before the obligation lookup, deletion_obligation checks its exact BSON equality, and reclaim_slot_state preserves present, missing or malformed slot evidence. | rules::mongo_quota::quota_read
    async fn read_snapshot(
        &self,
        owner: &cma_types::SubjectId,
        deletion: Option<&DocumentTombstone>,
    ) -> Result<DocumentQuotaSnapshot, DocumentError> {
        if matches!(quota_read(self.enabled, None), QuotaRead::Disabled) {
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
        let state = self
            .rows
            .find_one(doc! {"_id": STATE})
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        if !matches!(quota_read(self.enabled, Some(state.as_ref().is_some_and(ready))), QuotaRead::ReadOwner) {
            return Ok(DocumentQuotaSnapshot::NotReady);
        }
        let state = state.ok_or(DocumentError::Unavailable)?;
        self.validate_binding(&state)?;
        let hash = digest(owner.as_str().as_bytes());
        let owner = self
            .rows
            .find_one(doc! {"_id": owner_id(&hash)})
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let usage = quota_observed_usage(owner.as_ref().map(owner_usage))?;
        let reclaim_state = if let Some(deletion) = deletion {
            crate::rules::quota_tombstone_owner(&deletion.owner_hash, &hash)?;
            let obligation = super::deletion::obligation(deletion, &state)?;
            let recorded = self
                .rows
                .find_one(doc! {"_id": &obligation["_id"]})
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            crate::rules::deletion_obligation(recorded.as_ref() == Some(&obligation))?;
            let id = format!("document:{hash}:{}", deletion.receipt.id);
            let slot = self
                .rows
                .find_one(doc! {"_id": id})
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            let validated = slot
                .as_ref()
                .map(|slot| validate_row(slot, "document"))
                .transpose()
                .map(|slot| slot.is_some());
            Some(crate::rules::reclaim_slot_state(validated)?)
        } else {
            None
        };
        Ok(DocumentQuotaSnapshot::Ready {
            usage,
            limits: self.limits,
            reclaim_state,
        })
    }

    // formal: core — BSON Document::contains_key and generation_enabled observe stored configuration. quota_binding_plan selects the configured namespace and the generation mode. Binding::read checks the selected BSON evidence. | rules::mongo_quota::quota_binding_plan
    fn validate_binding(&self, state: &Document) -> Result<bool, DocumentError> {
        let plan = quota_binding_plan(
            self.generation_writes,
            state.contains_key("storage_namespace_sha256"),
            state.contains_key("source_generations"),
            state.get_bool("source_generations").ok(),
            self.storage_namespace.as_deref(),
        )?;
        if let Some(namespace) = plan.namespace {
            super::reclamation_binding::Binding::read(state, namespace)?;
        }
        Ok(plan.generation_writes)
    }

    // formal: core — MongoDB ClientSession and MongoDocumentHooks::commit_guarded supply transaction and error-label results, while Tokio sleeps for quota_retry_delay between attempts bounded by quota_attempt_budget. activation and quota_attempt_action select refusal, abort and retry. | rules::mongo_quota::quota_attempt_action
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
        let budget = quota_attempt_budget();
        for attempt in 0..budget.attempts {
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
            let observation = match outcome {
                Ok(fence) => match self.hooks.commit_guarded(&mut session).await {
                    Ok(()) => return Ok(fence),
                    Err(error) => QuotaAttemptError::Commit {
                        retryable: retryable(&error),
                        unknown: error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT),
                    },
                },
                Err(QuotaError::Domain(error)) => QuotaAttemptError::BodyDomain(error),
                Err(QuotaError::Driver(error)) => QuotaAttemptError::BodyDriver { retryable: retryable(&error) },
            };
            match quota_attempt_action(observation) {
                QuotaAttemptAction::AbortAndRetry => {}
                QuotaAttemptAction::AbortAndReturn(error) => {
                    let _ = self.hooks.abort_guarded(&mut session).await;
                    return Err(error);
                }
                QuotaAttemptAction::Return(error) => return Err(error),
            }
            let _ = self.hooks.abort_guarded(&mut session).await;
            tokio::time::sleep(Duration::from_millis(quota_retry_delay(attempt))).await;
        }
        Err(budget.exhausted)
    }

    // formal: core — MongoDB find_one, upsert and insert supply actual state and write outcomes within one session. generation_probe and document_charge_probe choose their own reads. reservation_generation_write and reservation_write reject skipped required reads. owner_admission fixes the source identity and owner increment. | rules::mongo_quota::reservation_write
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
        crate::rules::mongo_write::ready_ledger(ready(&state))?;
        let enabled = self.validate_binding(&state)?;
        let stored = match generation_probe(enabled) {
            GenerationProbe::Read => GenerationObservation::Read(generation_enabled(&state)),
            GenerationProbe::Skip => GenerationObservation::Skipped,
        };
        if reservation_generation_write(enabled, stored)? {
            self.rows
                .update_one(
                    doc! { "_id": STATE, "phase": "ready" },
                    doc! { "$set": { "source_generations": true } },
                )
                .session(&mut *session)
                .await?;
        }
        let admission = owner_admission(source);
        let owner_id = owner_id(admission.owner);
        let [documents, bytes, objects] = admission.initial_usage;
        self.rows.update_one(doc! {"_id": &owner_id}, doc! {
            "$inc": {"fence": admission.fence_increment},
            "$setOnInsert": {"document_schema_version": admission.schema, "kind": "owner", "documents": documents, "bytes": bytes, "objects": objects}
        }).upsert(true).session(&mut *session).await?;
        let owner = self
            .rows
            .find_one(doc! {"_id": &owner_id})
            .session(&mut *session)
            .await?
            .ok_or(DocumentError::Corrupt)?;
        let usage = owner_usage(&owner)?;
        let deleted = self.rows.find_one(doc! {"_id": super::deletion::obligation_id(admission.owner, admission.document)})
            .session(&mut *session).await?.is_some();
        crate::rules::permit_charge(deleted)?;
        let object = object_row(source)?;
        let existing = self
            .rows
            .find_one(doc! {"_id": object.get_str("_id").map_err(|_| DocumentError::Corrupt)?})
            .session(&mut *session)
            .await?;
        let object_charge = existing.map(|row| row == object);
        let document = document_row(source);
        let document_charge = match document_charge_probe(object_charge) {
            DocumentChargeProbe::Read => DocumentChargeObservation::Read(
                self.rows
                    .find_one(
                        doc! {"_id": document.get_str("_id").map_err(|_| DocumentError::Corrupt)?},
                    )
                    .session(&mut *session)
                    .await?
                    .map(|row| row == document),
            ),
            DocumentChargeProbe::Skip => DocumentChargeObservation::Skipped,
        };
        let write = reservation_write(
            deleted, object_charge, document_charge, usage, self.limits, source, enabled,
        )?;
        let reserve = match write {
            ReservationWrite::Existing(reserve) => reserve,
            ReservationWrite::New { insert_document, open_slot, debit, reserve } => {
                if insert_document {
                    self.rows.insert_one(&document).session(&mut *session).await?;
                }
                if open_slot {
                    super::reclamation_slots::open(&self.rows, source, session).await?;
                }
                self.rows.insert_one(&object).session(&mut *session).await?;
                let [documents, bytes, objects] = debit;
                self.rows.update_one(doc! {"_id": &owner_id}, doc! {"$inc": {
                    "documents": documents as i64, "bytes": bytes as i64, "objects": objects as i64,
                }}).session(&mut *session).await?;
                reserve
            }
        };
        self.reserve_authority(source, reserve, session).await
    }

    // formal: no decision — Project the optional validated fence from the reservation adapter using DocumentSourceFence::new.
    async fn reserve_authority(
        &self,
        source: &DocumentSourceReservation,
        plan: ReserveSource,
        session: &mut ClientSession,
    ) -> Result<Option<DocumentSourceFence>, QuotaError> {
        super::object_reservations::reserve(&self.rows, source, plan.already_charged, plan.generations, session)
            .await?
            .map(|authority| DocumentSourceFence::new(authority.generation, authority.reservation))
            .transpose()
            .map_err(QuotaError::from)
    }
}

#[async_trait::async_trait]
impl DocumentQuotaStore for MongoDocumentQuotaStore {
    // formal: blocked — tokio::time::timeout supplies the quota snapshot deadline outcome.
    async fn snapshot(
        &self,
        owner: &cma_types::SubjectId,
        deletion: Option<&DocumentTombstone>,
    ) -> Result<DocumentQuotaSnapshot, DocumentError> {
        tokio::time::timeout(IO, self.read_snapshot(owner, deletion))
            .await
            .map_err(|_| DocumentError::Unavailable)?
    }
    // formal: no decision — Forward reserve_source and discard the optional fence.
    async fn reserve(&self, source: &DocumentSourceReservation) -> Result<(), DocumentError> {
        self.reserve_source(source).await.map(|_| ())
    }
    // formal: blocked — tokio::time::timeout supplies the reservation deadline outcome after checked_source validates the source.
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

// formal: blocked — BSON Document::contains_key and get_bool distinguish absent and malformed flags for generation_flag.
pub(super) fn generation_enabled(state: &Document) -> Result<bool, DocumentError> {
    crate::rules::generation_flag(
        state.contains_key("source_generations"),
        state.get_bool("source_generations").ok(),
    )
}

// formal: blocked — BSON Document::get_i64 and get_str supply the seven activation fields to checked_activation.
pub(super) fn ready(state: &Document) -> bool {
    crate::rules::checked_activation(
        state.get_i64("document_schema_version").ok(),
        state.get_str("kind").ok(),
        state.get_str("phase").ok(),
        state.get_str("inventory_sha256").ok(),
        state.get_str("activation_id").ok(),
        state.get_i64("baseline_rows").ok(),
        state.get_i64("next_row").ok(),
    )
}
// formal: blocked — BSON Document::get_i64 and get_str supply the persisted version and type tag to row_kind.
pub(super) fn validate_row(row: &Document, kind: &str) -> Result<(), DocumentError> {
    crate::rules::row_kind(
        row.get_i64("document_schema_version").ok(),
        row.get_str("kind").ok(),
        kind,
    )
}
// formal: blocked — BSON Document::get_i64 supplies the three counters and version, and get_str supplies the kind for checked_usage.
fn owner_usage(row: &Document) -> Result<[u64; 3], DocumentError> {
    crate::rules::checked_usage(
        row.get_i64("document_schema_version").ok(),
        row.get_str("kind").ok(),
        row.get_i64("documents").ok(),
        row.get_i64("bytes").ok(),
        row.get_i64("objects").ok(),
    )
}
// formal: blocked — BSON Document::get_i64 supplies the optional typed counter to counter.
pub(super) fn number(row: &Document, key: &str) -> Result<u64, DocumentError> {
    crate::rules::counter(row.get_i64(key).ok())
}
// formal: no decision — Format the ledger owner key.
pub(super) fn owner_id(hash: &str) -> String {
    format!("owner:{hash}")
}
// formal: no decision — Build the document charge row from the reservation.
pub(super) fn document_row(source: &DocumentSourceReservation) -> Document {
    let identity = owner_admission(source);
    document_charge_row(identity.owner, identity.document)
}

// formal: no decision — Format the supplied owner and document as the slot key.
pub(super) fn document_charge_row(owner: &str, document: &str) -> Document {
    doc! {"_id": document_charge_id(owner, document), "document_schema_version": 1_i64, "kind": "document"}
}

// formal: no decision — Format the exact owner and document key for the ledger codec.
pub(super) fn document_charge_id(owner: &str, document: &str) -> String {
    format!("document:{owner}:{document}")
}
// formal: blocked — The BSON doc macro encodes the identity from owner_admission and the byte count that checked_source bounds.
pub(super) fn object_row(source: &DocumentSourceReservation) -> Result<Document, DocumentError> {
    source.validate()?;
    let identity = owner_admission(source);
    Ok(
        doc! {"_id": format!("object:{}:{}:{}", identity.owner, identity.document, identity.digest),
        "document_schema_version": 1_i64, "kind": "object", "bytes": source.bytes as i64},
    )
}
// formal: no decision — Format the source range for the document.
pub(super) fn object_range(source: &DocumentSourceReservation) -> Document {
    let prefix = format!("object:{}:{}:", source.owner_hash, source.document_id);
    doc! { "_id": { "$gte": &prefix, "$lt": format!("{prefix}g") }, "kind": "object" }
}

// formal: blocked — BSON Document::get_str supplies the encoded charge identity and str::split supplies up to five colon-delimited fields to charge_parts. charge_row uses Document equality to check the reconstructed row.
pub(super) fn source_from_charge(
    row: &Document,
) -> Result<DocumentSourceReservation, DocumentError> {
    let key = row.get_str("_id").map_err(|_| DocumentError::Corrupt)?;
    let mut parts = key.split(':');
    let (owner, document, digest) = crate::rules::charge_parts([
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ])?;
    let source = DocumentSourceReservation {
        owner_hash: owner.to_owned(),
        document_id: document.to_owned(),
        sha256: digest.to_owned(),
        bytes: number(row, "bytes")?,
    };
    crate::rules::charge_row(object_row(&source)? == *row)?;
    Ok(source)
}

// formal: no decision — Translate the driver failure into the storage unavailable refusal.
pub(super) fn unavailable(_: mongodb::error::Error) -> DocumentError {
    DocumentError::Unavailable
}
// formal: blocked — mongodb::error::Error::contains_label reads the transient label and WriteFailure::WriteError supplies the numeric code to quota_retryable.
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
    // formal: blocked — MongoDB Collection::find_one and BSON Document getters supply the activation and counters to baseline_cli_status. serde_json::json encodes its exact status.
    pub async fn cli_status(&self, dry_run: bool) -> Result<serde_json::Value, &'static str> {
        let state = self
            .rows
            .find_one(doc! {"_id": STATE})
            .max_time(IO)
            .await
            .map_err(|_| "quota status unavailable")?;
        use crate::rules::BaselineCliStatus;
        let observed = if let Some(state) = state.as_ref() {
            validate_row(state, "activation").map_err(|_| "unsupported quota status")?;
            Some((
                state.get_str("phase").ok(),
                state.get_i64("next_row").ok(),
                state.get_i64("baseline_rows").ok(),
            ))
        } else {
            None
        };
        match crate::rules::baseline_cli_status(observed, dry_run)? {
            BaselineCliStatus::Unprepared { dry_run } => {
                Ok(serde_json::json!({"phase": "unprepared", "dry_run": dry_run}))
            }
            BaselineCliStatus::Prepared {
                phase,
                dry_run,
                installed_rows,
                baseline_rows,
            } => Ok(serde_json::json!({"phase": phase, "dry_run": dry_run,
                    "installed_rows": installed_rows, "baseline_rows": baseline_rows})),
        }
    }
}
