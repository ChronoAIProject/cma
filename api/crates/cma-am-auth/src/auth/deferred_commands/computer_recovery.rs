use super::*;
use layer2_core::sandbox::agent_environment::computer_recovery::{
    ComputerRecoveryOwnerAuthority, OwnerPermission,
};
use layer2_core::{resource_access::CredentialSource, SubjectId};

#[async_trait::async_trait]
impl ComputerRecoveryOwnerAuthority for AuthState {
    async fn current_permission(&self, owner: &SubjectId) -> Option<OwnerPermission> {
        let mut state = self.store.subject(owner).await.ok()??;
        if state.subject != *owner {
            return None;
        }
        let _ = state.usable_tokens(SystemTime::now())?;
        let revision = self.command_authority_revision(&state).ok()?;
        let request = self.verify_human_state(&mut state).await.ok()?;
        let expires_at = state.usable_tokens(SystemTime::now())?.expires_at;
        if request.subject != *owner
            || request.binding.is_some()
            || request.credential_source != CredentialSource::Retained
        {
            return None;
        }
        cookie_authorization::current_custody(self, &state)
            .await
            .ok()?;
        Some(OwnerPermission {
            revision: format!("{}:{}", revision.authority_id, state.token_generation),
            expires_at,
        })
    }
}
