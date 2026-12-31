//! Parent Sandbox custody for the Active image update admission.

use super::ApplyError;
use crate::{agent_access_requests::worker_rules::exactly_one_match, CoreStore};
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, Sandbox, SandboxLifecycleBlocker, SandboxStatus, SandboxStoreError,
};
use mongodb::{
    bson::{self, doc, Bson, Document},
    ClientSession, Collection,
};
use std::future::Future;

pub mod rules;
use rules::{
    credential_epoch, image_admission_conflict, image_admission_filter_fields, AdmissionFence,
    CredentialReceiver, ImageAdmissionCheck,
};

/// Qualify the observed receiver epoch before constructing the admission write.
// formal: core — Decode the original credential grant and apply the receiver epoch rule. | sandbox_transactions::image_update_admission::rules::credential_epoch
pub fn receiver_epoch(
    row: &Document,
    current: &Sandbox,
    member: &str,
    observed_epoch: i64,
) -> Result<i64, ApplyError> {
    let previous = current
        .operation_lease()
        .map(|lease| lease.owner_member.as_str());
    let grant = match row.get("active_credential_receiver") {
        None | Some(Bson::Null) => CredentialReceiver::Absent,
        Some(Bson::Document(grant)) => {
            let epoch = match grant.get("epoch") {
                Some(Bson::Int32(epoch)) => Some(i64::from(*epoch)),
                Some(Bson::Int64(epoch)) => Some(*epoch),
                _ => None,
            };
            CredentialReceiver::Grant {
                epoch,
                member: grant.get_str("member").ok(),
            }
        }
        _ => CredentialReceiver::Malformed,
    };
    credential_epoch(observed_epoch, previous, grant, member).ok_or_else(conflict)
}

pub struct ImageAdmissionWrite<'a> {
    pub current: &'a Sandbox,
    pub row: &'a Document,
    pub lease: &'a ActiveOpLease,
    pub epoch: i64,
    pub fields: Document,
    pub reset: Document,
}

// formal: core — Render the existing ordered same-session admission operands. | sandbox_transactions::image_update_admission::rules::image_admission_filter_fields
fn admission_predicate(
    row: &Document,
    owner: &str,
    revision: u64,
    epoch: i64,
    lease: &ActiveOpLease,
) -> Result<Document, ApplyError> {
    let plan = image_admission_filter_fields(epoch, lease.lease_until_ms, lease.deadline_at_ms);
    let previous = row.get(plan.stored_lease).cloned().unwrap_or(Bson::Null);
    let revision = cma_kit_mongo::signed(revision, plan.revision_error).map_err(corrupt)?;
    let checks = plan.checks.map(|check| match check {
        ImageAdmissionCheck::UnchangedLease { path } => {
            doc! { "$eq": [{ "$ifNull": [path, null] }, { "$literal": &previous }] }
        }
        ImageAdmissionCheck::UnchangedEpoch {
            path,
            default,
            expected,
        } => {
            doc! { "$eq": [{ "$ifNull": [path, default] }, expected] }
        }
        ImageAdmissionCheck::Before { clock, cutoff_ms } => {
            doc! { "$lt": [{ "$toLong": clock }, cutoff_ms] }
        }
    });
    Ok(doc! {
        (plan.owner): owner,
        (plan.revision): revision,
        "$expr": { "$and": Vec::from(checks) },
    })
}

impl CoreStore {
    /// Write the supplied parent mutation on the caller's session.
    // formal: core — Use the retained fence and admit exactly one matching write. | agent_access_requests::worker_rules::exactly_one_match, sandbox_transactions::image_update_admission::rules::image_admission_conflict
    pub async fn stage_active_image_admission<'a, F>(
        &self,
        session: &'a mut ClientSession,
        mut write: ImageAdmissionWrite<'a>,
        legacy_filter: impl FnOnce(&str, Option<u64>, &str, Document) -> Result<Document, ApplyError>,
        read_fence: impl FnOnce(Collection<Document>, &'a mut ClientSession, &'a str, u64) -> F,
    ) -> Result<(), ApplyError>
    where
        F: Future<Output = Result<AdmissionFence, ApplyError>> + Send,
    {
        write.fields.insert(
            "op_lease",
            bson::serialize_to_bson(write.lease).map_err(|error| corrupt(error.to_string()))?,
        );
        let expected_fence = write.current.operation_lease().map(|lease| lease.op_fence);
        let filter = legacy_filter(
            write.current.id.as_str(),
            expected_fence,
            write.current.status.as_str(),
            admission_predicate(
                write.row,
                write.current.owner.as_str(),
                write.current.revision,
                write.epoch,
                write.lease,
            )?,
        )?;
        let sandbox = self.sandboxes();
        let result = sandbox
            .update_one(filter, doc! { "$set": write.fields, "$unset": write.reset })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if exactly_one_match(result.matched_count) {
            return Ok(());
        }
        let fence = read_fence(
            sandbox,
            session,
            write.current.id.as_str(),
            expected_fence.unwrap_or_default(),
        )
        .await?;
        Err(if image_admission_conflict(fence) {
            conflict()
        } else {
            superseded(write.current.status)
        })
    }
}

// formal: no decision — Preserve the lifecycle-busy error at the supplied status.
pub fn superseded(status: SandboxStatus) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::LifecycleBusy {
        status,
        reason: SandboxLifecycleBlocker::WorkInProgress,
    })
}

// formal: no decision — Construct the existing conflict error.
fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

// formal: no decision — Preserve the original corruption detail.
fn corrupt(detail: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_admission_predicate_keeps_all_operands_in_order() {
        let lease: ActiveOpLease = bson::deserialize_from_document(doc! {
            "op_id": "image-op",
            "op_kind": "update_sandbox_image",
            "op_fence": 9_i64,
            "admitted_fence": 9_i64,
            "owner_member": "member",
            "phase": "executing",
            "lease_until_ms": 17_i64,
            "deadline_at_ms": 23_i64,
        })
        .unwrap();
        let previous = doc! { "op_id": "previous", "op_fence": 8_i64 };
        let row = doc! { "op_lease": &previous };
        let actual = admission_predicate(&row, "owner-a", 7, 4, &lease).unwrap();
        let expected = doc! {
            "owner": "owner-a",
            "revision": 7_i64,
            "$expr": { "$and": [
                { "$eq": [{ "$ifNull": ["$op_lease", null] }, { "$literal": &previous }] },
                { "$eq": [{ "$ifNull": ["$owner_epoch", 1_i64] }, 4_i64] },
                { "$lt": [{ "$toLong": "$$NOW" }, 17_i64] },
                { "$lt": [{ "$toLong": "$$NOW" }, 23_i64] },
            ] },
        };
        assert_eq!(
            bson::serialize_to_vec(&actual).unwrap(),
            bson::serialize_to_vec(&expected).unwrap(),
        );
        assert!(matches!(
            admission_predicate(&row, "owner-a", u64::MAX, 4, &lease),
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
                if message == "image update revision exceeds the BSON integer range"
        ));
    }
}
