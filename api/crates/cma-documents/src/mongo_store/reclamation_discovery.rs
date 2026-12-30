//! Durable bounded inventory traversal. Storage effects run on a separate lane.
use super::*;
use crate::document_artifacts::digest;
use crate::rules::reclamation_checks::{
    decoded_field, namespace_mature, reclamation_cursor, CursorKey,
};
use futures_util::{stream, StreamExt};
use std::time::Duration;

pub(in crate::mongo_store) const DISCOVERY_INTERVAL: Duration = Duration::from_secs(5);
pub(in crate::mongo_store) const DISCOVERY_SLICE: Duration = Duration::from_secs(55);
const CLAIM_CONCURRENCY: usize = 8;

use crate::rules::ScanLane;

pub(in crate::mongo_store) struct Cursor {
    pub after: Option<String>,
    serial: u64,
    binding: Binding,
}

impl ReclamationStore {
    // formal: core — MongoDB Collection::find_one supplies the lane cursor and BSON Document::get decodes its key and serial. require_generations and cursor_field check the decoded tags. ScanLane::fields and scan_position check the selected field names, exact lane prefix and signed serial. | rules::reclamation_checks::reclamation_cursor
    pub(in crate::mongo_store) async fn cursor(
        &self,
        lane: ScanLane,
    ) -> Result<Cursor, DocumentError> {
        let state = self
            .ledger
            .find_one(doc! {"_id":quota::STATE})
            .max_time(quota::IO)
            .await
            .map_err(quota::unavailable)?
            .ok_or(DocumentError::Unavailable)?;
        let binding = Binding::read(&state, &self.namespace)?;
        let (after_field, serial_field, _) = lane.fields();
        let after = match state.get(after_field) {
            None => CursorKey::Missing,
            Some(mongodb::bson::Bson::Null) => CursorKey::Null,
            Some(mongodb::bson::Bson::String(key)) => CursorKey::Text(key.clone()),
            _ => CursorKey::Other,
        };
        let serial = decoded_field(
            state.contains_key(serial_field),
            state.get_i64(serial_field).ok(),
        );
        let (after, serial) =
            reclamation_cursor(lane, quota::generation_enabled(&state), after, serial)?;
        Ok(Cursor {
            after,
            serial,
            binding,
        })
    }

    // formal: blocked — MongoDB Collection::update_one executes the BSON selector and supplies the driver result. scan_write binds both fields, the exact expected serial and the next serial and key.
    pub(in crate::mongo_store) async fn advance_cursor(
        &self,
        lane: ScanLane,
        cursor: Cursor,
        next: Option<String>,
    ) -> Result<(), DocumentError> {
        let write = crate::rules::scan_write(lane, cursor.serial, next)?;
        let serial_field = write.serial_field;
        let serial_filter = match write.expected_serial {
            None => doc! {"$or":[{serial_field:{"$exists":false}},{serial_field:0_i64}]},
            Some(serial) => doc! {serial_field:serial},
        };
        let binding = cursor.binding;
        let mut filter = doc! {"_id":quota::STATE, "phase":"ready", "source_generations":true,
        "activation_id":&binding.activation,"inventory_sha256":&binding.inventory,"storage_namespace_sha256":&binding.namespace,
        "storage_namespace_bound_at":binding.bound_at};
        filter.extend(serial_filter);
        self.ledger
            .update_one(
                filter,
                doc! {"$set":{write.cursor_field:write.next,serial_field:write.next_serial}},
            )
            .await
            .map_err(quota::unavailable)?;
        Ok(())
    }

    // formal: no decision — Format the repair key from the scan lane and source key.
    fn repair_id(lane: ScanLane, key: &str) -> String {
        format!(
            "reclamation_repair:{}:{}",
            lane.label(),
            digest(key.as_bytes())
        )
    }

    /// Keep corrupt or ambiguous charges and provide durable repair evidence.
    /// The ordinary cursor wraps and reconsiders them during the next sweep.
    // formal: blocked — MongoDB Collection::update_one upserts the repair entry. ScanLane::label selects the exact persisted lane.
    pub(in crate::mongo_store) async fn repair(
        &self,
        lane: ScanLane,
        key: &str,
        error: DocumentError,
        now: DateTime,
    ) -> Result<(), DocumentError> {
        let id = Self::repair_id(lane, key);
        self.ledger.update_one(doc! {"_id":id}, doc! {
            "$setOnInsert":{"document_schema_version":1_i64,"kind":"reclamation_repair","row_key":key,"lane":lane.label(),"first_seen_at":now,"storage_namespace_sha256":&self.namespace},
            "$set":{"last_error":error.to_string()},"$max":{"last_seen_at":now},"$inc":{"attempts":1_i64},
        }).upsert(true).await.map_err(quota::unavailable)?;
        tracing::warn!(target: "cma::document_artifacts::reclamation_discovery", lane=lane.label(), error=%error, "document reclamation retained an unresolved ledger row");
        Ok(())
    }

    // formal: blocked — MongoDB Collection::delete_many removes the supplied resolved repair IDs. An empty input skips the driver call.
    pub(in crate::mongo_store) async fn resolved(
        &self,
        lane: ScanLane,
        keys: &[String],
        now: DateTime,
    ) -> Result<(), DocumentError> {
        if keys.is_empty() {
            return Ok(());
        }
        let ids: Vec<_> = keys.iter().map(|key| Self::repair_id(lane, key)).collect();
        self.ledger
            .delete_many(doc! {"_id":{"$in":ids},"last_seen_at":{"$lt":now}})
            .await
            .map_err(quota::unavailable)?;
        Ok(())
    }

    // formal: core — MongoDB supplies the actual bound time. namespace_mature compares it with the one-hour window at the sampled time. | rules::reclamation_checks::namespace_mature
    pub(in crate::mongo_store) async fn discover_page(
        &self,
        now: DateTime,
    ) -> Result<(), DocumentError> {
        let lane = ScanLane::Discovery;
        let cursor = self.cursor(lane).await?;
        let legacy_mature = namespace_mature(
            cursor.binding.bound_at.timestamp_millis(),
            now.timestamp_millis(),
        );
        let page = self
            .accounting_page(cursor.after.as_deref(), now, legacy_mature)
            .await?;
        let next = crate::rules::reclamation_last(&page).map(|entry| entry.key.clone());
        let resolved = stream::iter(page)
            .map(|entry| async move {
                use crate::rules::ReclamationStep;
                let outcome = match crate::rules::reclamation_entry(entry.error, entry.candidate) {
                    Err(error) => Err(error),
                    Ok(Some(candidate)) => self.claim(&candidate, now).await.map(|_| ()),
                    Ok(None) => Ok(()),
                };
                match crate::rules::reclamation_step(entry.key, outcome) {
                    ReclamationStep::Resolve(key) => Ok::<_, DocumentError>(Some(key)),
                    ReclamationStep::Repair(key, error) => {
                        self.repair(lane, &key, error, now).await?;
                        Ok(None)
                    }
                }
            })
            .buffer_unordered(CLAIM_CONCURRENCY)
            .try_collect::<Vec<_>>()
            .await?;
        self.resolved(
            lane,
            &resolved.into_iter().flatten().collect::<Vec<_>>(),
            now,
        )
        .await?;
        self.advance_cursor(lane, cursor, next).await
    }
}

#[cfg(test)]
#[test]
fn document_quota_reclamation_discovery_cadence_covers_supported_baseline() {
    let seconds = 24 * 3600 - 3600;
    let pass = DISCOVERY_INTERVAL.as_secs() + DISCOVERY_SLICE.as_secs();
    assert!(
        seconds / pass * ACCOUNTING_LIMIT as u64
            > super::super::quota_baseline::MAX_BASELINE_OBJECTS as u64
    );
}
