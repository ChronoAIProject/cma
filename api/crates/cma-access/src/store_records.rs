//! Indexed projections for resource ownership and share records.

use bson::{doc, Bson, Document};
use cma_types::{
    resource_access::{ResourceOwner, ResourceShare},
    SandboxId, SubjectId,
};

pub use crate::rules::{
    personal_scope_root_valid, personal_snapshot_root_only, policy_incarnation, policy_sidecar_valid,
    retained_scope_shares_valid, scope_share_header, PolicyIncarnation, PolicyOrganizationEvidence,
    ScopeShareHeader,
};
use crate::rules::{policy_owner_index, projected_index_field, share_index};

/// Encode the indexed fields of the validated policy sidecar.
// formal: core — Encode the supplied policy identity and proved indexed owner. | rules::policy_owner_index
pub fn policy_fields(
    sandbox: &SandboxId,
    owner: &ResourceOwner,
    revision: i64,
    schema_version: i64,
) -> Document {
    let (kind, subject) = policy_owner_index(owner);
    doc! {
        "_id": sandbox.as_str(),
        "document_schema_version": schema_version,
        "owner_kind": kind,
        "owner_subject": subject.as_str(),
        "revision": revision,
    }
}

/// Encode the complete share envelope using the caller's validated wire payload.
// formal: core — Encode the proved share selector, revocation and accepted subjects. | rules::share_index
pub fn share_document(
    sandbox: &SandboxId,
    share: &ResourceShare,
    revision: i64,
    schema_version: i64,
    record: Bson,
) -> Document {
    let index = share_index(share);
    let mut document = doc! {
        "_id": &share.id,
        "document_schema_version": schema_version,
        "sandbox_id": sandbox.as_str(),
        "selector_kind": index.selector_kind,
        "selector_id": index.selector_id,
        "target_org_id": share.target_org_id.as_str(),
        "revoked": index.revoked,
        "revision": revision,
        "record": record,
    };
    // Only link records carry the additive accepted-subject index.
    if let Some(subjects) = index.accepted_subjects {
        document.insert(
            "accepted_subjects",
            subjects.iter().map(SubjectId::as_str).collect::<Vec<_>>(),
        );
    }
    document
}

/// Check every required projected field against the decoded record.
// formal: core — Compare BSON equality for exactly the indexed fields named by the rule. | rules::projected_index_field
pub fn projection_matches(document: &Document, expected: &Document) -> bool {
    for (key, value) in expected {
        if projected_index_field(key) && document.get(key) != Some(value) {
            return false;
        }
    }
    true
}
