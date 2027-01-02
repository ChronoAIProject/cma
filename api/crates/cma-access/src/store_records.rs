//! Indexed projections for resource ownership and share records.

use bson::{doc, Bson, Document};
use cma_types::{
    resource_access::{ResourceOwner, ResourceShare},
    SandboxId, SubjectId,
};

pub use crate::rules::{
    personal_scope_root_valid, personal_snapshot_root_only, policy_incarnation,
    policy_sidecar_valid, retained_scope_shares_valid, scope_share_header, PolicyIncarnation,
    PolicyOrganizationEvidence, ScopeShareHeader,
};
use crate::rules::{index_projection_matches, policy_owner_index, projected_index_field, share_index};

/// Encode the indexed fields of the validated policy sidecar.
// formal: blocked — Encode the supplied policy identity and index. | BSON | bson::doc! encodes the fixed keys and policy_owner_index proves the owner values. | store_records::resource_indexes_preserve_authority_fields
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
// formal: blocked — Encode the retained share and its indexed fields. | BSON | bson::doc! encodes the exact keys and iterator projection serializes accepted subjects in stored order. share_index proves selector identity, revocation and optional subjects. | store_records::resource_indexes_preserve_authority_fields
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
// formal: blocked — Compare the actual BSON values with the required projection. | BSON | Read every expected field label and compare each required BSON value. index_projection_matches decides the complete projection; the decoded payload needs no BSON equality check. | store_records::resource_indexes_preserve_authority_fields
pub fn projection_matches(document: &Document, expected: &Document) -> bool {
    let fields: Vec<_> = expected
        .iter()
        .map(|(key, value)| {
            (
                key.as_str(),
                projected_index_field(key) && document.get(key) == Some(value),
            )
        })
        .collect();
    index_projection_matches(&fields)
}
