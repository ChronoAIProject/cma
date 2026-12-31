//! Strict versioned DTOs preserve the catalog's provider-facing BSON names.
use cma_kit_mongo::integer::{signed_value, unsigned_value};
use cma_sandbox_domain::home_backup::*;
use cma_types::StoreError;
use mongodb::bson::{deserialize_from_document, serialize_to_document, Document};
use serde::{Deserialize, Serialize};

use crate::home_backups::codec_rules::{
    home_backup_envelope_count_matches, home_backup_id_matches, home_backup_restore_pins,
    home_backup_version_matches, HOME_BACKUP_SCHEMA_VERSION,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLease {
    holder: String,
    token: String,
    fence: i64,
    expires_at: String,
}
impl StoredLease {
    // formal: core — Project the lease fields in stored order while checking the signed fence. | home_backups::codec::signed
    fn encode(value: &HomeBackupLease) -> Result<Self, StoreError> {
        Ok(Self {
            holder: value.holder.clone(),
            token: value.token.clone(),
            fence: signed(value.fence)?,
            expires_at: value.expires_at.clone(),
        })
    }
    // formal: core — Preserve the lease fields while refusing a negative stored fence. | home_backups::codec::unsigned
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
    retention: HomeBackupRetention,
    state: HomeBackupState,
    restore_pins: i64,
    lease: Option<StoredLease>,
    next_fence: i64,
    revision: i64,
    failure: Option<HomeBackupFailure>,
    erasure: Option<HomeBackupErasure>,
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

// formal: core — Validate the schedule and encode its versioned BSON after checked fence conversions. | home_backups::codec::signed
pub fn schedule_document(value: &HomeBackupSchedule) -> Result<Document, StoreError> {
    value.validate().map_err(corrupt)?;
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

// formal: core — Validate the backup and encode its versioned BSON after checked counter conversions. | home_backups::codec::signed
pub fn backup_document(value: &HomeBackup) -> Result<Document, StoreError> {
    value.validate().map_err(corrupt)?;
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
        retention: value.retention.clone(),
        state: value.state,
        restore_pins: i64::from(value.restore_pins),
        lease: value.lease.as_ref().map(StoredLease::encode).transpose()?,
        next_fence: signed(value.next_fence)?,
        revision: signed(value.revision)?,
        failure: value.failure,
        erasure: value.erasure.clone(),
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
    value.validate().map_err(corrupt)?;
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
        retention: stored.retention,
        state: stored.state,
        restore_pins: home_backup_restore_pins(stored.restore_pins)
            .ok_or_else(stored_counter_out_of_range)?,
        lease: stored.lease.map(StoredLease::decode).transpose()?,
        next_fence: unsigned(stored.next_fence)?,
        revision: unsigned(stored.revision)?,
        failure: stored.failure,
        erasure: stored.erasure,
    };
    if !home_backup_id_matches(&value.id, &id) {
        return Err(corrupt("backup id disagrees with _id"));
    }
    value.validate().map_err(corrupt)?;
    let expected = backup_document(&value)?;
    require_exact(&original, &expected)?;
    Ok(value)
}

// formal: core — Use the Mongo integer width rule and preserve the Home Backup range refusal. | cma_kit_mongo::integer::signed_value
pub fn signed(value: u64) -> Result<i64, StoreError> {
    signed_value(value).ok_or_else(|| corrupt("fence exceeds signed storage range"))
}
// formal: core — Convert the retained signed integer or preserve the standard conversion error. | cma_kit_mongo::integer::unsigned_value
fn unsigned(value: i64) -> Result<u64, StoreError> {
    unsigned_value(value).ok_or_else(stored_counter_out_of_range)
}

// formal: no decision — Return the historical TryFromIntError display for a retained counter.
fn stored_counter_out_of_range() -> StoreError {
    corrupt("out of range integral type conversion attempted")
}

// formal: no decision — Wrap the existing error display in StoreError::Malformed.
fn corrupt(error: impl std::fmt::Display) -> StoreError {
    StoreError::Malformed(error.to_string())
}

// formal: core — Require equal field counts and exact BSON equality for every re-encoded field. | home_backups::codec_rules::home_backup_envelope_count_matches
fn require_exact(actual: &Document, expected: &Document) -> Result<(), StoreError> {
    if !home_backup_envelope_count_matches(actual.len(), expected.len())
        || expected
            .iter()
            .any(|(key, value)| actual.get(key) != Some(value))
    {
        return Err(corrupt("home backup envelope disagrees with strict record"));
    }
    Ok(())
}
