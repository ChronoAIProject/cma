//! Strict versioned DTOs preserve the catalog's provider-facing BSON names.
use cma_sandbox_domain::home_backup::*;
use cma_types::StoreError;
use mongodb::bson::{deserialize_from_document, serialize_to_document, Document};
use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};

use crate::home_backups::codec_rules::{
    self, home_backup_envelope_matches, home_backup_id_matches, home_backup_restore_pins,
    home_backup_signed_counter, home_backup_stored_counter, home_backup_version_matches,
    HOME_BACKUP_SCHEMA_VERSION,
};
use crate::stored_enum::variant_name;

// formal: core — Write the stored name of the schedule state. | Serde | Write one text value. | home_backups::codec_rules::schedule_state_name
fn write_schedule_state<S: Serializer>(
    value: &HomeBackupScheduleState,
    target: S,
) -> Result<S::Ok, S::Error> {
    target.serialize_str(codec_rules::schedule_state_name(*value))
}

// formal: core — Read a schedule state only from its exact stored name. | Serde | Any other name is the decode error of the derived reader. | home_backups::codec_rules::stored_schedule_state
fn read_schedule_state<'de, D: Deserializer<'de>>(
    source: D,
) -> Result<HomeBackupScheduleState, D::Error> {
    let name = variant_name(source)?;
    codec_rules::stored_schedule_state(&name)
        .ok_or_else(|| D::Error::unknown_variant(&name, codec_rules::SCHEDULE_STATE_NAMES))
}

// formal: core — Write the stored name of the backup state. | Serde | Write one text value. | home_backups::codec_rules::backup_state_name
fn write_backup_state<S: Serializer>(
    value: &HomeBackupState,
    target: S,
) -> Result<S::Ok, S::Error> {
    target.serialize_str(codec_rules::backup_state_name(*value))
}

// formal: core — Read a backup state only from its exact stored name. | Serde | Any other name is the decode error of the derived reader. | home_backups::codec_rules::stored_backup_state
fn read_backup_state<'de, D: Deserializer<'de>>(source: D) -> Result<HomeBackupState, D::Error> {
    let name = variant_name(source)?;
    codec_rules::stored_backup_state(&name)
        .ok_or_else(|| D::Error::unknown_variant(&name, codec_rules::BACKUP_STATE_NAMES))
}

// formal: core — Write the stored name of the backup failure. | Serde | Write one text value. | home_backups::codec_rules::backup_failure_name
fn write_backup_failure<S: Serializer>(
    value: &HomeBackupFailure,
    target: S,
) -> Result<S::Ok, S::Error> {
    target.serialize_str(codec_rules::backup_failure_name(*value))
}

// formal: core — Read a backup failure only from its exact stored name. | Serde | Any other name is the decode error of the derived reader. | home_backups::codec_rules::stored_backup_failure
fn read_backup_failure<'de, D: Deserializer<'de>>(
    source: D,
) -> Result<HomeBackupFailure, D::Error> {
    let name = variant_name(source)?;
    codec_rules::stored_backup_failure(&name)
        .ok_or_else(|| D::Error::unknown_variant(&name, codec_rules::BACKUP_FAILURE_NAMES))
}

// formal: core — Write the stored name of the retention class. | Serde | Write one text value. | home_backups::codec_rules::retention_class_name
fn write_retention_class<S: Serializer>(
    value: &HomeBackupRetentionClass,
    target: S,
) -> Result<S::Ok, S::Error> {
    target.serialize_str(codec_rules::retention_class_name(*value))
}

// formal: core — Read a retention class only from its exact stored name. | Serde | Any other name is the decode error of the derived reader. | home_backups::codec_rules::stored_retention_class
fn read_retention_class<'de, D: Deserializer<'de>>(
    source: D,
) -> Result<HomeBackupRetentionClass, D::Error> {
    let name = variant_name(source)?;
    codec_rules::stored_retention_class(&name)
        .ok_or_else(|| D::Error::unknown_variant(&name, codec_rules::RETENTION_CLASS_NAMES))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredRetention {
    #[serde(
        serialize_with = "write_retention_class",
        deserialize_with = "read_retention_class"
    )]
    class: HomeBackupRetentionClass,
    expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredErasure {
    erased_at: String,
    receipt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(transparent)]
struct StoredFailure(
    #[serde(
        serialize_with = "write_backup_failure",
        deserialize_with = "read_backup_failure"
    )]
    HomeBackupFailure,
);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLease {
    holder: String,
    token: String,
    fence: i64,
    expires_at: String,
}
impl StoredLease {
    // formal: core — Project the lease fields in stored order while checking the signed fence. | home_backups::codec_rules::home_backup_signed_counter
    fn encode(value: &HomeBackupLease) -> Result<Self, StoreError> {
        Ok(Self {
            holder: value.holder.clone(),
            token: value.token.clone(),
            fence: signed(value.fence)?,
            expires_at: value.expires_at.clone(),
        })
    }
    // formal: core — Preserve the lease fields while refusing a negative stored fence. | home_backups::codec_rules::home_backup_stored_counter
    fn decode(self) -> Result<HomeBackupLease, StoreError> {
        Ok(HomeBackupLease {
            holder: self.holder,
            token: self.token,
            fence: unsigned(self.fence)?,
            expires_at: self.expires_at,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSchedule {
    id: String,
    home: StoredHome,
    #[serde(
        serialize_with = "write_schedule_state",
        deserialize_with = "read_schedule_state"
    )]
    state: HomeBackupScheduleState,
    next_due_at: String,
    last_ready_at: Option<String>,
    last_ready_backup_id: Option<String>,
    lease: Option<StoredLease>,
    next_fence: i64,
    in_flight: Option<HomeBackupInFlight>,
    revision: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredHome {
    mode: String,
    pvc_uid: String,
    home_identity: String,
    storage_reference: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredBackup {
    id: String,
    sandbox_id: String,
    epoch: i64,
    source: StoredSource,
    cut: StoredCut,
    storage: StoredStorage,
    custody: StoredCustody,
    retention: StoredRetention,
    #[serde(
        serialize_with = "write_backup_state",
        deserialize_with = "read_backup_state"
    )]
    state: HomeBackupState,
    restore_pins: i64,
    lease: Option<StoredLease>,
    next_fence: i64,
    revision: i64,
    failure: Option<StoredFailure>,
    erasure: Option<StoredErasure>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSource {
    pvc_uid: String,
    home_identity: String,
    runtime_generation: i64,
    runtime_version: String,
    boot_id: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCut {
    requested_at: String,
    provider_creation_time: Option<String>,
    ready_at: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredStorage {
    snapshot_name: String,
    snapshot_class: String,
    storage_handle: Option<String>,
    restore_size_bytes: Option<i64>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCustody {
    cmek_key_version_id: Option<String>,
    auth_key_ids: Vec<String>,
}

// formal: core — Validate the schedule and encode its versioned BSON after checked fence conversions. | Domain validation and BSON serialization | The Domain check runs first, then each counter must fit. | home_backups::codec_rules::home_backup_signed_counter
pub fn schedule_document(value: &HomeBackupSchedule) -> Result<Document, StoreError> {
    value.validate().map_err(corrupt_home_backup)?;
    let stored = StoredSchedule {
        id: value.id.clone(),
        home: StoredHome {
            mode: value.home.mode.clone(),
            pvc_uid: value.home.home_source_id.clone(),
            home_identity: value.home.home_identity.clone(),
            storage_reference: value.home.source_reference.clone(),
        },
        state: value.state,
        next_due_at: value.next_due_at.clone(),
        last_ready_at: value.last_ready_at.clone(),
        last_ready_backup_id: value.last_ready_backup_id.clone(),
        lease: value.lease.as_ref().map(StoredLease::encode).transpose()?,
        next_fence: signed(value.next_fence)?,
        in_flight: value.in_flight.clone(),
        revision: signed(value.revision)?,
    };
    let mut document = serialize_to_document(&stored).map_err(corrupt)?;
    document.insert("_id", value.id.clone());
    document.insert("document_schema_version", HOME_BACKUP_SCHEMA_VERSION);
    Ok(document)
}

// formal: core — Validate the backup and encode its versioned BSON after checked counter conversions. | Domain validation and BSON serialization | The Domain check runs first, then each counter must fit. | home_backups::codec_rules::home_backup_signed_counter
pub fn backup_document(value: &HomeBackup) -> Result<Document, StoreError> {
    value.validate().map_err(corrupt_home_backup)?;
    let stored = StoredBackup {
        id: value.id.clone(),
        sandbox_id: value.sandbox_id.clone(),
        epoch: signed(value.epoch)?,
        source: StoredSource {
            pvc_uid: value.source.home_source_id.clone(),
            home_identity: value.source.home_identity.clone(),
            runtime_generation: signed(value.source.runtime_generation)?,
            runtime_version: value.source.runtime_version.clone(),
            boot_id: value.source.boot_id.clone(),
        },
        cut: StoredCut {
            requested_at: value.cut.requested_at.clone(),
            provider_creation_time: value.cut.source_creation_time.clone(),
            ready_at: value.cut.ready_at.clone(),
        },
        storage: StoredStorage {
            snapshot_name: value.storage.snapshot_name.clone(),
            snapshot_class: value.storage.snapshot_class.clone(),
            storage_handle: value.storage.source_reference.clone(),
            restore_size_bytes: value.storage.restore_size_bytes.map(signed).transpose()?,
        },
        custody: StoredCustody {
            cmek_key_version_id: value.custody.encryption_key_version_id.clone(),
            auth_key_ids: value.custody.auth_key_ids.clone(),
        },
        retention: StoredRetention {
            class: value.retention.class,
            expires_at: value.retention.expires_at.clone(),
        },
        state: value.state,
        restore_pins: i64::from(value.restore_pins),
        lease: value.lease.as_ref().map(StoredLease::encode).transpose()?,
        next_fence: signed(value.next_fence)?,
        revision: signed(value.revision)?,
        failure: value.failure.map(StoredFailure),
        erasure: value.erasure.as_ref().map(|erasure| StoredErasure {
            erased_at: erasure.erased_at.clone(),
            receipt: erasure.receipt.clone(),
        }),
    };
    let mut document = serialize_to_document(&stored).map_err(corrupt)?;
    document.insert("_id", value.id.clone());
    document.insert("document_schema_version", HOME_BACKUP_SCHEMA_VERSION);
    Ok(document)
}

// formal: core — Decode the strict BSON shape, require its exact version and mirrored identity, then validate and re-encode. | home_backups::codec_rules::home_backup_id_matches
pub fn read_schedule(mut document: Document) -> Result<HomeBackupSchedule, StoreError> {
    let version = document
        .get_i32("document_schema_version")
        .map_err(corrupt)?;
    if !home_backup_version_matches(version) {
        return Err(corrupt("unsupported home backup schedule schema"));
    }
    let original = document.clone();
    let id = document.get_str("_id").map_err(corrupt)?.to_owned();
    document.remove("_id");
    document.remove("document_schema_version");
    let stored: StoredSchedule = deserialize_from_document(document).map_err(corrupt)?;
    let value = HomeBackupSchedule {
        id: stored.id,
        home: HomeBackupHome {
            mode: stored.home.mode,
            home_source_id: stored.home.pvc_uid,
            home_identity: stored.home.home_identity,
            source_reference: stored.home.storage_reference,
        },
        state: stored.state,
        next_due_at: stored.next_due_at,
        last_ready_at: stored.last_ready_at,
        last_ready_backup_id: stored.last_ready_backup_id,
        lease: stored.lease.map(StoredLease::decode).transpose()?,
        next_fence: unsigned(stored.next_fence)?,
        in_flight: stored.in_flight,
        revision: unsigned(stored.revision)?,
    };
    if !home_backup_id_matches(&value.id, &id) {
        return Err(corrupt("schedule id disagrees with _id"));
    }
    value.validate().map_err(corrupt_home_backup)?;
    let expected = schedule_document(&value)?;
    require_exact(&original, &expected)?;
    Ok(value)
}

// formal: core — Decode the strict BSON shape, check the version, counters and exact identity, then validate and re-encode. | home_backups::codec_rules::home_backup_id_matches
pub fn read_backup(mut document: Document) -> Result<HomeBackup, StoreError> {
    let version = document
        .get_i32("document_schema_version")
        .map_err(corrupt)?;
    if !home_backup_version_matches(version) {
        return Err(corrupt("unsupported home backup schema"));
    }
    let original = document.clone();
    let id = document.get_str("_id").map_err(corrupt)?.to_owned();
    document.remove("_id");
    document.remove("document_schema_version");
    let stored: StoredBackup = deserialize_from_document(document).map_err(corrupt)?;
    let value = HomeBackup {
        id: stored.id,
        sandbox_id: stored.sandbox_id,
        epoch: unsigned(stored.epoch)?,
        source: HomeBackupSource {
            home_source_id: stored.source.pvc_uid,
            home_identity: stored.source.home_identity,
            runtime_generation: unsigned(stored.source.runtime_generation)?,
            runtime_version: stored.source.runtime_version,
            boot_id: stored.source.boot_id,
        },
        cut: HomeBackupCut {
            requested_at: stored.cut.requested_at,
            source_creation_time: stored.cut.provider_creation_time,
            ready_at: stored.cut.ready_at,
        },
        storage: HomeBackupStorage {
            snapshot_name: stored.storage.snapshot_name,
            snapshot_class: stored.storage.snapshot_class,
            source_reference: stored.storage.storage_handle,
            restore_size_bytes: stored
                .storage
                .restore_size_bytes
                .map(unsigned)
                .transpose()?,
        },
        custody: HomeBackupCustody {
            encryption_key_version_id: stored.custody.cmek_key_version_id,
            auth_key_ids: stored.custody.auth_key_ids,
        },
        retention: HomeBackupRetention {
            class: stored.retention.class,
            expires_at: stored.retention.expires_at,
        },
        state: stored.state,
        restore_pins: home_backup_restore_pins(stored.restore_pins)
            .ok_or_else(stored_counter_out_of_range)?,
        lease: stored.lease.map(StoredLease::decode).transpose()?,
        next_fence: unsigned(stored.next_fence)?,
        revision: unsigned(stored.revision)?,
        failure: stored.failure.map(|value| value.0),
        erasure: stored.erasure.map(|erasure| HomeBackupErasure {
            erased_at: erasure.erased_at,
            receipt: erasure.receipt,
        }),
    };
    if !home_backup_id_matches(&value.id, &id) {
        return Err(corrupt("backup id disagrees with _id"));
    }
    value.validate().map_err(corrupt_home_backup)?;
    let expected = backup_document(&value)?;
    require_exact(&original, &expected)?;
    Ok(value)
}

// formal: core — Use the Mongo integer width rule and preserve the Home Backup range refusal. | home_backups::codec_rules::home_backup_signed_counter
pub fn signed(value: u64) -> Result<i64, StoreError> {
    home_backup_signed_counter(value, || corrupt("fence exceeds signed storage range"))
}
// formal: core — Convert the retained signed integer or preserve the standard conversion error. | home_backups::codec_rules::home_backup_stored_counter
fn unsigned(value: i64) -> Result<u64, StoreError> {
    home_backup_stored_counter(value, stored_counter_out_of_range)
}

// formal: no decision — Return the historical TryFromIntError display for a retained counter.
fn stored_counter_out_of_range() -> StoreError {
    corrupt("out of range integral type conversion attempted")
}

// formal: core — Retain the Domain validation error's exact message in the adapter error. | home_backups::codec_rules::home_backup_error_message
fn corrupt_home_backup(error: HomeBackupError) -> StoreError {
    corrupt(super::codec_rules::home_backup_error_message(&error))
}

// formal: no decision — Wrap the existing error display in StoreError::Malformed.
fn corrupt(error: impl std::fmt::Display) -> StoreError {
    StoreError::Malformed(error.to_string())
}

// formal: core — Feed every expected field's observed BSON lookup and equality into the exact envelope rule. | home_backups::codec_rules::home_backup_envelope_matches
fn require_exact(actual: &Document, expected: &Document) -> Result<(), StoreError> {
    let mut fields = Vec::with_capacity(expected.len());
    for (key, value) in expected {
        fields.push(actual.get(key).map(|observed| observed == value));
    }
    if !home_backup_envelope_matches(actual.len(), expected.len(), &fields) {
        return Err(corrupt("home backup envelope disagrees with strict record"));
    }
    Ok(())
}
