use layer2_core::resource_access::{CallerContext, CredentialSource};

use super::*;

impl AuthState {
    pub(super) async fn read_control_receipt_authority(
        &self,
        context: &CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        if !context.validate_principal()
            || self
                .provider_credential_context(&context.caller.subject, credential)
                .as_ref()
                != Some(&context.credential)
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        self.require_actor_owner_accounts(&context.actor, owner)
            .await?;
        match context.credential_source {
            CredentialSource::Retained => {
                self.personal_command_authority(&context.caller, credential)
                    .await
            }
            CredentialSource::Independent { .. } => {
                self.independent_receipt_authority(context, credential)
                    .await
            }
            CredentialSource::Delegated { .. } => {
                self.delegated_receipt_authority(context, credential).await
            }
            CredentialSource::Binding
            | CredentialSource::IdentityProxy { .. }
            | CredentialSource::RequestBoundRead { .. } => Err(CommandAuthorizationError::Revoked),
        }
    }
}
