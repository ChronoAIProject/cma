use layer2_core::resource_access::CallerContext;

use crate::command_credential_rules::{command_receipt_route, CommandReceiptRoute};

use super::*;

impl AuthState {
    // formal: core — Validate the actual principal and check both accounts before applying the receipt custody route. | command_credential_rules::command_receipt_route
    pub(super) async fn read_receipt_authority(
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
        match command_receipt_route(&context.credential_source) {
            CommandReceiptRoute::Retained => {
                self.personal_command_authority(&context.caller, credential)
                    .await
            }
            CommandReceiptRoute::Independent => {
                self.independent_receipt_authority(context, credential)
                    .await
            }
            CommandReceiptRoute::Delegated => {
                self.delegated_receipt_authority(context, credential).await
            }
            CommandReceiptRoute::Refuse => Err(CommandAuthorizationError::Revoked),
        }
    }
}
