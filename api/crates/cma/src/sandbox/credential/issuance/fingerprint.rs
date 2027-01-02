use super::*;
use cma_sandbox_ops::credential_replay::{
    self, ReplayAuthority, ReplayGrant, ReplayIntent, ReplayMaterialAction, ReplayObservations,
};

pub(super) fn admitted(services: &[ServiceId]) -> Result<String, CredentialError> {
    layer2_core::profiles::content_digest(&services).map_err(|_| CredentialError::Uncertain)
}

// formal: blocked — Supply owned material and its retained issuance observations to the replay decision. | Provider material, clock conversion, timestamp decoding and grant fingerprinting | credential_replay::replay_material preserves ownership refusal and requests each observation only after the preceding checks. | sandbox::credential::issuance::fingerprint::tests::retained_material_replay_keeps_the_original_refusal_order
pub(super) fn replay_material(
    material: CredentialMaterial,
    sandbox: &Sandbox,
    fence: Option<CredentialIssuanceFence<'_>>,
    intent: &CredentialIssuance,
    now: SystemTime,
) -> Result<CredentialMaterial, CredentialError> {
    let owned = owned_material(material, sandbox);
    let authority = owned.as_ref().ok().map(|material| &material.authority);
    let replay_authority = authority.map(|authority| ReplayAuthority {
        generation: authority.generation,
        issued_at: &authority.issued_at,
        grant_fingerprint: &authority.grant_fingerprint,
    });
    let grant = match fence {
        Some(CredentialIssuanceFence::Create(operation)) => {
            ReplayGrant::Create(operation.lease.originating_fence())
        }
        Some(CredentialIssuanceFence::Revive(operation)) => {
            ReplayGrant::Revive(operation.lease.originating_fence())
        }
        Some(CredentialIssuanceFence::Active(_)) | None => ReplayGrant::Existing,
    };
    let intent = ReplayIntent {
        prepared: matches!(intent.identity, IssuanceIdentity::Prepared { .. }),
        originating_fence: intent.original_fence,
        generation: intent.generation,
        created_at: &intent.created_at,
    };
    let mut clock_seconds = None;
    let mut expiry_seconds = None;
    let mut grant_fingerprint: Option<Option<String>> = None;
    loop {
        let observations = ReplayObservations {
            clock_seconds,
            expiry_seconds,
            grant_fingerprint: grant_fingerprint.as_ref().map(|result| result.as_deref()),
        };
        match credential_replay::replay_material(replay_authority, grant, intent, observations) {
            ReplayMaterialAction::ReturnOwned => return owned,
            ReplayMaterialAction::ReadClock => {
                clock_seconds = Some(
                    now.duration_since(SystemTime::UNIX_EPOCH)
                        .ok()
                        .map(|duration| duration.as_secs()),
                );
            }
            ReplayMaterialAction::ReadExpiry => {
                expiry_seconds = Some(authority.and_then(|authority| {
                    layer2_core::seconds_from_rfc3339(&authority.expires_at)
                }));
            }
            ReplayMaterialAction::ReadFingerprint => {
                grant_fingerprint = Some(admitted(&sandbox.credential.effective_reaches()).ok());
            }
            ReplayMaterialAction::Uncertain => return Err(CredentialError::Uncertain),
        }
    }
}

#[cfg(test)]
mod tests;
