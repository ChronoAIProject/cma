//! Session-taking desktop authority updates and exact-authority release.

use std::time::{Duration, UNIX_EPOCH};

use layer2_core::sandbox::store::{DesktopSessionRequest, SandboxStoreError};
use layer3_adapter::DesktopOwnership;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
    ClientSession,
};

use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod claim;
pub mod rules;
use rules::{
    exclusive_admission, exclusive_authority_fields, exclusive_authority_filter,
    exclusive_claim_evidence, exclusive_fresh_write, exclusive_parent_result,
    exclusive_parent_write, exclusive_reclaim_query, exclusive_release_result, exclusive_renewal,
    exclusive_renewal_write, exclusive_retained_row, exclusive_stamp_millis, ExclusiveAdmission,
    ExclusiveClaimEvidence, ExclusiveClaimEvidenceError, ExclusiveParentError, ExclusiveReclaim,
    ParentFence,
};

pub enum ExclusiveSessionError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl CoreStore {
    // formal: core — Admit a claim only as the first row, or after the latest retained lease has expired. The Wire validator keeps its own rule. | sandbox_storage::exclusive_sessions::rules::exclusive_admission
    pub async fn claim_exclusive_desktop_in(
        &self,
        request: &DesktopSessionRequest,
        previous: Option<&DesktopOwnership>,
        session: &mut ClientSession,
        work_query: fn(Document) -> Document,
    ) -> Result<DesktopOwnership, ExclusiveSessionError> {
        let runtime = mongodb::bson::serialize_to_bson(&request.runtime)
            .map_err(|_| ExclusiveSessionError::Domain(SandboxStoreError::Conflict))?;
        let (filter, update, projection) = parent_claim_documents(
            request.sandbox_id.as_str(),
            runtime,
            previous.map(|authority| authority.epoch),
        );
        // Both session admission and maintenance write this document in their
        // snapshot transaction. A phantom session cannot slip between proof and pause.
        let observed = self
            .sandboxes()
            .find_one_and_update(work_query(filter), update)
            .projection(projection)
            .return_document(ReturnDocument::After)
            .session(&mut *session)
            .await;
        let row = exclusive_parent_result(observed).map_err(|error| match error {
            ExclusiveParentError::Driver(error) => ExclusiveSessionError::Driver(error),
            ExclusiveParentError::Missing => {
                ExclusiveSessionError::Domain(SandboxStoreError::Conflict)
            }
        })?;
        // Both writes below take their values from this authority. A refused
        // epoch or clock therefore ends the claim before either of them.
        let authority = parent_claim_authority(&row, request)?;
        let now = stamp(authority.issued_at_ms);
        let expiry = stamp(authority.expires_at_ms);
        if let Some(previous) = previous {
            let (filter, update) = renewal_documents(
                previous,
                &now,
                authority.issued_at_ms,
                authority.expires_at_ms,
                &expiry,
            );
            let changed = self
                .sandbox_sessions()
                .update_one(filter, update)
                .session(&mut *session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
            if !exclusive_renewal(changed.matched_count) {
                return Err(ExclusiveSessionError::Domain(SandboxStoreError::Conflict));
            }
        } else {
            let (filter, update, document) = fresh_claim_documents(&authority, &expiry);
            // The parent fence serializes competing admissions. Combine the normal
            // empty-set check and insert; matching any retained row is a no-op,
            // leaving legacy exclusion and expiry inspection to this same snapshot.
            let inserted = self
                .sandbox_sessions()
                .update_one(filter, update)
                .upsert(true)
                .session(&mut *session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
            match exclusive_admission(
                &authority.session_id,
                inserted.upserted_id.as_ref().map(Bson::as_str),
                inserted.matched_count,
                inserted.modified_count,
            ) {
                ExclusiveAdmission::Inserted => return Ok(authority),
                ExclusiveAdmission::InspectRetained => {}
                ExclusiveAdmission::Unavailable => {
                    return Err(ExclusiveSessionError::Domain(unavailable()));
                }
            }
            // Existing evidence is the slow path. The expiry index supplies the
            // latest lease so an older row cannot hide a live legacy session.
            let (lookup, sort, projection, reclaim) =
                reclaim_documents(&authority.sandbox_id, &now);
            let latest = self
                .sandbox_sessions()
                .find_one(lookup)
                .sort(sort)
                .projection(projection)
                .session(&mut *session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
            match retained_reclaim(latest.as_ref(), &now) {
                ExclusiveReclaim::Unknown => {
                    return Err(ExclusiveSessionError::Domain(unavailable()));
                }
                ExclusiveReclaim::Live => {
                    return Err(ExclusiveSessionError::Domain(SandboxStoreError::Conflict));
                }
                ExclusiveReclaim::Expired => {}
            }
            // The permanent epoch is on the Sandbox. Reclaim expired evidence
            // only when the read proved it exists, without resetting that epoch.
            let reclaimed = self
                .sandbox_sessions()
                .delete_many(reclaim)
                .session(&mut *session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
            tracing::debug!(
                rows = reclaimed.deleted_count,
                "desktop expired evidence reclaimed"
            );
            self.sandbox_sessions()
                .insert_one(document)
                .session(session)
                .await
                .map_err(ExclusiveSessionError::Driver)?;
        }
        Ok(authority)
    }

    // formal: core — Apply the checked result routing to the Wire authority observation and the original majority delete. | Wire authority validator and MongoDB delete | Use the original conflict and availability errors in order. | sandbox_storage::exclusive_sessions::rules::exclusive_release_result
    pub async fn release_exclusive_desktop(
        &self,
        authority: &DesktopOwnership,
    ) -> Result<(), SandboxStoreError> {
        exclusive_release_result(authority.validate(), || SandboxStoreError::Conflict)?;
        let observed = self
            .sandbox_sessions()
            .delete_one(exact(authority))
            .write_concern(mongodb::options::WriteConcern::majority())
            .await;
        exclusive_release_result(observed, unavailable)
    }
}

// formal: core — Read the epoch and server clock of the updated parent, then refuse an authority the Wire validator rejects, such as epoch zero. That validator keeps its own rule. | sandbox_storage::exclusive_sessions::rules::exclusive_claim_evidence
pub fn parent_claim_authority(
    row: &Document,
    request: &DesktopSessionRequest,
) -> Result<DesktopOwnership, ExclusiveSessionError> {
    let evidence = exclusive_claim_evidence(row.get_i64("desktop_session_epoch").ok(), || {
        row.get_datetime("authority_now")
            .ok()
            .map(|clock| clock.timestamp_millis())
    })
    .map_err(|error| {
        ExclusiveSessionError::Domain(match error {
            ExclusiveClaimEvidenceError::Epoch => SandboxStoreError::Conflict,
            ExclusiveClaimEvidenceError::Clock => unavailable(),
        })
    })?;
    let authority = claim_authority(request, evidence);
    authority
        .validate()
        .map_err(|_| ExclusiveSessionError::Domain(SandboxStoreError::Conflict))?;
    Ok(authority)
}

// formal: core — Construct the ownership record from the actual request and parent evidence. | Wire ownership record | Preserve each original identifier, epoch and signed timestamp. | sandbox_storage::exclusive_sessions::rules::exclusive_authority_fields
pub fn claim_authority(
    request: &DesktopSessionRequest,
    evidence: ExclusiveClaimEvidence,
) -> DesktopOwnership {
    let fields = exclusive_authority_fields(
        request.sandbox_id.as_str(),
        &request.session_id,
        &request.runtime.runtime_id,
        request.runtime.boot_id.as_deref(),
        evidence,
    );
    DesktopOwnership {
        sandbox_id: fields.sandbox.to_owned(),
        session_id: fields.session.to_owned(),
        runtime_id: fields.runtime.to_owned(),
        boot_id: fields.boot.map(str::to_owned),
        epoch: fields.evidence.epoch,
        issued_at_ms: fields.evidence.issued_at_ms,
        expires_at_ms: fields.evidence.expires_at_ms,
    }
}

// formal: core — Apply the reclaim decision to the exact retained expiry text. | BSON Document | Missing or non-text expiry gives the original unavailable route. | sandbox_storage::exclusive_sessions::rules::exclusive_retained_row
pub fn retained_reclaim(row: Option<&Document>, now: &str) -> ExclusiveReclaim {
    let expiry = row.and_then(|row| row.get_str("lease_expires_at").ok());
    exclusive_retained_row(expiry, now.as_bytes())
}

// formal: core — Render the exact Active Sandbox and runtime-binding guard with the selected epoch effect. | BSON Document | Preserve the original activity increment and server-clock projection. | sandbox_storage::exclusive_sessions::rules::exclusive_parent_write
pub fn parent_claim_documents(
    sandbox: &str,
    runtime: Bson,
    previous: Option<u64>,
) -> (Document, Document, Document) {
    let plan = exclusive_parent_write(sandbox, runtime, DOCUMENT_SCHEMA_VERSION, previous);
    let (parent, id) = plan.parent;
    let (status, active) = plan.status;
    let (schema, version) = plan.schema;
    let (runtime, binding) = plan.runtime;
    let mut filter = doc! { parent: id, status: active, schema: version, runtime: binding };
    let mut increments = doc! { (plan.activity.0): plan.activity.1 };
    match plan.fence {
        ParentFence::Advance => {
            increments.insert(plan.epoch.0, plan.activity.1);
        }
        ParentFence::Keep(epoch) => {
            filter.insert(plan.epoch.0, epoch);
        }
    }
    let (epoch, include) = plan.epoch;
    let (clock, value) = plan.clock;
    (
        filter,
        doc! { (plan.increment): increments },
        doc! { epoch: include, clock: value },
    )
}

// formal: core — Render the exact Sandbox selector and insert-only Desktop write. | BSON Document and time formatting | The same authority and clock document is used for a reclaimed insert. | sandbox_storage::exclusive_sessions::rules::exclusive_fresh_write
pub fn fresh_claim_documents(
    authority: &DesktopOwnership,
    expiry: &str,
) -> (Document, Document, Document) {
    let plan = exclusive_fresh_write(
        &authority.sandbox_id,
        authority.issued_at_ms,
        authority.expires_at_ms,
        expiry,
    );
    let (parent, sandbox) = plan.parent;
    let (issued, issued_at_ms) = plan.issued;
    let (expires, expires_at_ms) = plan.expires;
    let (lease, expiry_text) = plan.expiry_text;
    let mut document = exact(authority);
    document.insert(issued, issued_at_ms);
    document.insert(expires, expires_at_ms);
    document.insert(lease, expiry_text);
    (
        doc! { parent: sandbox },
        doc! { (plan.insert_only): &document },
        document,
    )
}

// formal: core — Render the exact Sandbox lease read and inclusive expiry reclaim filter. | BSON Document | Keep descending latest expiry and the original narrow projection. | sandbox_storage::exclusive_sessions::rules::exclusive_reclaim_query
pub fn reclaim_documents(sandbox: &str, now: &str) -> (Document, Document, Document, Document) {
    let plan = exclusive_reclaim_query(sandbox, now);
    let (parent, id) = plan.parent;
    let (expiry, descending) = plan.sort;
    let (omit_id, omit) = plan.omit_id;
    let (field, include) = plan.project_expiry;
    let (lease_expiry, through, cutoff) = plan.through;
    (
        doc! { parent: id },
        doc! { expiry: descending },
        doc! { omit_id: omit, field: include },
        doc! { parent: id, lease_expiry: { through: cutoff } },
    )
}

// formal: core — Render the checked previous authority, live cutoff and renewal fields. | BSON Document | Keep the exact previous signed expiry and current observed clock before applying new expiry. | sandbox_storage::exclusive_sessions::rules::exclusive_renewal_write
pub fn renewal_documents(
    previous: &DesktopOwnership,
    now: &str,
    issued_at_ms: i64,
    expires_at_ms: i64,
    expiry: &str,
) -> (Document, Document) {
    let plan = exclusive_renewal_write(
        exact(previous),
        previous.expires_at_ms,
        now,
        issued_at_ms,
        expires_at_ms,
        expiry,
    );
    let mut filter = plan.authority;
    let (epoch_expiry, previous_expiry) = plan.previous_expiry;
    let (lease_expiry, after, cutoff) = plan.live;
    filter.insert(epoch_expiry, previous_expiry);
    filter.insert(lease_expiry, doc! { after: cutoff });
    let (issued_field, issued) = plan.issued;
    let (expiry_field, expires) = plan.expires;
    let (lease_expiry, text) = plan.expiry_text;
    let update = doc! { (plan.set): {
        issued_field: issued, expiry_field: expires, lease_expiry: text,
    } };
    (filter, update)
}

// formal: core — Render the original Desktop session authority and its signed BSON epoch. | BSON Document | Encode the supplied authority fields without changing their identity. | sandbox_storage::exclusive_sessions::rules::exclusive_authority_filter
pub fn exact(authority: &DesktopOwnership) -> Document {
    let plan = exclusive_authority_filter(
        &authority.session_id,
        &authority.sandbox_id,
        DOCUMENT_SCHEMA_VERSION,
        authority.epoch,
        &authority.runtime_id,
        authority.boot_id.as_deref(),
    );
    let (session, session_id) = plan.session;
    let (sandbox, sandbox_id) = plan.sandbox;
    let (schema, version) = plan.schema;
    let (epoch, number) = plan.epoch;
    let (runtime, runtime_id) = plan.runtime;
    let (boot, boot_id) = plan.boot;
    doc! {
        session: session_id, sandbox: sandbox_id, schema: version,
        epoch: number, runtime: runtime_id, boot: boot_id.map_or(Bson::Null, Bson::from),
    }
}

// formal: core — Clamp the original milliseconds before the existing time formatter. | SystemTime formatting | Use the checked epoch floor. | sandbox_storage::exclusive_sessions::rules::exclusive_stamp_millis
pub fn stamp(millis: i64) -> String {
    layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_millis(exclusive_stamp_millis(millis)))
}

// formal: no decision — Return the fixed public Desktop storage error.
pub fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("shared desktop session authority unavailable".into())
}
