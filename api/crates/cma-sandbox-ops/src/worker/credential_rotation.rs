//! Qualify and prepare credential rotation without granting receiver or store custody.
use super::credential_rules;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxStatus};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::wire::v4::{
    CredentialPlan, MutationProvenance, RotateCredentialPayload, RotateCredentialRequest,
    RuntimeIdentity,
};
use layer3_adapter::wire::FencedRequest;

// formal: core — Read the retained pending authority and project legacy scope facts before existing digest validation | worker::credential_rules::pending_replacement
pub fn retained_pending_requires_replacement(sandbox: &Sandbox) -> Result<bool, SandboxStoreError> {
    let Some(pending) = sandbox.credential.pending.as_ref() else {
        return Ok(false);
    };
    if !credential_rules::pending_replacement(
        sandbox.operation_lease().is_some(),
        sandbox.credential.source.is_managed(),
        sandbox.credential.key_generation,
        pending.generation,
        sandbox
            .credential
            .current
            .as_ref()
            .map(|current| current.provider_key_id.as_str()),
        &pending.provider_key_id,
    ) {
        return Ok(false);
    }
    let effective_scope =
        layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(!credential_rules::credential_scope(
        &pending.grant_fingerprint,
        &effective_scope,
    ))
}

// formal: blocked — Legacy aggregate promotion, provider digest and validation; exact current pending authority, scope and revision gates are proved | credential::credential_delivery_rule
pub fn credential_delivery_projection(
    sandbox: &Sandbox,
    authority: &SandboxCredentialAuthority,
    at: String,
) -> Result<Option<Sandbox>, SandboxStoreError> {
    let previous = sandbox.credential.current.as_ref();
    if !credential_rules::credential_delivery(
        sandbox.status == SandboxStatus::Active,
        sandbox.runtime.is_some(),
        sandbox.credential.pending.as_ref() == Some(authority),
        sandbox.credential.key_generation,
        authority.generation,
        previous.map(|key| key.provider_key_id.as_str()),
        &authority.provider_key_id,
        at >= sandbox.updated_at,
    ) {
        return Ok(None);
    }
    let Some(binding) = sandbox.runtime.as_ref() else {
        return Ok(None);
    };
    let effective_scope =
        layer2_core::profiles::content_digest(&sandbox.credential.effective_reaches())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if !credential_rules::credential_scope(&authority.grant_fingerprint, &effective_scope) {
        return Ok(None);
    }
    let mut next = sandbox.clone();
    if sandbox.credential.source.is_managed() {
        if let Some(previous) = previous {
            next.credential
                .queue_revoke(previous.provider_key_id.clone(), at.clone());
        }
        next.credential.current = next.credential.pending.take();
        next.credential.delivered = true;
        next.updated_at = at;
        next.revision = credential_rules::credential_revision(next.revision)
            .ok_or(SandboxStoreError::Conflict)?;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    } else {
        let previous = previous.ok_or(SandboxStoreError::Conflict)?;
        next.complete_live_credential_delivery(binding, authority, at)
            .map_err(|_| SandboxStoreError::Conflict)?;
        next.credential
            .revoke_debt
            .retain(|debt| debt.provider_key_id != previous.provider_key_id);
    }
    Ok(Some(next))
}

/// Active maintenance does not advance the major-operation fence, so the
/// runtime's credential scope is fenced by the custody generation instead.
/// Each delivery generation therefore has its own fence, origin and key.
// formal: blocked — Deterministic key tree and wire request construction advance the same proved positive custody fence | credential::rotation_generation_rule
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
