//! BSON attribution retained with resource execution records.

use bson::{doc, Document};
use cma_runtime_wire::resource_execution_protocol::OpaqueId;
use cma_types::{resource_access::ResourceOwner, SubjectId};

use crate::{revocations::ExecutionResult, rules::erasure_attribution};

pub use crate::rules::{
    erasure_barrier_matches, erasure_barrier_updated, erasure_effect, erasure_effects_complete,
    erasure_effects_deleted, erasure_family_count_matches, erasure_family_scan,
    erasure_ids_deleted, erasure_member_generation, erasure_operation_has_origin,
    erasure_operation_observed, matches_erasure_actor, member_erasure, owns_erasure_sandbox,
    same_erasure_scope, ErasureEffect, ErasureEffectIdentity, ErasureMemberGeneration,
    ErasureMemberIdentity, FamilyErasureScan, MemberErasure, RetainedErasureKeys,
};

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
