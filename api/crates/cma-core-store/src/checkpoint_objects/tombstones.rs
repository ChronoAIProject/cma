//! Retained checkpoint cleanup rows and same-session admission writes.

use crate::checkpoint_storage::checkpoint_object_key_base;
use crate::checkpoint_tombstone::{
    checkpoint_tombstone_id_valid, checkpoint_tombstone_key_matches,
    checkpoint_tombstone_manifest_removed, checkpoint_tombstone_next_attempt,
    checkpoint_tombstone_object_name_offset, checkpoint_tombstone_retry_time,
    checkpoint_tombstone_schedule_valid, checkpoint_tombstone_schema_valid, due_tombstones,
    tombstone_settlement,
};
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use futures_util::TryStreamExt;
use layer3_adapter::{AdapterError, Result as AdapterResult};
use mongodb::bson::{doc, DateTime, Document};
use mongodb::{ClientSession, Collection, IndexModel};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tombstone {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    object_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_attempt_at: Option<DateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deletion_fenced_at: Option<DateTime>,
    attempts: i64,
}

impl Tombstone {
    // formal: no decision — Borrow the retained object key without alteration.
    pub fn object_key(&self) -> &str {
        &self.object_key
    }
}

/// Identity observed in the deleting manifest.
pub struct CheckpointTombstoneIdentity<'a> {
    pub id: &'a str,
    pub object_key: &'a str,
    pub sandbox_id: &'a str,
}

// formal: no decision — Encode the original ascending retry-time and id keys.
pub fn checkpoint_tombstone_index() -> IndexModel {
    IndexModel::builder()
        .keys(doc! { "next_attempt_at": 1, "_id": 1 })
        .build()
}

impl CoreStore {
    // formal: core — Delete the exact manifest and require one removal before inserting its tombstone and history reference on the caller's session. | checkpoint_tombstone::checkpoint_tombstone_manifest_removed
    pub async fn stage_checkpoint_tombstone(
        &self,
        manifests: &Collection<Document>,
        tombstones: &Collection<Document>,
        identity: CheckpointTombstoneIdentity<'_>,
        now: DateTime,
        session: &mut ClientSession,
    ) -> AdapterResult<bool> {
        let tombstone = Tombstone {
            id: identity.id.to_owned(),
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
            object_key: identity.object_key.to_owned(),
            next_attempt_at: Some(next_attempt(now, 0)),
            deletion_fenced_at: None,
            attempts: 0,
        };
        let deleted = manifests
            .delete_one(
                doc! { "_id": identity.id, "state": "deleting", "object_key": identity.object_key },
            )
            .session(&mut *session)
            .await
            .map_err(|_| unavailable("checkpoint cleanup tombstone admission failed"))?;
        if !checkpoint_tombstone_manifest_removed(deleted.deleted_count) {
            return Ok(false);
        }
        let document = mongodb::bson::serialize_to_document(&tombstone)
            .map_err(|_| unavailable("checkpoint cleanup tombstone encoding failed"))?;
        tombstones
            .insert_one(document.clone())
            .session(&mut *session)
            .await
            .map_err(|_| unavailable("checkpoint cleanup tombstone admission failed"))?;
        self.retain_late_upload_tombstone(identity.sandbox_id, &document, session)
            .await
            .map_err(|_| unavailable("Channel history tombstone reference admission failed"))?;
        Ok(true)
    }
}

// formal: core — Read the cleanup rows whose retry time has come. | MongoDB driver and BSON | Render the comparison, order and page size of the rule. | checkpoint_tombstone::due_tombstones
pub async fn due_checkpoint_tombstone_rows(
    tombstones: &Collection<Document>,
    now: DateTime,
) -> AdapterResult<Vec<Document>> {
    let page = due_tombstones(now);
    let [first, second] = page.order;
    tombstones
        .find(doc! { (page.field): { (page.comparison): page.through } })
        .sort(doc! { (first.0): first.1, (second.0): second.1 })
        .limit(page.limit)
        .await
        .map_err(|_| unavailable("checkpoint cleanup tombstone scan failed"))?
        .try_collect()
        .await
        .map_err(|_| unavailable("checkpoint cleanup tombstone scan failed"))
}

// formal: core — Retire the observed retry after a confirmed deletion and report the driver count. | MongoDB driver and BSON | Render the observed fields and the change of the rule. | checkpoint_tombstone::tombstone_settlement
pub async fn settle_checkpoint_tombstone(
    tombstones: &Collection<Document>,
    tombstone: &Tombstone,
    now: DateTime,
) -> AdapterResult<usize> {
    let settlement = tombstone_settlement(
        &tombstone.id,
        &tombstone.object_key,
        tombstone.attempts,
        tombstone.next_attempt_at,
        now,
    );
    let settled = tombstones
        .update_one(
            doc! {
                (settlement.id.0): settlement.id.1,
                (settlement.object_key.0): settlement.object_key.1,
                (settlement.attempts.0): settlement.attempts.1,
                (settlement.retry.0): settlement.retry.1,
            },
            doc! {
                "$set": { (settlement.fence.0): settlement.fence.1 },
                "$unset": { (settlement.cleared): "" },
            },
        )
        .await
        .map_err(|_| unavailable("checkpoint deletion fence retirement failed"))?;
    Ok(settled.modified_count as usize)
}

// formal: core — Update the same due row with the proved attempt and backoff. | checkpoint_tombstone::checkpoint_tombstone_next_attempt
pub async fn retry_checkpoint_tombstone(
    tombstones: &Collection<Document>,
    tombstone: &Tombstone,
    now: DateTime,
) -> AdapterResult<()> {
    let attempts = checkpoint_tombstone_next_attempt(tombstone.attempts);
    tombstones
        .update_one(
            doc! {"_id": &tombstone.id, "attempts": tombstone.attempts, "next_attempt_at": tombstone.next_attempt_at },
            doc! {"$set": { "attempts": attempts, "next_attempt_at": next_attempt(now, attempts) }},
        )
        .await
        .map_err(|_| unavailable("checkpoint cleanup tombstone retry scheduling failed"))?;
    Ok(())
}

// formal: no decision — Wrap the original fixed diagnostic.
fn unavailable(message: &'static str) -> AdapterError {
    AdapterError::Unavailable(message.into())
}

// formal: core — Convert the original BSON time through the proved retry schedule. | checkpoint_tombstone::checkpoint_tombstone_retry_time
fn next_attempt(now: DateTime, attempts: i64) -> DateTime {
    DateTime::from_millis(checkpoint_tombstone_retry_time(
        now.timestamp_millis(),
        attempts,
    ))
}

// formal: core — Decode the BSON row and apply the checkpoint identity, key and schedule rules. | checkpoint_tombstone::checkpoint_tombstone_id_valid
pub fn read(document: Document) -> AdapterResult<Tombstone> {
    let value: Tombstone = mongodb::bson::deserialize_from_document(document)
        .map_err(|_| unavailable("checkpoint cleanup tombstone is corrupt"))?;
    if !checkpoint_tombstone_schema_valid(value.document_schema_version)
        || !checkpoint_tombstone_id_valid(value.id.as_bytes())
        || !checkpoint_tombstone_object_name_offset(value.object_key.as_bytes())
            .and_then(|offset| value.object_key.get(offset..))
            .and_then(|name| checkpoint_object_key_base(name).ok())
            .is_some_and(|base| checkpoint_tombstone_key_matches(base, &value.id))
        || !checkpoint_tombstone_schedule_valid(
            value.attempts,
            value.next_attempt_at.map(|at| at.timestamp_millis()),
            value.deletion_fenced_at.map(|at| at.timestamp_millis()),
        )
    {
        return Err(unavailable("checkpoint cleanup tombstone is corrupt"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_are_bounded_and_tombstones_reject_foreign_key_shapes() {
        let now = DateTime::from_millis(1_000);
        assert_eq!(next_attempt(now, 0).timestamp_millis(), 61_000);
        assert_eq!(next_attempt(now, 20).timestamp_millis(), 3_601_000);
        let id = format!("cpa_{}", "a".repeat(32));
        let valid = doc! { "_id": &id, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "object_key": format!("cma/checkpoints/{}/{id}.cma", "b".repeat(64)), "next_attempt_at": now, "attempts": 0_i64 };
        assert!(read(valid.clone()).is_ok());
        let mut settled = valid.clone();
        settled.remove("next_attempt_at");
        assert!(read(settled.clone()).is_err());
        settled.insert("deletion_fenced_at", now);
        assert!(read(settled.clone()).is_ok());
        settled.insert("next_attempt_at", now);
        assert!(read(settled).is_err());
        let base = valid.get_str("object_key").unwrap();
        for size in [
            33_554_433,
            222_838_896,
            layer3_adapter::hosted::MAX_CHECKPOINT_ARCHIVE_BYTES,
        ] {
            let mut multipart = valid.clone();
            multipart.insert("object_key", format!("{base}.parts-v1-{size}"));
            assert!(read(multipart).is_ok());
        }
        for suffix in [
            "0",
            "33554432",
            "0222838896",
            "222838896/0000",
            "999999999999999999999",
        ] {
            let mut corrupt = valid.clone();
            corrupt.insert("object_key", format!("{base}.parts-v1-{suffix}"));
            assert!(read(corrupt).is_err());
        }
        for (field, value) in [
            ("object_key", "cma/checkpoints/other/object.cma"),
            ("_id", "foreign"),
        ] {
            let mut corrupt = valid.clone();
            corrupt.insert(field, value);
            assert!(read(corrupt).is_err());
        }
        let mut extra = valid;
        extra.insert("credential", "must-not-be-stored");
        assert!(read(extra).is_err());
    }
}
