//! Guard credential effects with the original Sandbox provenance.

use std::future::Future;

use layer2_core::SandboxId;

use crate::credential_material::CredentialError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_provenance_spec.rs");

#[async_trait::async_trait]
pub trait SandboxCredentialProvenance: Send + Sync {
    async fn require_ordinary(&self, sandbox_id: &SandboxId) -> Result<(), CredentialError>;
}

// formal: core — Read the exact Sandbox provenance and execute the original effect only after admission. | credential_provenance::ordinary_credential_effect
pub async fn run_with_ordinary_credential<Done, Effect, Outcome>(
    provenance: &dyn SandboxCredentialProvenance,
    sandbox_id: &SandboxId,
    effect: Effect,
) -> Result<Done, CredentialError>
where
    Effect: FnOnce() -> Outcome,
    Outcome: Future<Output = Result<Done, CredentialError>>,
{
    let permitted =
        ordinary_credential_effect(provenance.require_ordinary(sandbox_id).await, effect)?;
    permitted().await
}

// Rule — Ordinary provenance releases the original credential effect. Every refusal returns its original error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_credential_effect_rule(provenance, effect, result)))]
pub fn ordinary_credential_effect<T, E>(provenance: Result<(), E>, effect: T) -> Result<T, E> {
    match provenance {
        Ok(()) => Ok(effect),
        Err(reason) => Err(reason),
    }
}
