use std::time::SystemTime;

use layer2_core::sandbox::{SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError};
use layer2_core::SubjectId;

use super::{refresh, AuthState};

#[async_trait::async_trait]
impl SandboxCredentialPrerequisite for AuthState {
    async fn check(&self, owner: &SubjectId) -> Result<(), SandboxCredentialPrerequisiteError> {
        if !self.requires_credential() {
            return Err(unavailable());
        }
        let Some(mut state) = self.store.subject(owner).await.map_err(|_| unavailable())? else {
            return Err(SandboxCredentialPrerequisiteError::SetupRequired);
        };
        if state.subject != *owner {
            return Err(unavailable());
        }
        if state.renewal() == crate::person_access::Renewal::Absent {
            return Err(SandboxCredentialPrerequisiteError::SetupRequired);
        }
        refresh::refresh_if_needed(self, &mut state)
            .await
            .map_err(|_| unavailable())?;
        if state.renewal() == crate::person_access::Renewal::Absent {
            return Err(SandboxCredentialPrerequisiteError::SetupRequired);
        }
        let tokens = state.tokens.as_ref().ok_or_else(unavailable)?;
        if tokens.access_token.expose().trim().is_empty() || tokens.expires_at <= SystemTime::now()
        {
            return Err(unavailable());
        }
        Ok(())
    }
}

fn unavailable() -> SandboxCredentialPrerequisiteError {
    SandboxCredentialPrerequisiteError::Unavailable(
        "renewable Sandbox credential authority could not be verified".into(),
    )
}

#[cfg(test)]
#[path = "sandbox_prerequisite_tests.rs"]
mod tests;
