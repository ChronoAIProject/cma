//! What the retained original of an archived Sandbox proves before its release.

use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::SandboxStoreError, Sandbox, SandboxEventKind, SandboxHome,
};
use layer3_adapter::permanent_custody::digest;
use mongodb::bson::{
    deserialize_from_bson, deserialize_from_slice, doc, serialize_to_vec, spec::BinarySubtype,
    Binary, Bson, DateTime, Document,
};

use super::{
    evidence::{pending, ADMITTED, ORIGINAL},
    original_rules::{
        archive_admission_unchanged, archive_fence_held, archive_intent_accepted,
        archive_lease_continued, archive_original_bound, archive_release_millis,
        archive_release_window, archive_source_owned, ArchiveBinding, ArchiveIntent,
    },
    ExclusionReceipt, Request, Result, REFUSED,
};
use crate::{rules::finish_archive, sandbox_storage::event_records::read_event};

/// The application's readers of one Sandbox row.
#[derive(Clone, Copy)]
pub struct OriginalReaders {
    pub sandbox: fn(&Document) -> std::result::Result<Sandbox, SandboxStoreError>,
    /// The fence under which the retirement of this row was first admitted.
    pub origin_fence: fn(&Document, &ActiveOpLease) -> Option<u64>,
}

/// Read an archived Sandbox that belongs to this request.
// formal: core — Bind the stored gate and the kept request bytes to the request, and an unfinished archive to the record that was admitted. | BSON, Serde and the application's Sandbox reader | Digest the original bytes. Also decided by retirement_archive::original_rules::archive_admission_unchanged. | retirement_archive::original_rules::archive_original_bound
pub fn accepted(
    row: &Document,
    request: &Request,
    bytes: &[u8],
    readers: OriginalReaders,
) -> Result<Sandbox> {
    let parent = (readers.sandbox)(row).map_err(|_| REFUSED)?;
    let gate = parent
        .lifecycle
        .retirement_archive
        .as_ref()
        .ok_or(REFUSED)?;
    let original = row.get_document(ORIGINAL).map_err(|_| REFUSED)?;
    let plan = digest(bytes);
    if !archive_original_bound(
        ArchiveBinding {
            operation: &gate.operation_id,
            plan: &gate.plan_sha256,
            source: &gate.source_sha256,
            exclusion: &gate.exclusion_sha256,
            sandbox: parent.id.as_str(),
        },
        ArchiveBinding {
            operation: &request.operation_id,
            plan: &plan,
            source: &request.source_sha256,
            exclusion: &request.exclusion_sha256,
            sandbox: &request.sandbox_id,
        },
        original.get("request") == Some(&binary(bytes)),
    ) {
        return Err(REFUSED);
    }
    if parent.retirement_archive_pending() {
        let admitted = row.get_str(ADMITTED).map_err(|_| REFUSED)?;
        let record = row.get_document("record").map_err(|_| REFUSED)?;
        let record = digest(&serialize_to_vec(record).map_err(|_| REFUSED)?);
        if !archive_admission_unchanged(
            request.expected_revision,
            parent.revision,
            admitted,
            &record,
        ) {
            return Err(REFUSED);
        }
    }
    Ok(parent)
}

/// Keep exact bytes in a row.
// formal: no decision — Wrap the bytes without a change.
pub fn binary(bytes: &[u8]) -> Bson {
    Bson::Binary(Binary {
        subtype: BinarySubtype::Generic,
        bytes: bytes.to_vec(),
    })
}

/// The fence of a retirement that runs and has released the slot of its owner.
// formal: core — Accept only the running retirement of a row without an owner slot. | BSON and Serde | Decode the stored lease and read the released slot. | retirement_archive::original_rules::archive_fence_held
pub fn retirement_fence(row: &Document) -> Result<u64> {
    let lease = stored_lease(row)?;
    archive_fence_held(
        lease.op_kind,
        lease.phase,
        lease.op_fence,
        row.get_bool("owner_slot_released").ok(),
    )
    .ok_or(REFUSED)
}

// formal: blocked — Decode the lease of a row and refuse every other shape. | BSON and Serde | No choice here: a missing or malformed lease is refused. | retirement_archive_original::only_a_running_retirement_holds_the_fence
fn stored_lease(row: &Document) -> Result<ActiveOpLease> {
    let lease = row.get("op_lease").ok_or(REFUSED)?;
    deserialize_from_bson(lease.clone()).map_err(|_| REFUSED)
}

/// The fence of a leased row, or none for a row without a lease.
// formal: blocked — Read an absent or empty lease as no lease, and check every other one. | BSON | retirement_archive::original_rules::archive_fence_held decides for each lease; only the shape is chosen here. | retirement_archive_original::only_a_running_retirement_holds_the_fence
pub fn leased_fence(row: &Document) -> Result<Option<u64>> {
    match row.get("op_lease") {
        None | Some(Bson::Null) => Ok(None),
        Some(_) => retirement_fence(row).map(Some),
    }
}

/// Whether the row of an archived Sandbox still waits for its release.
// formal: core — Verify the seal of the original only after its binding to the request. | BSON and the application's readers | The stored receipt is compared after both. Also decided by retirement_archive::evidence_rules::receipt_plan. | rules::finish_archive
pub fn archive_pending(row: &Document, readers: OriginalReaders) -> Result<bool> {
    pending(row, |row, request, bytes| {
        let bound = accepted(row, request, bytes, readers).map(drop);
        finish_archive(bound, || verify_original_seal(row, request, readers)).map(drop)
    })
}

/// Prove that the current retirement is the one that was archived.
// formal: core — Bind the original source to the request and its owner, and then its lease to the lease of the row. | BSON, Serde, SHA-256 and the application's readers | An original without a lease proves its retirement by the stored event. Also decided by retirement_archive::original_rules::archive_source_owned, retirement_archive::original_rules::archive_intent_accepted. | retirement_archive::original_rules::archive_lease_continued
pub fn verify_original_seal(
    row: &Document,
    request: &Request,
    readers: OriginalReaders,
) -> Result<()> {
    let evidence = row.get_document(ORIGINAL).map_err(|_| REFUSED)?;
    let source = evidence.get_binary_generic("source").map_err(|_| REFUSED)?;
    if digest(source) != request.source_sha256 {
        return Err(REFUSED);
    }
    let original: Document = deserialize_from_slice(source).map_err(|_| REFUSED)?;
    if !archive_source_owned(
        original.get_str("_id").ok(),
        &request.sandbox_id,
        original.get("owner") == row.get("owner"),
    ) {
        return Err(REFUSED);
    }
    let leased = original
        .get("op_lease")
        .is_some_and(|lease| *lease != Bson::Null);
    let accepted = if leased {
        let admitted = stored_lease(&original)?;
        let current = stored_lease(row)?;
        let origin = |row, lease| (readers.origin_fence)(row, lease).ok_or(REFUSED);
        archive_lease_continued(
            retirement_fence(&original).is_ok(),
            (&admitted.op_id, origin(&original, &admitted)?),
            (&current.op_id, origin(row, &current)?),
        )
    } else {
        let intent = evidence.get_binary_generic("intent").map_err(|_| REFUSED)?;
        let parent = (readers.sandbox)(&original).map_err(|_| REFUSED)?;
        let event: Document = deserialize_from_slice(intent).map_err(|_| REFUSED)?;
        let event = read_event(&event).map_err(|_| REFUSED)?;
        let home = parent
            .lifecycle
            .home
            .as_deref()
            .and_then(SandboxHome::attachment)
            .ok_or(REFUSED)?
            .identity()
            .map_err(|_| REFUSED)?;
        archive_intent_accepted(ArchiveIntent {
            status: parent.status,
            to: match event.kind {
                SandboxEventKind::StatusChanged { to, .. } => Some(to),
                _ => None,
            },
            revisions: (parent.revision, request.expected_revision),
            homes: (&home, &request.home_identity),
            intents: (&digest(intent), &request.retirement_intent_sha256),
            sandboxes: (event.sandbox_id.as_str(), parent.id.as_str()),
        })
    };
    if accepted {
        Ok(())
    } else {
        Err(REFUSED)
    }
}

/// Match the archived Sandbox only while the release authority is valid by the database clock.
// formal: core — Open the release at its first second and close it at its last. | BSON document and the database clock | Name the exact operation and authority of the gate. Also decided by retirement_archive::original_rules::archive_release_millis. | retirement_archive::original_rules::archive_release_window
pub fn release_filter(request: &Request, authority: &ExclusionReceipt) -> Result<Document> {
    let time = |value: &str| {
        layer2_core::seconds_from_rfc3339(value)
            .and_then(archive_release_millis)
            .map(DateTime::from_millis)
            .ok_or(REFUSED)
    };
    let window =
        archive_release_window(time(&authority.qualified_at)?, time(&authority.expires_at)?);
    Ok(doc! {
        "_id": &request.sandbox_id,
        "record.lifecycle.retirement_archive.operation_id": &request.operation_id,
        "record.lifecycle.retirement_archive.exclusion_sha256": &request.exclusion_sha256,
        "$expr": {"$and": [
            { (window.opened): [window.from, "$$NOW"] },
            { (window.open): ["$$NOW", window.until] },
        ]}
    })
}
