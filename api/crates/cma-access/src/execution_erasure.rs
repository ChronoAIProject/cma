//! BSON attribution retained with resource execution records.

use bson::{doc, Bson, Document};
use cma_runtime_wire::resource_execution_protocol::OpaqueId;
use cma_types::{resource_access::ResourceOwner, SubjectId};
use serde::Deserialize;

use crate::{
    revocations::{ExecutionError, ExecutionResult},
    rules::erasure_attribution,
};

pub use crate::rules::{
    check_retained_erasure_owner, check_retained_grant_origin, check_retained_member_target,
    check_retained_revocation_keys, erasure_barrier_matches, erasure_barrier_updated,
    erasure_effect, erasure_effects_complete, erasure_effects_deleted,
    erasure_family_count_matches, erasure_family_scan, erasure_ids_deleted,
    erasure_key_count_supported, erasure_key_field_supported, erasure_key_fields_supported,
    erasure_member_generation, erasure_member_removable, erasure_operation_has_origin,
    erasure_operation_observed, erasure_operation_removable, matches_erasure_actor, member_erasure,
    owns_erasure_sandbox, retained_erasure_basis, retained_grant_keys, retained_grant_pair,
    same_erasure_scope, ErasureEffect, ErasureEffectIdentity, ErasureMemberGeneration,
    ErasureMemberIdentity, FamilyErasureScan, MemberErasure, RetainedErasureKeys,
    RetainedErasureOwner,
};

pub const ERASURE_KEYS: &str = "erasure_keys_v1";

/// The additive attribution stored on an execution record.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasureKeys {
    pub sandbox_id: OpaqueId,
    pub actor_subject: Option<OpaqueId>,
    pub owner_subject: Option<OpaqueId>,
    pub share_id: Option<OpaqueId>,
}

impl ErasureKeys {
    // formal: no decision — Borrow the exact decoded identifiers without changing their presence or text.
    pub fn retained_keys(&self) -> RetainedErasureKeys<'_> {
        RetainedErasureKeys {
            sandbox_id: self.sandbox_id.as_str(),
            owner_subject: self.owner_subject.as_ref().map(OpaqueId::as_str),
            actor_subject: self.actor_subject.as_ref().map(OpaqueId::as_str),
            share_id: self.share_id.as_ref().map(OpaqueId::as_str),
        }
    }
}

/// Check the retained envelope and decode any additive attribution.
// formal: blocked — Check the complete BSON envelope and decode its attribution. | BSON and Serde | erasure_key_count_supported proves the field count before the fields are collected and erasure_key_fields_supported proves the limits and string requirement of all fields before the BSON equality and typed decoder. | execution_erasure::erasure_key_envelopes_preserve_legacy_rows_and_typed_attribution
pub fn read_keys(
    document: &Document,
    mut expected: Document,
) -> ExecutionResult<Option<ErasureKeys>> {
    let fields = match document.get(ERASURE_KEYS) {
        None if expected == *document => return Ok(None),
        Some(Bson::Document(fields)) => fields,
        _ => return Err(ExecutionError::Corrupt),
    };
    if !erasure_key_count_supported(fields.len()) {
        return Err(ExecutionError::Corrupt);
    }
    let observed: Vec<_> = fields
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    if !erasure_key_fields_supported(&observed) {
        return Err(ExecutionError::Corrupt);
    }
    expected.insert(ERASURE_KEYS, fields.clone());
    if expected != *document {
        return Err(ExecutionError::Corrupt);
    }
    bson::deserialize_from_document(fields.clone())
        .map(Some)
        .map_err(|_| ExecutionError::Corrupt)
}

/// Encode erasure keys from the authority retained at admission.
// formal: blocked — Encode the retained Sandbox, personal owner, actor and share. | BSON and opaque-ID constructors | BSON encodes the fields after the existing wire identifier checks. erasure_attribution proves which inputs supply each optional key. | execution_erasure::attribution_preserves_identity_and_optional_fields
pub fn attribution_document(
    sandbox: &str,
    owner: &ResourceOwner,
    actor: Option<&SubjectId>,
    share: Option<&OpaqueId>,
) -> ExecutionResult<Document> {
    let attribution = erasure_attribution(owner, actor, share);
    let mut keys = doc! {"sandbox_id": OpaqueId::new(sandbox)?.as_str()};
    if let Some(subject) = attribution.owner {
        keys.insert("owner_subject", OpaqueId::new(subject.as_str())?.as_str());
    }
    if let Some(subject) = attribution.actor {
        keys.insert("actor_subject", OpaqueId::new(subject.as_str())?.as_str());
    }
    if let Some(share) = attribution.share {
        keys.insert("share_id", share.as_str());
    }
    Ok(keys)
}
