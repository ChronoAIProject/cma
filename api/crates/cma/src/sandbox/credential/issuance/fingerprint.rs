use super::*;
use cma_sandbox_ops::credential_replay::{
    self, ReplayAuthority, ReplayIntent, ReplayMaterialAction, ReplayObservations,
};

pub(super) fn admitted(services: &[ServiceId]) -> Result<String, CredentialError> {
    layer2_core::profiles::content_digest(&services).map_err(|_| CredentialError::Uncertain)
}

// formal: blocked — Execute the retained credential replay reads selected by the Ops rule. | cross-crate credential replay and clock, timestamp and fingerprint libraries | credential_replay::replay_material selects the exact grant, classifies the epoch conversion and requests the originating fence, expiry and fingerprint in the original order. | sandbox::credential::issuance::fingerprint::tests::retained_material_replay_keeps_the_original_refusal_order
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
    let intent = ReplayIntent {
        identity: &intent.identity,
        originating_fence: intent.original_fence,
        generation: intent.generation,
        created_at: &intent.created_at,
    };
    let mut clock_seconds = None;
    let mut originating_fence = None;
    let mut expiry_seconds = None;
    let mut grant_fingerprint: Option<Option<String>> = None;
    loop {
        let observations = ReplayObservations {
            clock_seconds: clock_seconds.as_ref(),
            originating_fence,
            expiry_seconds,
            grant_fingerprint: grant_fingerprint.as_ref().map(|result| result.as_deref()),
        };
        match credential_replay::replay_material(replay_authority, fence, intent, observations) {
            ReplayMaterialAction::ReturnOwned => return owned,
            ReplayMaterialAction::ReadClock => {
                clock_seconds = Some(
                    now.duration_since(SystemTime::UNIX_EPOCH)
                        .map(|duration| duration.as_secs()),
                );
            }
            ReplayMaterialAction::ReadOrigin(operation) => {
                originating_fence = Some(operation.lease.originating_fence());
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
