//! Export the fields used by the read-only Home Backup catalog.
use crate::catalog_projection_rules::{
    catalog_authority, catalog_backup_fields, catalog_decoded, catalog_home_fields, catalog_int64,
    catalog_projection_collection, catalog_receipt_fields, catalog_sandbox_fields,
    catalog_schedule_fields, CatalogBackupFields, CatalogCollection, CatalogScheduleFields,
};
use cma_sandbox_domain::home_backup::{HomeBackup, HomeBackupSchedule};
use mongodb::bson::{Bson, Document};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub struct CatalogSandbox {
    pub id: String,
    pub owner: String,
    pub home: Option<CatalogHome>,
}

pub struct CatalogHome {
    pub released: bool,
    pub receipt: Option<CatalogHomeReceipt>,
}

pub struct CatalogHomeReceipt {
    pub storage_generation: String,
    pub home_identity: String,
    pub storage_reference: String,
}

/// The application supplies the existing strict record codecs and home identity.
pub trait CatalogProjectionDecoder {
    fn sandbox(&self, row: &Document) -> Option<CatalogSandbox>;
    fn schedule(&self, row: Document) -> Option<HomeBackupSchedule>;
    fn backup(&self, row: Document) -> Option<HomeBackup>;
}

// formal: core — Scan the actual BSON before dispatch. catalog_projection_collection selects the exact decoder and catalog_decoded maps its refusal. | catalog_projection_rules::catalog_projection_collection
pub fn project(
    decoder: &impl CatalogProjectionDecoder,
    collection: &str,
    row: Document,
) -> Result<Value, &'static str> {
    for value in row.values() {
        exact_numbers(value)?;
    }
    Ok(match catalog_projection_collection(collection)? {
        CatalogCollection::Sandbox => sandbox(catalog_decoded(decoder.sandbox(&row))?),
        CatalogCollection::Schedule => schedule(catalog_decoded(decoder.schedule(row))?),
        CatalogCollection::Backup => backup(catalog_decoded(decoder.backup(row))?),
    })
}

// formal: core — BSON supplies each actual Int64 to catalog_int64. Traverse only BSON documents and arrays in iteration order. | catalog_projection_rules::catalog_int64
fn exact_numbers(value: &Bson) -> Result<(), &'static str> {
    match value {
        Bson::Int64(number) => catalog_int64(*number),
        Bson::Document(row) => row.values().try_for_each(exact_numbers),
        Bson::Array(values) => values.iter().try_for_each(exact_numbers),
        _ => Ok(()),
    }
}

// formal: core — SHA-256 supplies the original owner's digest to catalog_sandbox_fields. | catalog_projection_rules::catalog_sandbox_fields
fn sandbox(value: CatalogSandbox) -> Value {
    let owner_digest = format!("{:x}", Sha256::digest(value.owner.as_bytes()));
    let home = value.home.map(home);
    let fields = catalog_sandbox_fields(json!(value.id), json!(owner_digest), json!(home));
    Value::Object(Map::from_iter(
        fields.map(|(key, value)| (key.into(), value)),
    ))
}

// formal: core — Serialize the supplied release flag and optional receipt through catalog_home_fields. | catalog_projection_rules::catalog_home_fields
fn home(value: CatalogHome) -> Value {
    let fields = catalog_home_fields(json!(value.released), json!(value.receipt.map(receipt)));
    Value::Object(Map::from_iter(
        fields.map(|(key, value)| (key.into(), value)),
    ))
}

// formal: core — Pass the observed storage generation, identity and reference to catalog_receipt_fields. | catalog_projection_rules::catalog_receipt_fields
fn receipt(value: CatalogHomeReceipt) -> Value {
    let fields = catalog_receipt_fields(
        json!(value.storage_generation),
        json!(value.home_identity),
        json!(value.storage_reference),
    );
    Value::Object(Map::from_iter(
        fields.map(|(key, value)| (key.into(), value)),
    ))
}

// formal: core — Serialize only the schedule fields selected by catalog_schedule_fields and its redacted authority. | catalog_projection_rules::catalog_schedule_fields
fn schedule(value: HomeBackupSchedule) -> Value {
    let fields = catalog_schedule_fields(CatalogScheduleFields {
        id: json!(value.id),
        home: json!(value.home),
        state: json!(value.state),
        next_due_at: json!(value.next_due_at),
        last_ready_at: json!(value.last_ready_at),
        last_ready_backup_id: json!(value.last_ready_backup_id),
        in_flight: json!(value.in_flight),
        revision: json!(value.revision),
        next_fence: json!(value.next_fence),
        authority: authority(value.lease.is_some()),
    });
    Value::Object(Map::from_iter(
        fields.map(|(key, value)| (key.into(), value)),
    ))
}

// formal: core — Serialize only the backup fields selected by catalog_backup_fields and its redacted authority. | catalog_projection_rules::catalog_backup_fields
fn backup(value: HomeBackup) -> Value {
    let fields = catalog_backup_fields(CatalogBackupFields {
        id: json!(value.id),
        sandbox_id: json!(value.sandbox_id),
        epoch: json!(value.epoch),
        source: json!(value.source),
        cut: json!(value.cut),
        storage: json!(value.storage),
        custody: json!(value.custody),
        retention: json!(value.retention),
        state: json!(value.state),
        restore_pins: json!(value.restore_pins),
        next_fence: json!(value.next_fence),
        revision: json!(value.revision),
        failure: json!(value.failure),
        erasure: json!(value.erasure),
        authority: authority(value.lease.is_some()),
    });
    Value::Object(Map::from_iter(
        fields.map(|(key, value)| (key.into(), value)),
    ))
}

// formal: core — Serialize the fixed codec marker and the observed lease presence selected by catalog_authority. | catalog_projection_rules::catalog_authority
fn authority(lease_present: bool) -> Value {
    let view = catalog_authority(lease_present);
    json!({"validation": view.validation, "lease_present": view.lease_present})
}
