//! Retained ordinary-work envelope: old version-one readers and CAS writers fail closed.

use super::settled_rollback::{bson_i64, is_settled_rollback_update};
use super::{normalize_checkpoint_capture, strip_historical_sandbox_work_step};
use crate::sandbox_storage::operation_readback::PersistedStatus;
use crate::stored_value::{document as stored_document, readable, StoredNull};
use cma_kit_mongo::signed;
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthorityProtocol};
use layer2_core::{released_runtime::ReleasedLane, sandbox::Sandbox};
use mongodb::bson::{doc, Bson, Document};
use serde::de::DeserializeOwned;

pub mod rules;
use rules::{
    collection_has_envelope, envelope_reading, generation_agrees, generation_column,
    lease_identity_is_complete, names_kind_and_phase, sandbox_writer_version,
    stored_fence_is_valid, stored_flag_value, stored_origin, stored_protocol, stored_text_is_kept,
    version_is_supported, version_is_widened, work_version, GenerationColumn,
    StoredEnvelope, StoredFlag, StoredGeneration, StoredOrigin, StoredProtocol, StoredText,
    WriterFields, ORDINARY_VERSION,
};
pub use rules::{
    MANAGED_MACHINE_ORIGIN_VERSION, PREPARED_VERSION, RENEWED_VERSION,
    RUNTIME_IMAGE_ORIGIN_VERSION, RUNTIME_MIGRATION_VERSION,
};

/// Read the failure of a Revive whose rollback the stored row has committed.
type CommittedReviveFailure =
    fn(&Sandbox, &Document) -> Result<Option<(u64, &'static str)>, SandboxStoreError>;

// formal: core — Project the generation column of the current status. | Domain aggregate | Pass the bound and the retained generation and refuse a value that BSON cannot store. Also decided by cma_kit_mongo::integer::signed_value. | work_schema::envelope::rules::generation_column
fn projected_runtime_generation(
    sandbox: &Sandbox,
) -> Result<Option<Option<i64>>, SandboxStoreError> {
    let bound = sandbox
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.provision_generation);
    let high_water = sandbox.lifecycle.runtime_generation_high_water;
    Ok(match generation_column(sandbox.status, bound, high_water) {
        GenerationColumn::Unprojected => None,
        GenerationColumn::Empty => Some(None),
        GenerationColumn::Generation(value) => Some(Some(
            signed(value, "runtime_generation").map_err(SandboxStoreError::Corrupt)?,
        )),
    })
}

// formal: core — Write the projected generation, or null for a runtime without one. | BSON Document | Leave the column out where the status projects nothing. | work_schema::envelope::rules::generation_column
pub fn add_runtime_generation(
    sandbox: &Sandbox,
    document: &mut Document,
) -> Result<(), SandboxStoreError> {
    if let Some(generation) = projected_runtime_generation(sandbox)? {
        document.insert(
            "runtime_generation",
            generation.map_or(Bson::Null, Bson::Int64),
        );
    }
    Ok(())
}

// Older records remain readable during backfill. Generation-fenced mutations require the scalar itself.
// formal: core — Compare the stored column with the projection. | BSON Document | Read both integer widths as one number. Also decided by work_schema::envelope::rules::generation_agrees. | work_schema::envelope::rules::generation_column
pub fn runtime_generation_matches(
    sandbox: &Sandbox,
    document: &Document,
) -> Result<bool, SandboxStoreError> {
    let expected = projected_runtime_generation(sandbox)?;
    let stored = match document.get("runtime_generation") {
        None => StoredGeneration::Absent,
        Some(Bson::Null) => StoredGeneration::Null,
        Some(Bson::Int32(value)) => StoredGeneration::Integer(i64::from(*value)),
        Some(Bson::Int64(value)) => StoredGeneration::Integer(*value),
        Some(_) => StoredGeneration::Other,
    };
    Ok(generation_agrees(expected, stored))
}

// formal: core — Decode the retained operation lease. | BSON Document and Serde | Check the fence first, then the two named fields, the decoded identity and the Sandbox operation kind. Also decided by work_schema::envelope::rules::names_kind_and_phase, work_schema::envelope::rules::lease_identity_is_complete. | work_schema::envelope::rules::stored_fence_is_valid
pub fn sandbox_operation_lease(
    document: &Document,
    persisted_sandbox_status: PersistedStatus,
) -> Result<Option<layer2_core::sandbox::lifecycle::ActiveOpLease>, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid Sandbox operation metadata".into());
    match document.get("op_lease") {
        None | Some(Bson::Null) => Ok(None),
        Some(value @ Bson::Document(envelope)) => {
            if !stored_fence_is_valid(bson_i64(envelope, "op_fence")) {
                return Err(SandboxStoreError::Corrupt("invalid op_lease fence".into()));
            }
            if !names_kind_and_phase(
                matches!(envelope.get("op_kind"), Some(Bson::String(_))),
                matches!(envelope.get("phase"), Some(Bson::String(_))),
            ) {
                return Err(invalid());
            }
            let lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
                mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| invalid())?;
            if !lease_identity_is_complete(
                &lease.op_id,
                &lease.owner_member,
                lease.op_fence,
                lease.originating_fence(),
            ) {
                return Err(invalid());
            }
            persisted_sandbox_status(lease.op_kind).map_err(|_| invalid())?;
            Ok(Some(lease))
        }
        Some(_) => Err(SandboxStoreError::Corrupt(
            "invalid op_lease document".into(),
        )),
    }
}

// formal: core — Read one optional text of the operation. | BSON Document | Report an absent, blank, plain or foreign value and copy the text only when the rule keeps it. | work_schema::envelope::rules::stored_text_is_kept
fn optional_text(
    document: &Document,
    field: &str,
    blank_allowed: bool,
) -> Result<Option<String>, SandboxStoreError> {
    let value = document.get(field);
    let stored = match value {
        None | Some(Bson::Null) => StoredText::Absent,
        Some(Bson::String(text)) if text.trim().is_empty() => StoredText::Blank,
        Some(Bson::String(_)) => StoredText::Text,
        Some(_) => StoredText::Other,
    };
    let kept = stored_text_is_kept(stored, blank_allowed)
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid Sandbox operation metadata".into()))?;
    Ok(value
        .and_then(Bson::as_str)
        .filter(|_| kept)
        .map(str::to_owned))
}

// formal: core — Attach the retained operation fields for a command. | BSON Document and domain aggregate | Keep the original refusal after reading the operation fields. | work_schema::settled_rollback::finality::lease_confirms_rollback
pub fn hydrate_sandbox_operation(
    sandbox: &mut Sandbox,
    document: &Document,
    persisted_sandbox_status: PersistedStatus,
    committed_revive_failure: CommittedReviveFailure,
) -> Result<(), SandboxStoreError> {
    hydrate_operation_fields(
        sandbox,
        document,
        persisted_sandbox_status,
        committed_revive_failure,
    )?;
    sandbox.lifecycle.settled_rollback_update = is_settled_rollback_update(sandbox, document)?;
    Ok(())
}

/// Only an unreadable settled rollback can be shown as an unavailable update.
// formal: core — Hydrate a Sandbox for display. | BSON Document and domain aggregate | Keep other envelope errors and log the precise rollback refusal returned by the display rule. | work_schema::settled_rollback::rules::rollback_for_display
pub fn hydrate_sandbox_operation_for_display(
    sandbox: &mut Sandbox,
    document: &Document,
    persisted_sandbox_status: PersistedStatus,
    committed_revive_failure: CommittedReviveFailure,
) -> Result<(), SandboxStoreError> {
    hydrate_operation_fields(
        sandbox,
        document,
        persisted_sandbox_status,
        committed_revive_failure,
    )?;
    let (settled, error) = super::settled_rollback::rules::rollback_for_display(
        is_settled_rollback_update(sandbox, document),
    );
    if let Some(error) = error {
        tracing::warn!(
            sandbox = %sandbox.id,
            %error,
            "Runtime update unavailable: cannot read the settled rollback receipt"
        );
    }
    sandbox.lifecycle.settled_rollback_update = settled;
    Ok(())
}

// formal: core — Attach the retained operation fields to the decoded Sandbox. | BSON Document and domain aggregate | Read the lease before the Revive failure and the pending follow-up before the rollback receipt. Also decided by work_schema::envelope::rules::stored_flag_value, work_schema::envelope::rules::stored_fence_is_valid, work_schema::envelope::rules::lease_identity_is_complete. | work_schema::envelope::rules::stored_text_is_kept
fn hydrate_operation_fields(
    sandbox: &mut Sandbox,
    document: &Document,
    persisted_sandbox_status: PersistedStatus,
    committed_revive_failure: CommittedReviveFailure,
) -> Result<(), SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid Sandbox operation metadata".into());
    let lease =
        sandbox_operation_lease(document, persisted_sandbox_status).map_err(|_| invalid())?;
    let pending = optional_text(document, "pending_followup_update", true)?;
    let released = match document.get("owner_slot_released") {
        None => StoredFlag::Absent,
        Some(Bson::Boolean(released)) => StoredFlag::Set(*released),
        Some(_) => StoredFlag::Other,
    };
    let owner_slot_released = stored_flag_value(released).ok_or_else(invalid)?;
    let rollback_image = optional_text(document, "rollback_image", false)?;
    sandbox.hydrate_operation_lease(lease);
    sandbox.lifecycle.committed_revive_failure = committed_revive_failure(sandbox, document)?;
    sandbox.lifecycle.owner_slot_released = owner_slot_released;
    sandbox.lifecycle.rollback_image = rollback_image;
    sandbox
        .hydrate_pending_followup_update(pending)
        .map_err(|_| invalid())?;
    Ok(())
}

// formal: core — Select the envelope of a work record without lifecycle fields. | Domain enum | Only one protocol exists, so its presence means renewed work. | work_schema::envelope::rules::work_version
pub fn version(protocol: Option<WorkAuthorityProtocol>, prepared_installation: bool) -> i64 {
    work_version(protocol.is_some(), prepared_installation)
}

// formal: core — Select the envelope of a Sandbox. | Domain aggregate | Project the fields that need a newer reader. | work_schema::envelope::rules::sandbox_writer_version
pub fn sandbox_version(sandbox: &Sandbox) -> i64 {
    sandbox_writer_version(WriterFields {
        machine_lane: sandbox.managed_runtime_lane() == Some(ReleasedLane::Machine),
        image_origin: sandbox.lifecycle.runtime_image_origin.is_some(),
        migration: sandbox.lifecycle.custom_runtime.is_some()
            || sandbox.lifecycle.runtime_migration_admission.is_some(),
        renewed: sandbox.work.authority_protocol.is_some(),
        prepared: sandbox.work.prepared_installation_digest.is_some(),
    })
}

pub const SANDBOX_VERSIONS: [i64; 6] = [
    ORDINARY_VERSION,
    RENEWED_VERSION,
    PREPARED_VERSION,
    RUNTIME_MIGRATION_VERSION,
    RUNTIME_IMAGE_ORIGIN_VERSION,
    MANAGED_MACHINE_ORIGIN_VERSION,
];

// formal: no decision — Select every supported version.
pub fn versions() -> Document {
    doc! {"$in": SANDBOX_VERSIONS.to_vec()}
}

// formal: core — Refuse a row whose version this reader does not know. | BSON Document | Read both integer widths as one number. | work_schema::envelope::rules::version_is_supported
pub fn require(document: &Document) -> Result<(), String> {
    supported_version(document).map(|_| ())
}

// formal: core — Return the stored version after it is known to be supported. | BSON Document | Read both integer widths as one number. | work_schema::envelope::rules::version_is_supported
fn supported_version(document: &Document) -> Result<i64, String> {
    match bson_i64(document, "document_schema_version") {
        Some(version) if version_is_supported(Some(version)) => Ok(version),
        _ => Err("unsupported ordinary-work envelope".into()),
    }
}

// formal: core — Decode a copy of the checked record. | BSON Document and Serde | Check the envelope before any decoding. Also decided by work_schema::envelope::rules::envelope_reading. | work_schema::envelope::rules::version_is_supported
pub fn read<T: DeserializeOwned>(document: &Document) -> Result<T, String> {
    decode(checked_record(document)?.clone())
}

/// Inventory consumes a private copy of each row after validating its envelope.
// formal: core — Take the checked record out of the row. | BSON Document and Serde | Leave a refused row unchanged. Also decided by work_schema::envelope::rules::envelope_reading. | work_schema::envelope::rules::version_is_supported
pub fn take_record<T: DeserializeOwned>(document: &mut Document) -> Result<T, String> {
    checked_record(document)?;
    let record = document
        .get_document_mut("record")
        .map_err(|_| "missing work record")?;
    decode(std::mem::take(record))
}

// formal: core — Return the record when its markers agree with the stored version. | BSON Document | Report the version, the protocol, the origin and the presence of the installation proof and of the migration fields. Reject a malformed lifecycle before deciding the envelope. Also decided by work_schema::envelope::rules::version_is_supported, work_schema::envelope::rules::stored_protocol, work_schema::envelope::rules::stored_origin, work_schema::envelope::rules::envelope_reading, stored_value::rules::readable. | work_schema::envelope::rules::checked_envelope_record
fn checked_record(document: &Document) -> Result<&Document, String> {
    let version = supported_version(document)?;
    let record = document
        .get_document("record")
        .map_err(|_| "missing work record")?;
    let work = record
        .get_document("work")
        .map_err(|_| "missing work state")?;
    let reading = readable(
        stored_document(record.get("lifecycle"), StoredNull::IsMalformed),
        "invalid work lifecycle",
    )
    .map(|lifecycle| {
        envelope_reading(StoredEnvelope {
            version,
            protocol: work
                .get("authority_protocol")
                .map_or(StoredProtocol::Absent, |value| {
                    stored_protocol(value.as_str())
                }),
            origin: lifecycle
                .and_then(|lifecycle| lifecycle.get("runtime_image_origin"))
                .map_or(StoredOrigin::Absent, |value| stored_origin(value.as_str())),
            prepared: work.contains_key("prepared_installation_digest"),
            migration: lifecycle.is_some_and(|lifecycle| {
                lifecycle.contains_key("custom_runtime")
                    || lifecycle.contains_key("runtime_migration_admission")
            }),
        })
    });
    rules::checked_envelope_record(reading, record).map_err(str::to_owned)
}

// formal: core — Apply the two retained record corrections and decode the record. | BSON Document and Serde | Pass a refusal on. Also decided by work_schema::legacy_work_step::rules::has_historical_sandbox_lifecycle. | work_schema::checkpoint_capture::rules::retained_checkpoint_generation
fn decode<T: DeserializeOwned>(mut record: Document) -> Result<T, String> {
    normalize_checkpoint_capture(&mut record)?;
    strip_historical_sandbox_work_step(&mut record)?;
    mongodb::bson::deserialize_from_document(record).map_err(|error| error.to_string())
}

/// Only Sandbox/Workspace queries call this helper. Other aggregate schemas,
/// especially Agent's independently versioned envelope, keep their own contract.
/// Preserve unknown versions in a predicate so unsupported inputs still refuse.
// formal: core — Widen every version-one predicate of the filter. | BSON Document | Walk the nested boolean clauses and keep every other version as submitted. | work_schema::envelope::rules::version_is_widened
pub fn query(mut filter: Document) -> Document {
    if version_is_widened(bson_i64(&filter, "document_schema_version")) {
        filter.insert("document_schema_version", versions());
    }
    for key in ["$and", "$or", "$nor"] {
        if let Some(Bson::Array(children)) = filter.get_mut(key) {
            for child in children {
                if let Bson::Document(document) = child {
                    *document = query(std::mem::take(document));
                }
            }
        }
    }
    filter
}

/// Generic lineage helpers can share a collection parameter without widening
/// the schema accepted for Agents, worktrees, or other persisted records.
// formal: core — Widen a filter only for rows with this envelope. | MongoDB collection handle | Pass the collection name. Also decided by work_schema::envelope::rules::version_is_widened. | work_schema::envelope::rules::collection_has_envelope
pub fn for_collection(rows: &mongodb::Collection<Document>, filter: Document) -> Document {
    if collection_has_envelope(rows.name()) {
        query(filter)
    } else {
        filter
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(version: i64, protocol: Option<&str>, proof: bool) -> Document {
        let mut work = doc! {};
        if let Some(protocol) = protocol {
            work.insert("authority_protocol", protocol);
        }
        if proof {
            work.insert("prepared_installation_digest", "a".repeat(64));
        }
        doc! {"document_schema_version": version, "record": {"work": work}}
    }

    #[test]
    fn proof_schema_roundtrips_with_authority_off_or_on() {
        for (version, protocol, proof) in [
            (1, None, false),
            (RENEWED_VERSION, Some("renewed_v1"), false),
            (PREPARED_VERSION, None, true),
            (PREPARED_VERSION, Some("renewed_v1"), true),
        ] {
            let mut row = record(version, protocol, proof);
            let expected = read::<Document>(&row).unwrap();
            assert_eq!(take_record::<Document>(&mut row).unwrap(), expected);
            assert!(row.get_document("record").unwrap().is_empty());
        }
    }

    #[test]
    fn inventory_rejects_unknown_work_before_consuming_the_source() {
        for mut row in [
            record(99, None, false),
            record(1, Some("renewed_v1"), false),
            record(RENEWED_VERSION, None, false),
            record(RENEWED_VERSION, Some("unsupported"), false),
        ] {
            let original = row.clone();
            let error = read::<Document>(&row).unwrap_err();
            assert_eq!(take_record::<Document>(&mut row).unwrap_err(), error);
            assert_eq!(row, original);
        }
    }

    #[test]
    fn image_origin_requires_its_envelope_and_a_known_marker() {
        let mut document = record(RUNTIME_IMAGE_ORIGIN_VERSION, Some("renewed_v1"), false);
        assert!(read::<Document>(&document).is_err());
        let retained = document.get_document_mut("record").unwrap();
        retained.insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_desktop"},
        );
        assert!(read::<Document>(&document).is_ok());
        document.insert("document_schema_version", RENEWED_VERSION);
        assert!(read::<Document>(&document).is_err());
        document.insert("document_schema_version", RUNTIME_IMAGE_ORIGIN_VERSION);
        document
            .get_document_mut("record")
            .unwrap()
            .insert("lifecycle", doc! {"runtime_image_origin": Bson::Null});
        assert!(read::<Document>(&document).is_err());
    }

    #[test]
    fn machine_origin_has_its_own_rollback_envelope() {
        let mut document = record(MANAGED_MACHINE_ORIGIN_VERSION, Some("renewed_v1"), false);
        let retained = document.get_document_mut("record").unwrap();
        retained.insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_machine"},
        );
        assert!(read::<Document>(&document).is_ok());
        document.insert("document_schema_version", RUNTIME_IMAGE_ORIGIN_VERSION);
        assert!(read::<Document>(&document).is_err());
        document.insert("document_schema_version", MANAGED_MACHINE_ORIGIN_VERSION);
        document.get_document_mut("record").unwrap().insert(
            "lifecycle",
            doc! {"runtime_image_origin": "managed_machine", "custom_runtime": {}},
        );
        assert!(read::<Document>(&document).is_err());
    }

    #[test]
    fn proof_schema_rejects_mismatched_or_unknown_envelopes() {
        for document in [
            record(RENEWED_VERSION, Some("renewed_v1"), true),
            record(PREPARED_VERSION, None, false),
            record(1, Some("renewed_v1"), false),
            record(PREPARED_VERSION, Some("other"), true),
        ] {
            assert!(read::<Document>(&document).is_err());
        }
    }
}
