use crate::{
    rules::{
        require_switch_receipt_diff, require_switch_row_envelope, require_switch_row_uuid,
        stored_switch_version_fields, switch_receipt_digest_valid, switch_receipt_values_match,
    },
    runtime_switches::{
        BooleanDiff, ChangeId, ChangeReceipt, ReasonCode, StoredSwitches, SwitchFailure,
    },
    SubjectId,
};
use cma_runtime_policy::{Revision, SnapshotVersion, SwitchValues};
use mongodb::bson::{self, doc, DateTime, Document};
use serde::Deserialize;
use uuid::Uuid;

pub const SINGLETON: &str = "platform";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyRow {
    #[serde(rename = "_id")]
    id: String,
    epoch: String,
    revision: i64,
    document_schema_version: i32,
    registry_version: i32,
    defaults_hash: String,
    overrides: SwitchValues,
    updated_at: DateTime,
    last_change_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReceiptRow {
    #[serde(rename = "_id")]
    id: String,
    epoch: String,
    revision: i64,
    document_schema_version: i32,
    registry_version: i32,
    defaults_hash: String,
    operation_id: String,
    actor: SubjectId,
    committed_at: DateTime,
    reason_code: ReasonCode,
    issue_number: Option<u32>,
    diff: Vec<BooleanDiff>,
    request_digest: String,
}

fn uuid(value: &str) -> Result<Uuid, SwitchFailure> {
    let id = Uuid::parse_str(value).map_err(|_| SwitchFailure::Malformed)?;
    let bits = id.as_u128();
    let formatted = (bits != 0).then(|| id.to_string());
    require_switch_row_uuid(
        bits,
        value,
        formatted.as_deref().unwrap_or(""),
        SwitchFailure::Malformed,
    )?;
    Ok(id)
}

fn version(
    epoch: &str,
    revision: i64,
    schema: i32,
    registry: i32,
    defaults_hash: String,
) -> Result<SnapshotVersion, SwitchFailure> {
    let epoch = uuid(epoch)?;
    let (revision, document_schema_version, registry_version) =
        stored_switch_version_fields(revision, schema, registry, SwitchFailure::Malformed)?;
    let version = SnapshotVersion {
        epoch,
        revision: Revision::new(revision).ok_or(SwitchFailure::Malformed)?,
        document_schema_version,
        registry_version,
        defaults_hash,
    };
    version.validate().map_err(|_| SwitchFailure::Malformed)?;
    Ok(version)
}

pub fn stored(document: Document) -> Result<StoredSwitches, SwitchFailure> {
    if document.get_i64("revision").is_err() {
        return Err(SwitchFailure::Malformed);
    }
    let row: PolicyRow =
        bson::deserialize_from_document(document).map_err(|_| SwitchFailure::Malformed)?;
    require_switch_row_envelope(
        row.id == SINGLETON,
        row.updated_at.timestamp_millis(),
        SwitchFailure::Malformed,
    )?;
    uuid(&row.last_change_id)?;
    Ok(StoredSwitches {
        version: version(
            &row.epoch,
            row.revision,
            row.document_schema_version,
            row.registry_version,
            row.defaults_hash,
        )?,
        overrides: row.overrides,
    })
}

pub fn receipt(document: Document) -> Result<(String, ChangeReceipt), SwitchFailure> {
    if document.get_i64("revision").is_err() {
        return Err(SwitchFailure::Malformed);
    }
    let row: ReceiptRow =
        bson::deserialize_from_document(document).map_err(|_| SwitchFailure::Malformed)?;
    let version = version(
        &row.epoch,
        row.revision,
        row.document_schema_version,
        row.registry_version,
        row.defaults_hash,
    )?;
    let id = ChangeId {
        epoch: version.epoch,
        operation_id: uuid(&row.operation_id)?,
    };
    let committed_at_ms = row.committed_at.timestamp_millis();
    require_switch_row_envelope(
        row.id == operation_key(id),
        committed_at_ms,
        SwitchFailure::Malformed,
    )?;
    if !switch_receipt_digest_valid(row.request_digest.as_bytes()) {
        return Err(SwitchFailure::Malformed);
    }
    let strictly_ordered = row.diff.windows(2).all(|pair| pair[0].key < pair[1].key);
    let effects_match = strictly_ordered
        && row.diff.iter().all(|entry| {
            switch_receipt_values_match(
                entry.key.spec().default,
                entry.before_override,
                entry.after_override,
                entry.before_effective,
                entry.after_effective,
            )
        });
    require_switch_receipt_diff(
        row.diff.len(),
        strictly_ordered,
        effects_match,
        SwitchFailure::Malformed,
    )?;
    Ok((
        row.request_digest,
        ChangeReceipt {
            id,
            version,
            actor: row.actor,
            committed_at_ms,
            reason_code: row.reason_code,
            issue_number: row.issue_number,
            diff: row.diff,
        },
    ))
}

pub fn operation_key(id: ChangeId) -> String {
    format!("{}:{}", id.epoch, id.operation_id)
}

fn version_fields(version: &SnapshotVersion) -> Document {
    doc! {
        "epoch": version.epoch.to_string(),
        "revision": version.revision.get(),
        "document_schema_version": i32::from(version.document_schema_version),
        "registry_version": i32::from(version.registry_version),
        "defaults_hash": &version.defaults_hash,
    }
}

pub fn policy_document(
    stored: &StoredSwitches,
    receipt: &ChangeReceipt,
) -> Result<Document, SwitchFailure> {
    let mut document = version_fields(&stored.version);
    document.insert("_id", SINGLETON);
    document.insert(
        "overrides",
        bson::serialize_to_document(&stored.overrides).map_err(|_| SwitchFailure::Malformed)?,
    );
    document.insert("updated_at", DateTime::from_millis(receipt.committed_at_ms));
    document.insert("last_change_id", receipt.id.operation_id.to_string());
    Ok(document)
}

pub fn receipt_document(receipt: &ChangeReceipt, digest: &str) -> Result<Document, SwitchFailure> {
    let mut document = version_fields(&receipt.version);
    document.insert("_id", operation_key(receipt.id));
    document.insert("operation_id", receipt.id.operation_id.to_string());
    document.insert("actor", receipt.actor.as_str());
    document.insert(
        "committed_at",
        DateTime::from_millis(receipt.committed_at_ms),
    );
    document.insert(
        "reason_code",
        bson::serialize_to_bson(&receipt.reason_code).map_err(|_| SwitchFailure::Malformed)?,
    );
    if let Some(issue) = receipt.issue_number {
        document.insert("issue_number", i64::from(issue));
    }
    document.insert(
        "diff",
        bson::serialize_to_bson(&receipt.diff).map_err(|_| SwitchFailure::Malformed)?,
    );
    document.insert("request_digest", digest);
    Ok(document)
}
