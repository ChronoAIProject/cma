//! Mongo persistence for sandbox aggregates.

use layer2_core::profiles::{content_digest, WorkspaceProfileRef, WorkspaceProfileSnapshot};
use layer2_core::sandbox::store::{
    SandboxAdmissionName, SandboxAdmissionReplay, SandboxStoreError,
};
use layer2_core::sandbox::{Sandbox, SandboxOrigin};
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::IndexOptions;
use mongodb::IndexModel;

use super::admission_replay::rules::{
    admitted_workspace_profile_digest, admitted_workspace_profile_identity,
    stored_admission_metadata, AdmissionMetadata, ReplayOrigin, StoredAdmissionFingerprint,
    StoredAdmissionName,
};
use super::records::{nullable, record_bson, signed};
use crate::legacy_finalization::validate_document;

pub mod rules;
use rules::{
    admitted_profile_agrees, new_row, origin_key_admitted, replacement_row_allowed, row_route,
    sandbox_identity_matches, sandbox_progress_matches, sandbox_row_agrees, sandbox_work_columns,
    work_hint_matches, NewRow, NewRowRefusal, RowRoute, SandboxIdentity, SandboxProgress,
    TextColumn,
};

/// The ordinary-work envelope and the detached Home check. Their owners are not in Core Store yet.
#[derive(Clone, Copy)]
pub struct SandboxRowSchema {
    /// The envelope version a Sandbox is written with.
    pub version: fn(&Sandbox) -> i64,
    /// Decode the record of a supported envelope.
    pub read: fn(&Document) -> Result<Sandbox, String>,
    /// Decode the record out of a private copy of the row.
    pub take: fn(&mut Document) -> Result<Sandbox, String>,
    /// Attach the operation columns to the decoded Sandbox.
    pub hydrate: fn(&mut Sandbox, &Document) -> Result<(), SandboxStoreError>,
    /// Write the runtime generation column.
    pub add_generation: fn(&Sandbox, &mut Document) -> Result<(), SandboxStoreError>,
    /// Compare the runtime generation column.
    pub generation_matches: fn(&Sandbox, &Document) -> Result<bool, SandboxStoreError>,
    /// Whether the row is held in quarantine.
    pub quarantined: fn(&Document) -> bool,
    /// Check the authority of a detached Home.
    pub detached_home: fn(&Document, &Sandbox) -> Result<(), SandboxStoreError>,
}

// formal: no decision — Return the existing literal index models around the drain index of the caller.
pub fn sandbox_indexes(revive_drain: IndexModel) -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "owner": 1, "name": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_name_live".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "retired_at": Bson::Null })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "origin_launch_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_trigger_launch".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "origin_type": "trigger" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "record.owner": 1, "record.origin.launch_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_record_owner_trigger_launch".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "record.origin.type": "trigger" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "work_pending": 1, "work_ready_at": 1, "work_lease_expires_at": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_due_work".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "status": 1, "updated_at": -1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_status_updated".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {
                "owner": 1,
                "status": 1,
                "runtime_version": 1,
                "_id": 1,
            })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_operator_inventory".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_page".to_string())
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "owner": 1, "status": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_status_page".to_string())
                    .build(),
            )
            .build(),
        revive_drain,
        IndexModel::builder()
            .keys(doc! { "owner": 1, "origin_operation_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_owner_lifecycle_operation".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "origin_type": "lifecycle" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "record.owner": 1, "record.origin.operation_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_record_owner_lifecycle_operation".to_string())
                    .unique(true)
                    .partial_filter_expression(doc! { "record.origin.type": "lifecycle" })
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "retired_at": 1, "_id": 1 })
            .options(
                IndexOptions::builder()
                    .name("sandboxes_global_live".to_string())
                    .build(),
            )
            .build(),
    ]
}

// formal: core — Write the row of a Sandbox without an origin, and refuse any other. | sandbox_storage::sandbox_records::rules::new_row
pub fn sandbox_document(
    sandbox: &Sandbox,
    last_seq: u64,
    schema: SandboxRowSchema,
) -> Result<Document, SandboxStoreError> {
    new_row(origin_key(sandbox), None).map_err(new_row_refusal)?;
    raw_sandbox_document(sandbox, last_seq, Bson::Null, Bson::Null, schema)
}

// formal: no decision — Borrow the original key of a Sandbox that was admitted for an origin.
fn origin_key(sandbox: &Sandbox) -> Option<&str> {
    sandbox.origin.replay_key().map(|(_, key)| key)
}

// formal: no decision — Name the refusal of a new row.
fn new_row_refusal(refusal: NewRowRefusal) -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction(match refusal {
        NewRowRefusal::NeedsAdmission => "origin-bound sandboxes require atomic admission",
        NewRowRefusal::Fingerprint => "sandbox admission fingerprint is invalid",
    })
}

// formal: core — Write the row of an admitted Sandbox with the metadata its origin requires. | sandbox_storage::sandbox_records::rules::new_row
pub fn admitted_sandbox_document(
    sandbox: &Sandbox,
    last_seq: u64,
    admission_name: &SandboxAdmissionName,
    admission_fingerprint: &str,
    schema: SandboxRowSchema,
) -> Result<Document, SandboxStoreError> {
    let row = new_row(origin_key(sandbox), Some(admission_fingerprint.as_bytes()))
        .map_err(new_row_refusal)?;
    let (name, fingerprint) = match row {
        NewRow::Plain => (Bson::Null, Bson::Null),
        NewRow::Admitted => {
            SandboxAdmissionReplay::new(
                sandbox.clone(),
                admission_name.clone(),
                admission_fingerprint.to_string(),
            )?;
            (
                record_bson(admission_name).map_err(SandboxStoreError::Corrupt)?,
                Bson::String(admission_fingerprint.to_string()),
            )
        }
    };
    raw_sandbox_document(sandbox, last_seq, name, fingerprint, schema)
}

// formal: core — Encode a valid Sandbox and index the exact ordinary-work lease, if present. | BSON Document and Sandbox aggregate | Render the work flag and lease time from the same checked result. | sandbox_storage::sandbox_records::rules::sandbox_work_columns
fn raw_sandbox_document(
    sandbox: &Sandbox,
    last_seq: u64,
    admission_name: Bson,
    admission_fingerprint: Bson,
    schema: SandboxRowSchema,
) -> Result<Document, SandboxStoreError> {
    sandbox.validate().map_err(|error| {
        SandboxStoreError::Corrupt(format!("sandbox aggregate is invalid: {error}"))
    })?;
    let (origin_type, origin_launch_id, origin_operation_id) = sandbox_origin_fields(sandbox)?;
    let lease = sandbox.work.lease.as_ref().map(|lease| &lease.expires_at);
    let (work_pending, lease_expires_at) = sandbox_work_columns(lease);
    let mut document = doc! {
        "_id": sandbox.id.as_str(),
        "document_schema_version": (schema.version)(sandbox),
        "owner": sandbox.owner.as_str(),
        "name": &sandbox.name,
        "origin_type": origin_type,
        "origin_launch_id": origin_launch_id,
        "origin_operation_id": origin_operation_id,
        "admission_name": admission_name,
        "admission_fingerprint": admission_fingerprint,
        "status": record_bson(&sandbox.status).map_err(SandboxStoreError::Corrupt)?,
        "runtime_version": nullable(
            sandbox.runtime.as_ref().map(|runtime| &runtime.runtime_version)
        ),
        "updated_at": &sandbox.updated_at,
        "retired_at": nullable(sandbox.retired_at.as_ref()),
        "purge_after": nullable(sandbox.purge_after.as_ref()),
        // Numbered operations are discovered by status and op_lease. Keep the
        // ordinary-work index entry for an existing ordinary claim.
        "work_pending": work_pending,
        "work_ready_at": &sandbox.work.ready_at,
        "work_lease_expires_at": nullable(lease_expires_at),
        "revision": signed(sandbox.revision, "sandbox revision")
            .map_err(SandboxStoreError::Corrupt)?,
        "last_seq": signed(last_seq, "sandbox event sequence")
            .map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(sandbox).map_err(SandboxStoreError::Corrupt)?,
    };
    (schema.add_generation)(sandbox, &mut document)?;
    Ok(document)
}

// formal: core — Refuse a quarantined row, and decode any other from its original bytes. | sandbox_storage::sandbox_records::rules::row_route
pub fn read_sandbox(
    document: &Document,
    schema: SandboxRowSchema,
) -> Result<Sandbox, SandboxStoreError> {
    if row_route((schema.quarantined)(document), true) == RowRoute::Refuse {
        return Err(SandboxStoreError::Corrupt(
            "retained Sandbox is quarantined".into(),
        ));
    }
    let sandbox = (schema.read)(document).map_err(SandboxStoreError::Corrupt)?;
    validate_sandbox_record(document, sandbox, schema)
}

// formal: core — Consume the record of an ordinary row, and leave a sealed or quarantined one whole. | sandbox_storage::sandbox_records::rules::row_route
pub fn read_list_sandbox(
    document: &mut Document,
    schema: SandboxRowSchema,
) -> Result<Sandbox, SandboxStoreError> {
    // The historical retirement seal requires the original, unmodified BSON.
    let sealed = document.contains_key("channel_retirement_finalization");
    if row_route((schema.quarantined)(document), sealed) != RowRoute::Consume {
        return read_sandbox(document, schema);
    }
    let sandbox = (schema.take)(document).map_err(SandboxStoreError::Corrupt)?;
    validate_sandbox_record(document, sandbox, schema)
}

// formal: core — Refuse a decoded Sandbox when any column of its row says something else. | BSON Document and runtime generation reader | A row of another Sandbox is refused before its generation is read. Also decided by sandbox_storage::sandbox_records::rules::sandbox_identity_matches, sandbox_storage::sandbox_records::rules::sandbox_progress_matches, sandbox_storage::sandbox_records::rules::work_hint_matches. | sandbox_storage::sandbox_records::rules::sandbox_row_agrees
fn validate_sandbox_record(
    document: &Document,
    mut sandbox: Sandbox,
    schema: SandboxRowSchema,
) -> Result<Sandbox, SandboxStoreError> {
    (schema.hydrate)(&mut sandbox, document)?;
    sandbox.validate().map_err(|error| {
        SandboxStoreError::Corrupt(format!("stored sandbox is invalid: {error}"))
    })?;
    (schema.detached_home)(document, &sandbox)?;
    let revision =
        signed(sandbox.revision, "sandbox revision").map_err(SandboxStoreError::Corrupt)?;
    let (origin_type, origin_launch_id, origin_operation_id) = sandbox_origin_fields(&sandbox)?;
    let text = |field| document.get_str(field).ok();
    let column = |field| text_column(document, field);
    let identity_matches = sandbox_identity_matches(
        SandboxIdentity {
            id: text("_id"),
            owner: text("owner"),
            name: text("name"),
            status: text("status"),
            origin_type: text("origin_type"),
            origin_launch: column("origin_launch_id"),
            origin_operation: column("origin_operation_id"),
            runtime_version: column("runtime_version"),
        },
        SandboxIdentity {
            id: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            name: &sandbox.name,
            status: sandbox.status.as_str(),
            origin_type,
            origin_launch: origin_launch_id.as_str(),
            origin_operation: origin_operation_id.as_str(),
            runtime_version: sandbox
                .runtime
                .as_ref()
                .map(|runtime| runtime.runtime_version.as_str()),
        },
    );
    let lease = sandbox.work.lease.as_ref();
    let progress_matches = sandbox_progress_matches(
        SandboxProgress {
            updated_at: text("updated_at"),
            work_ready_at: text("work_ready_at"),
            revision: document.get_i64("revision").ok(),
            retired_at: column("retired_at"),
            purge_after: column("purge_after"),
            lease_expires_at: column("work_lease_expires_at"),
        },
        SandboxProgress {
            updated_at: &sandbox.updated_at,
            work_ready_at: &sandbox.work.ready_at,
            revision,
            retired_at: sandbox.retired_at.as_deref(),
            purge_after: sandbox.purge_after.as_deref(),
            lease_expires_at: lease.map(|lease| lease.expires_at.as_str()),
        },
    );
    // Historical rows can still carry an unclaimed queue hint.
    let hint_matches = work_hint_matches(document.get_bool("work_pending").ok(), lease.is_some());
    let agrees = sandbox_row_agrees(
        identity_matches,
        || (schema.generation_matches)(&sandbox, document),
        progress_matches,
        hint_matches,
    )?;
    if !agrees {
        return Err(SandboxStoreError::Corrupt(
            "sandbox query fields disagree with its aggregate".into(),
        ));
    }
    read_admission_replay_metadata(document, &sandbox)?;
    validate_document(document, &sandbox).map_err(|_| {
        SandboxStoreError::Corrupt("Channel retirement finalization is inconsistent".into())
    })?;
    Ok(sandbox)
}

// formal: blocked — Read the stored text column. | BSON value | The driver distinguishes missing, null, text and every other type. | sandbox_records::sandbox_text_columns_distinguish_missing_null_text_and_other
fn text_column<'a>(document: &'a Document, field: &str) -> TextColumn<'a> {
    match document.get(field) {
        None => TextColumn::Missing,
        Some(Bson::Null) => TextColumn::Null,
        Some(Bson::String(text)) => TextColumn::Text(text),
        Some(_) => TextColumn::Other,
    }
}

// formal: core — Read the replay of a Sandbox that was admitted for its origin. | sandbox_storage::admission_replay::rules::stored_admission_metadata
pub fn read_sandbox_admission_replay(
    document: &Document,
    schema: SandboxRowSchema,
) -> Result<SandboxAdmissionReplay, SandboxStoreError> {
    let sandbox = read_sandbox(document, schema)?;
    read_admission_replay_metadata(document, &sandbox)?.ok_or_else(|| {
        SandboxStoreError::Corrupt("manual sandbox cannot be an origin replay".into())
    })
}

// formal: core — Name the origin columns of a Sandbox and refuse an unusable origin key. | sandbox_storage::sandbox_records::rules::origin_key_admitted
pub fn sandbox_origin_fields(
    sandbox: &Sandbox,
) -> Result<(&'static str, Bson, Bson), SandboxStoreError> {
    if let Some(key) = origin_key(sandbox) {
        if !origin_key_admitted(key) {
            return Err(SandboxStoreError::Corrupt(
                "stored sandbox admission origin is invalid".into(),
            ));
        }
    }
    Ok(match &sandbox.origin {
        SandboxOrigin::Manual => ("manual", Bson::Null, Bson::Null),
        SandboxOrigin::Trigger { launch_id } => {
            ("trigger", Bson::String(launch_id.clone()), Bson::Null)
        }
        SandboxOrigin::Lifecycle { operation_id } => {
            ("lifecycle", Bson::Null, Bson::String(operation_id.clone()))
        }
    })
}

// formal: core — Accept the admission metadata only when it fits the origin of the Sandbox. | sandbox_storage::admission_replay::rules::stored_admission_metadata
fn read_admission_replay_metadata(
    document: &Document,
    sandbox: &Sandbox,
) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
    let origin = match &sandbox.origin {
        SandboxOrigin::Manual => ReplayOrigin::Manual,
        SandboxOrigin::Trigger { launch_id } => ReplayOrigin::Trigger(launch_id),
        SandboxOrigin::Lifecycle { operation_id } => ReplayOrigin::Lifecycle(operation_id),
    };
    let name = match document.get("admission_name") {
        Some(name @ Bson::Null) => StoredAdmissionName::Null(name),
        Some(name) => StoredAdmissionName::Value(name),
        None => StoredAdmissionName::Missing,
    };
    let fingerprint = match document.get("admission_fingerprint") {
        Some(Bson::Null) => StoredAdmissionFingerprint::Null,
        Some(Bson::String(fingerprint)) => StoredAdmissionFingerprint::Text(fingerprint),
        _ => StoredAdmissionFingerprint::Other,
    };
    match stored_admission_metadata(origin, name, fingerprint) {
        AdmissionMetadata::Manual => Ok(None),
        AdmissionMetadata::Durable { name, fingerprint } => {
            let name = mongodb::bson::deserialize_from_bson::<SandboxAdmissionName>(name.clone())
                .map_err(|error| {
                SandboxStoreError::Corrupt(format!("sandbox admission name is invalid: {error}"))
            })?;
            SandboxAdmissionReplay::from_retained(sandbox.clone(), name, fingerprint.to_owned())
                .map(Some)
        }
        AdmissionMetadata::Disagreement => Err(SandboxStoreError::Corrupt(
            "sandbox admission metadata disagrees with its origin".into(),
        )),
    }
}

// formal: core — Encode the replacement of a row, unless its retirement archive is pending. | sandbox_storage::sandbox_records::rules::replacement_row_allowed
pub fn sandbox_replacement_fields(
    sandbox: &Sandbox,
    schema: SandboxRowSchema,
) -> Result<Document, SandboxStoreError> {
    let archive = sandbox.lifecycle.retirement_archive.as_ref();
    if !replacement_row_allowed(archive.map(|gate| gate.verified.as_ref())) {
        return Err(SandboxStoreError::Conflict);
    }
    let mut fields = raw_sandbox_document(sandbox, 0, Bson::Null, Bson::Null, schema)?;
    fields.remove("_id");
    fields.remove("last_seq");
    fields.remove("admission_name");
    fields.remove("admission_fingerprint");
    Ok(fields)
}

// formal: core — Accept the exact Workspace profile revision with the digest of its content. | Layer 2 profile content | The content is validated and its digest computed from the same value. Also decided by sandbox_storage::admission_replay::rules::admitted_workspace_profile_identity, sandbox_storage::admission_replay::rules::admitted_workspace_profile_digest. | sandbox_storage::sandbox_records::rules::admitted_profile_agrees
pub fn valid_admitted_workspace_profile(
    profile: &WorkspaceProfileSnapshot,
    reference: Option<&WorkspaceProfileRef>,
) -> bool {
    let reference = reference.map(|reference| (reference.id.as_str(), reference.revision));
    admitted_profile_agrees(
        admitted_workspace_profile_identity(profile.id.as_str(), profile.revision, reference),
        profile.content.validate().is_ok(),
        admitted_workspace_profile_digest(
            &profile.digest,
            content_digest(&profile.content).as_deref().ok(),
        ),
    )
}
