//! Measured completeness rebuilds over retained manifest and head records.
use super::{measured::MeasuredStatementInput, CompletenessStorage, MinuteOutcome};
use crate::{
    allocated_inventory::INVENTORY,
    allocated_project::EVIDENCE,
    allocated_project::{ProjectError, ProjectionTransaction},
    allocated_stream_records::{decode, encode, hash, number, ResourceSnapshot},
    completeness_contract::Basis,
    completeness_publication_rules::{completeness_retained_digest, CompletenessBindings},
    measured_completeness_rules::{
        measured_manifest_scope, measured_rebuild_coordinate, measured_rebuild_due,
        measured_rebuild_head, measured_rebuild_key, measured_rebuild_scan,
        measured_rebuild_stored_key, measured_rebuild_write, measured_record_ready,
        measured_refresh_wait, MeasuredHead, MeasuredManifestScope, MeasuredRebuildCoordinate,
        MeasuredRebuildScope, MeasuredRebuildWrite, MeasuredRecordRead,
    },
    measured_export_keys as keys,
    measured_export_records::{FactHead, MeasuredStream},
    sandbox_metrics::Binding,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    ClientSession,
};
use serde::de::DeserializeOwned;

pub struct DueMeasuredRebuild {
    pub source: String,
    pub minute: u64,
    id: Document,
}

pub struct RetainedMeasuredManifest<'a> {
    pub version: u8,
    pub hold: Option<&'a str>,
    pub stream: &'a MeasuredStream,
    pub input: MeasuredStatementInput<'a>,
}

// formal: no decision — Borrow the stored runtime and Home coordinates.
fn rebuild_bindings(value: &ResourceSnapshot) -> CompletenessBindings<'_> {
    CompletenessBindings {
        compute: value.runtime_id.as_deref(),
        compute_generation: value.runtime_generation,
        home: value.home_id.as_deref(),
        home_generation: value.home_generation.as_deref(),
    }
}

// formal: no decision — Borrow the stored fact and event identity fields.
fn rebuild_head(value: &FactHead<ResourceSnapshot>) -> MeasuredHead<'_> {
    MeasuredHead {
        fact_id: &value.fact_id,
        revision: value.revision,
        event: &value.event_id,
        digest: &value.digest,
        evidence: &value.evidence_id,
        input_digest: &value.input_digest,
        resource: rebuild_bindings(&value.resource),
    }
}

const REBUILD_KEY: &str = "usage_completeness_rebuild_v1";

// formal: core — Pass the existing namespace digest, source and minute to the exact queue key formatter. | measured_completeness_rules::measured_rebuild_key
fn rebuild_key_text(namespace: &str, source: &str, minute: u64) -> String {
    measured_rebuild_key(&hash(namespace.as_bytes()), source, minute)
}

impl<T: ProjectionTransaction> CompletenessStorage<'_, T> {
    // formal: core — Use the original session for the selected rebuild queue write. | measured_completeness_rules::measured_rebuild_write
    pub async fn record_measured_completeness(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        minute: u64,
        head: &FactHead<ResourceSnapshot>,
        outcome: MinuteOutcome,
    ) -> Result<(), ProjectError<T::FenceError>> {
        use ProjectError::{Corrupt, Driver};
        self.record_outcome(
            session,
            &stream.source_stream,
            minute,
            Basis::Measured,
            outcome,
        )
        .await?;
        let id =
            doc! {REBUILD_KEY: rebuild_key_text(&stream.namespace, &stream.source_stream, minute)};
        let collection = self.io.collection(INVENTORY);
        if let MeasuredRebuildWrite::Upsert { delay_ms } = measured_rebuild_write(outcome) {
            let stored_minute = number(minute).map_err(|_| Corrupt)?;
            let stored_head = encode(head).map_err(|_| Corrupt)?;
            let (due, overflowed) =
                measured_rebuild_due(DateTime::now().timestamp_millis(), delay_ms);
            debug_assert!(!overflowed, "attempt to add with overflow");
            collection
                .update_one(
                    doc! {"_id":&id},
                    doc! {"$set":{"document_schema_version":1_i64,"source":&stream.source_stream,
                    "minute":stored_minute,"head":stored_head,"due_at":DateTime::from_millis(due)}},
                )
                .upsert(true)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        } else {
            collection
                .delete_one(doc! {"_id":id})
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        }
        Ok(())
    }

    // formal: core — Read one due row and check its actual source and minute. | measured_completeness_rules::measured_rebuild_coordinate
    pub async fn next_due_measured_rebuild(
        &self,
        enabled: bool,
        unavailable: fn() -> T::FenceError,
        corrupt: fn() -> T::FenceError,
    ) -> Result<Option<DueMeasuredRebuild>, ProjectError<T::FenceError>> {
        use ProjectError::{Driver, Fence};
        let Some(scan) = measured_rebuild_scan(enabled) else {
            return Ok(None);
        };
        let namespace_digest = hash(self.namespace.as_bytes());
        let prefix = format!("{namespace_digest}{}", scan.lower_suffix);
        let upper = format!("{namespace_digest}{}", scan.upper_suffix);
        let Some(row) = self
            .io
            .collection(INVENTORY)
            .find_one(doc! {
                "_id": {
                    "$gte": {REBUILD_KEY:prefix},
                    "$lt": {REBUILD_KEY:upper},
                },
                "due_at":{"$lte":DateTime::now()},
            })
            .sort(doc! {"_id":1})
            .await
            .map_err(Driver)?
        else {
            return Ok(None);
        };
        let (source, minute) = match measured_rebuild_coordinate(
            row.get_str("source").ok(),
            row.get_i64("minute").ok(),
        ) {
            MeasuredRebuildCoordinate::Ready { source, minute } => (source, minute),
            MeasuredRebuildCoordinate::Unavailable => return Err(Fence(unavailable())),
            MeasuredRebuildCoordinate::Corrupt => return Err(Fence(corrupt())),
        };
        let expected = rebuild_key_text(self.namespace, source, minute);
        let id = row.get_document("_id").map_err(|_| Fence(corrupt()))?;
        if !measured_rebuild_stored_key(id.len(), id.get_str(REBUILD_KEY).ok(), &expected) {
            return Err(Fence(corrupt()));
        }
        Ok(Some(DueMeasuredRebuild {
            source: source.to_owned(),
            minute,
            id: id.clone(),
        }))
    }

    // formal: core — Use the original MongoDB clock to set the contention deadline. | measured_completeness_rules::measured_rebuild_due
    pub async fn defer_measured_rebuild(
        &self,
        target: &DueMeasuredRebuild,
    ) -> Result<(), ProjectError<T::FenceError>> {
        let filter = doc! {"_id":&target.id, "due_at":{"$lte":DateTime::now()}};
        let (due, overflowed) = measured_rebuild_due(DateTime::now().timestamp_millis(), 30_000);
        debug_assert!(!overflowed, "attempt to add with overflow");
        self.io
            .collection(INVENTORY)
            .update_one(filter, doc! {"$set":{"due_at":DateTime::from_millis(due)}})
            .await
            .map_err(ProjectError::Driver)?;
        Ok(())
    }

    // formal: core — Use both actual persisted heads to validate retained rebuild custody in the existing session. | measured_completeness_rules::measured_rebuild_head
    pub async fn rebuild_measured_in<M: DeserializeOwned + Send + Sync>(
        &self,
        session: &mut ClientSession,
        stream: &MeasuredStream,
        minute: u64,
        retained_fields: impl for<'a> Fn(&'a M) -> RetainedMeasuredManifest<'a> + Sync,
        binding_segments: impl Fn(&M) -> Vec<Binding> + Sync,
        corrupt: fn() -> T::FenceError,
    ) -> Result<(), ProjectError<T::FenceError>> {
        use ProjectError::{Driver, Fence};
        let id =
            doc! {REBUILD_KEY: rebuild_key_text(&stream.namespace, &stream.source_stream, minute)};
        let Some(rebuild) = self
            .io
            .collection(INVENTORY)
            .find_one(doc! {"_id":&id})
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(());
        };
        let queued: FactHead<ResourceSnapshot> = mongodb::bson::deserialize_from_bson(
            rebuild
                .get("head")
                .cloned()
                .ok_or_else(|| Fence(corrupt()))?,
        )
        .map_err(|_| Fence(corrupt()))?;
        let head: FactHead<ResourceSnapshot> = self
            .io
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&keys::head(&stream.id,minute))})
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .as_ref()
            .map(decode)
            .transpose()
            .map_err(|_| ProjectError::Corrupt)?
            .ok_or_else(|| Fence(corrupt()))?;
        if !measured_rebuild_head(&rebuild_head(&queued), &rebuild_head(&head)) {
            return Err(Fence(corrupt()));
        }
        // A retained fact survives an unsuccessful refresh. Its original
        // manifest cannot clear a newer authoritative minute hold.
        let hold = self
            .io
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&keys::hold(&stream.id, minute))})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if let Some(outcome) = measured_refresh_wait(hold) {
            return self
                .record_measured_completeness(session, stream, minute, &head, outcome)
                .await;
        }
        let row = self
            .io
            .collection(EVIDENCE)
            .find_one(doc! {"_id":format!("measured:{}:{}",stream.id,head.evidence_id)})
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let row = match measured_record_ready(MeasuredRecordRead::RetainedManifest(row)) {
            Ok(row) => row,
            Err(outcome) => {
                return self
                    .record_measured_completeness(session, stream, minute, &head, outcome)
                    .await;
            }
        };
        let bytes = row
            .get_binary_generic("manifest")
            .map_err(|_| Fence(corrupt()))?;
        if !completeness_retained_digest(Some(&head.evidence_id), &hash(bytes)) {
            return Err(Fence(corrupt()));
        }
        let manifest: M = serde_json::from_slice(bytes).map_err(|_| Fence(corrupt()))?;
        let retained = retained_fields(&manifest);
        let input = &retained.input;
        if !measured_manifest_scope(
            &MeasuredManifestScope {
                version: retained.version,
                hold: retained.hold,
                minute: input.minute,
                stream: &retained.stream.id,
                source: &retained.stream.source_stream,
                epoch: &retained.stream.source_epoch,
                owner: &retained.stream.owner,
                namespace: &retained.stream.namespace,
                resource: rebuild_bindings(input.resource),
            },
            &MeasuredRebuildScope {
                minute,
                stream: &stream.id,
                source: &stream.source_stream,
                epoch: &stream.source_epoch,
                owner: &stream.owner,
                namespace: &stream.namespace,
                resource: rebuild_bindings(&head.resource),
            },
        ) {
            return Err(Fence(corrupt()));
        }
        let frozen = input.frozen.ok_or_else(|| Fence(corrupt()))?;
        let input_digest = hash(
            &serde_json::to_vec(&(frozen.fact(), input.resource)).map_err(|_| Fence(corrupt()))?,
        );
        if !completeness_retained_digest(Some(&head.input_digest), &input_digest) {
            return Err(Fence(corrupt()));
        }
        let outcome = self
            .stage_measured_completeness(
                session,
                stream,
                input,
                &head,
                &|| binding_segments(&manifest),
                corrupt,
            )
            .await?;
        self.record_measured_completeness(session, stream, minute, &head, outcome)
            .await
    }
}
