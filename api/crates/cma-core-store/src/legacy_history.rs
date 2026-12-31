//! Preserve permanent references for late checkpoint uploads from the retired bridge.
//! This adapter cannot admit channel work or delete retained history.
use cma_kit_mongo::{read_record, record_bson, require_version};
use layer2_core::profiles::content_digest;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};
use serde::{Deserialize, Serialize};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;

use rules::{
    legacy_history_allocation, legacy_history_count, legacy_history_increment,
    legacy_history_match, legacy_history_query, legacy_history_replay, legacy_history_select,
    legacy_policy_gate, legacy_policy_layout, legacy_tombstone_material, LegacyHistoryCount,
    LegacyPolicyGate, LegacyReference,
};

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Reference {
    schema_version: u16,
    allocation_id: String,
    kind: String,
    target_id: String,
    target_sha256: String,
}

impl Reference {
    // formal: no decision — Borrow the original reference fields and copy its schema version.
    fn identity(&self) -> LegacyReference<'_> {
        LegacyReference {
            schema: self.schema_version,
            allocation: &self.allocation_id,
            kind: &self.kind,
            target: &self.target_id,
            digest: &self.target_sha256,
        }
    }
}

impl CoreStore {
    // formal: blocked — MongoDB ClientSession, BSON and content_digest apply the exact allocation, policy and retention plans in the caller's transaction. | legacy_history::rules::legacy_history_query | legacy_history::rules::legacy_history_select | legacy_history::rules::legacy_history_allocation | legacy_history::rules::legacy_policy_layout | legacy_history::rules::legacy_policy_gate | legacy_history::rules::legacy_history_count | legacy_history::rules::legacy_tombstone_material | legacy_history::rules::legacy_history_replay | legacy_history::rules::legacy_history_increment | legacy_history::rules::legacy_history_match
    pub async fn retain_late_upload_tombstone(
        &self,
        sandbox_id: &str,
        document: &Document,
        session: &mut ClientSession,
    ) -> Result<(), String> {
        let rows = self.bridge_allocations();
        let query = legacy_history_query(sandbox_id);
        let mut cursor = rows
            .find(
                doc! {(query.creation_field): query.creates, (query.sandbox_field): query.sandbox},
            )
            .limit(query.limit)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let mut allocation = None;
        while let Some(row) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            allocation =
                Some(legacy_history_select(allocation, row).ok_or("ambiguous legacy allocation")?);
        }
        let Some(row) = allocation else {
            return Ok(());
        };
        require_version(&row, DOCUMENT_SCHEMA_VERSION)?;
        let record = row.get_document("record").map_err(unavailable)?;
        let allocation_id = row.get_str("_id").map_err(unavailable)?;
        if !legacy_history_allocation(allocation_id, record.get_str("id").ok()) {
            return Err("legacy allocation identity mismatch".into());
        }
        if let Some(policy) = row.get("channel_history_policy") {
            let policy = policy
                .as_document()
                .ok_or("invalid legacy history policy")?;
            check_legacy_policy(record, allocation_id, policy)?;
        }
        let raw_count = match row.get("channel_history_reference_count") {
            Some(Bson::Int64(value)) => LegacyHistoryCount::Signed(*value),
            None => LegacyHistoryCount::Missing,
            Some(_) => LegacyHistoryCount::Invalid,
        };
        let count = legacy_history_count(raw_count, row.contains_key("channel_history_policy"))
            .ok_or("invalid legacy reference count")?;
        let mut projection = Document::new();
        let fields = legacy_tombstone_material(
            document.get("_id"),
            document.get("document_schema_version"),
            document.get("object_key"),
        )
        .ok_or("incomplete tombstone")?;
        for field in fields {
            projection.insert(field.key, (*field.value).clone());
        }
        let reference = Reference {
            schema_version: 1,
            allocation_id: allocation_id.into(),
            kind: "late_upload_tombstone".into(),
            target_id: document.get_str("_id").map_err(unavailable)?.into(),
            target_sha256: content_digest(&Bson::Document(projection)).map_err(unavailable)?,
        };
        let id = format!(
            "chr_{}",
            content_digest(&(
                "channel-history-reference-v1",
                allocation_id,
                &reference.kind,
                &reference.target_id
            ))
            .map_err(unavailable)?
        );
        let references = self.channel_history_references();
        if let Some(existing) = references
            .find_one(doc! {"_id":&id})
            .session(&mut *session)
            .await
            .map_err(unavailable)?
        {
            let retained: Reference = read_record(&existing, DOCUMENT_SCHEMA_VERSION)?;
            if !legacy_history_replay(
                reference.identity(),
                retained.identity(),
                existing.get_str("allocation_id").ok(),
            ) {
                return Err("legacy reference identity mismatch".into());
            }
            return Ok(());
        }
        let changed = rows
            .update_one(
                doc! {
                    "_id": allocation_id,
                    "channel_history_reference_count": row
                        .get("channel_history_reference_count")
                        .cloned()
                        .unwrap_or(Bson::Null),
                },
                doc! {"$set": {
                    "channel_history_reference_count":
                        legacy_history_increment(count).ok_or("legacy reference overflow")?,
                }},
            )
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        if !legacy_history_match(changed.matched_count) {
            return Err("legacy reference count conflict".into());
        }
        references
            .insert_one(doc! {
                "_id": id,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "allocation_id": allocation_id,
                "record": record_bson(&reference)?,
            })
            .session(session)
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

// formal: blocked — BSON and content_digest serialize the exact ordered policy material for the retention gate. | legacy_history::rules::legacy_policy_layout | legacy_history::rules::legacy_policy_gate
fn check_legacy_policy(
    record: &Document,
    allocation_id: &str,
    policy: &Document,
) -> Result<(), String> {
    let layout = legacy_policy_layout();
    let mut material = vec![Bson::String(layout.tag.into())];
    for field in layout.fields {
        let value = record
            .get(field.key)
            .cloned()
            .or_else(|| field.null_if_missing.then_some(Bson::Null))
            .ok_or("incomplete legacy allocation identity")?;
        material.push(value);
    }
    let retained = policy.get_str("allocation_id").ok();
    let digest = policy.get_str("allocation_sha256").ok();
    let disposition = policy.get_str("disposition").ok();
    let gate = match legacy_policy_gate(allocation_id, retained, digest, disposition, None) {
        LegacyPolicyGate::ComputeDigest => {
            let computed = content_digest(&material).map_err(unavailable)?;
            legacy_policy_gate(
                allocation_id,
                retained,
                digest,
                disposition,
                Some(&computed),
            )
        }
        gate => gate,
    };
    match gate {
        LegacyPolicyGate::Retain => Ok(()),
        LegacyPolicyGate::Reject | LegacyPolicyGate::ComputeDigest => {
            Err("legacy history policy identity mismatch".into())
        }
    }
}

// formal: no decision — Render the existing error without selecting a replacement.
fn unavailable(error: impl std::fmt::Display) -> String {
    error.to_string()
}
