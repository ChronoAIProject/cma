use std::time::SystemTime;

use layer2_core::sandbox::{SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError};
use layer2_core::SubjectId;

use crate::rules::sandbox_prerequisite_rules::{
    legacy_renewal_available, sandbox_auth_checkpoint, SandboxAuthCheckpoint, SandboxAuthRefusal,
};

use super::{refresh, AuthState};

#[async_trait::async_trait]
impl SandboxCredentialPrerequisite for AuthState {
    // formal: blocked — Read and refresh the original owner authority, then sample the expiry clock. | async authentication Store and provider | sandbox_auth_checkpoint decides each observed stage. | auth::sandbox_prerequisite::tests::expired_access_refreshes_and_keeps_durable_renewal_authority
    async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        use SandboxAuthCheckpoint::{
            AccessLifetime, AccessToken, AfterRefresh, BeforeRefresh, Mode, Subject,
        };

        require(Mode {
            provider: self.requires_credential(),
        })?;
        let state = self.store.subject(owner).await.map_err(|_| unavailable())?;
        require(Subject {
            expected: owner.as_str(),
            stored: state.as_ref().map(|state| state.subject.as_str()),
        })?;
        let mut state = state.ok_or_else(unavailable)?;
        require(BeforeRefresh {
            renewable: has_refresh_authority(&state),
        })?;

        refresh::refresh_if_needed(self, &mut state)
            .await
            .map_err(|_| unavailable())?;
        require(AfterRefresh {
            renewable: has_refresh_authority(&state),
        })?;
        let tokens = state.tokens.as_ref();
        require(AccessToken(tokens.map(|tokens| {
            cma_types::nonblank(tokens.access_token.expose())
        })))?;
        let tokens = tokens.ok_or_else(unavailable)?;
        require(AccessLifetime(
            tokens
                .expires_at
                .duration_since(SystemTime::now())
                .ok()
                .map(|time| time.as_nanos()),
        ))
    }
}

// formal: core — Use the retained renewal token's proved text check and exact presence. | rules::sandbox_prerequisite_rules::legacy_renewal_available
fn has_refresh_authority(state: &super::persistence::SubjectAuthState) -> bool {
    let refresh = state
        .tokens
        .as_ref()
        .and_then(|tokens| tokens.refresh_token.as_ref());
    legacy_renewal_available(refresh.map(|token| cma_types::nonblank(token.expose())))
}

// formal: core — Apply the exact observed checkpoint and render its established refusal. | rules::sandbox_prerequisite_rules::sandbox_auth_checkpoint
fn require(
    checkpoint: SandboxAuthCheckpoint<'_>,
) -> Result<(), SandboxCredentialPrerequisiteError> {
    sandbox_auth_checkpoint(checkpoint).map_err(|reason| match reason {
        SandboxAuthRefusal::SetupRequired => SandboxCredentialPrerequisiteError::SetupRequired,
        SandboxAuthRefusal::Unavailable => unavailable(),
    })
}

fn unavailable() -> SandboxCredentialPrerequisiteError {
    SandboxCredentialPrerequisiteError::Unavailable(
        "renewable Sandbox credential authority could not be verified".into(),
    )
}

#[cfg(test)]
#[path = "sandbox_prerequisite_tests.rs"]
mod tests;
