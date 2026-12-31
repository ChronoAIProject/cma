//! Qualify and prepare credential rotation without granting receiver or store custody.
use super::credential_rules::{
    self, CredentialDeliveryEvidence, CredentialMaintenance, CredentialPublication,
};
use crate::credential_material::{
    credential_authority_identity, credential_source_identity, CredentialMaterial,
};
use crate::credential_material_rules::MaterialOwner;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxRevokeDebt};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{
    CredentialPlan, MutationProvenance, RotateCredentialPayload, RotateCredentialRequest,
    RuntimeIdentity,
};
use layer3_adapter::wire::FencedRequest;
use std::time::SystemTime;

// formal: core — Select the retained pending scope from the actual lease, credential source and pending authority before existing digest validation | worker::credential_rules::pending_replacement
pub fn retained_pending_requires_replacement(sandbox: &Sandbox) -> Result<bool, SandboxStoreError> {
    let Some(pending_scope) = credential_rules::pending_replacement(
        sandbox.operation_lease(),
        credential_source_identity(&sandbox.credential.source),
        sandbox.credential.key_generation,
        sandbox
            .credential
            .pending
            .as_ref()
            .map(credential_authority_identity),
        sandbox
            .credential
            .current
            .as_ref()
            .map(|current| current.provider_key_id.as_str()),
    ) else {
        return Ok(false);
    };
    let effective_scope =
        layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(!credential_rules::credential_scope(
        pending_scope,
        &effective_scope,
    ))
}

// formal: core — Qualify the exact lifecycle, runtime, custody and timestamp before the original scope check and publication effects | worker::credential_rules::credential_delivery
pub fn credential_delivery_projection(
    sandbox: &Sandbox,
    authority: &SandboxCredentialAuthority,
    at: String,
) -> Result<Option<Sandbox>, SandboxStoreError> {
    let previous_key = sandbox
        .credential
        .current
        .as_ref()
        .map(|key| key.provider_key_id.as_str());
    let Some(binding) = credential_rules::credential_delivery(
        CredentialDeliveryEvidence {
            status: sandbox.status,
            runtime: sandbox.runtime.as_ref(),
            generation: sandbox.credential.key_generation,
            pending: sandbox
                .credential
                .pending
                .as_ref()
                .map(credential_authority_identity),
            previous_key,
            updated_at: sandbox.updated_at.as_bytes(),
        },
        credential_authority_identity(authority),
        at.as_bytes(),
    ) else {
        return Ok(None);
    };
    let effective_scope =
        layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if !credential_rules::credential_scope(&authority.grant_fingerprint, &effective_scope) {
        return Ok(None);
    }
    let mut next = sandbox.clone();
    match credential_rules::credential_publication(
        credential_source_identity(&sandbox.credential.source),
        previous_key,
    ) {
        CredentialPublication::Managed(retire) => {
            if let Some(retire) = retire {
                next.credential.queue_revoke(retire.to_owned(), at.clone());
            }
            next.credential.current = next.credential.pending.take();
            next.credential.delivered = true;
            next.updated_at = at;
            next.revision = credential_rules::credential_revision(next.revision)
                .ok_or(SandboxStoreError::Conflict)?;
            next.validate()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        }
        CredentialPublication::Supplied(previous_key) => {
            next.complete_live_credential_delivery(binding, authority, at)
                .map_err(|_| SandboxStoreError::Conflict)?;
            next.credential.revoke_debt.retain(|debt| {
                credential_rules::credential_retains_debt(previous_key, &debt.provider_key_id)
            });
        }
        CredentialPublication::MissingPrevious => return Err(SandboxStoreError::Conflict),
    }
    Ok(Some(next))
}

/// Active maintenance does not advance the major-operation fence, so the
/// runtime's credential scope is fenced by the custody generation instead.
/// Each delivery generation therefore has its own fence, origin and key.
// formal: core — Use the proved positive custody generation for both the rotation request fence and its provenance | worker::credential_rules::rotation_generation
pub fn active_rotation_request(
    sandbox_id: &str,
    generation: u64,
    runtime: RuntimeIdentity,
    credential: CredentialPlan,
) -> Result<RotateCredentialRequest, SandboxStoreError> {
    let generation =
        credential_rules::rotation_generation(generation).ok_or(SandboxStoreError::Conflict)?;
    let action = DeterministicKeyTree::new(
        sandbox_id,
        format!("credential-maintenance:{generation}"),
        generation,
    )
    .supervisor_operation_key("rotate_credential")
    .to_string();
    Ok(FencedRequest::new_v4(
        generation,
        RotateCredentialPayload {
            rt_op_id: action,
            credential,
        },
        MutationProvenance {
            originating_fence: generation,
            runtime,
            workspace_id: None,
        },
    ))
}

// formal: core — Compare the observed optional custody record with the exact displaced owner, Sandbox, source and authority | worker::credential_rules::displaced_credential_readback
pub fn matches_displaced_credential(
    sandbox: &Sandbox,
    displaced: &SandboxCredentialAuthority,
    retained: Option<&CredentialMaterial>,
) -> bool {
    let expected = MaterialOwner {
        sandbox: sandbox.id.as_str(),
        owner: sandbox.owner.as_str(),
        source: credential_source_identity(&sandbox.credential.source),
    };
    let observed = retained.map(|record| {
        (
            MaterialOwner {
                sandbox: record.sandbox_id.as_str(),
                owner: record.owner.as_str(),
                source: credential_source_identity(&record.source),
            },
            credential_authority_identity(&record.authority),
        )
    });
    credential_rules::displaced_credential_readback(
        observed,
        (expected, credential_authority_identity(displaced)),
    )
}

// formal: core — Choose the maintenance effect using the original credential, debt and grant generation | worker::credential_rules::credential_maintenance
pub fn credential_maintenance_plan(
    sandbox: &Sandbox,
    replaced: bool,
) -> CredentialMaintenance<'_, SandboxCredentialAuthority, SandboxRevokeDebt> {
    credential_rules::credential_maintenance(
        credential_source_identity(&sandbox.credential.source),
        replaced,
        sandbox.credential.pending.as_ref(),
        sandbox.credential.revoke_debt.first(),
        sandbox
            .credential
            .current
            .as_ref()
            .map(|current| current.generation),
        sandbox.credential.service_access_generation_floor(),
    )
}

// formal: core — Observe the original clock and computed due time before comparing their seconds and nanos | worker::credential_rules::credential_rotation_clock
pub fn credential_rotation_is_due(sandbox: &Sandbox, now: SystemTime) -> bool {
    let now = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|now| (now.as_secs(), now.subsec_nanos()));
    let due = super::credential_policy::credential_rotation_at(sandbox)
        .and_then(|due| due.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|due| (due.as_secs(), due.subsec_nanos()));
    credential_rules::credential_rotation_clock(due, now)
}
