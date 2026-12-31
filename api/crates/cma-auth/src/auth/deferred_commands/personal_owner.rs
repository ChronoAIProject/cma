//! Recover an owner's exact retained sign-in for an explicitly approved operation.

use layer2_core::resource_access::CallerContext;
use layer2_core::SubjectId;

use super::{custody::CommandCustody, *};
use crate::auth::persistence::SecretValue;
use crate::command_credential_rules::{
    owner_service_credential_matches, retained_owner_service_authority_route,
    retained_personal_owner_actor, RetainedOwnerService,
};

impl AuthState {
    /// Recover only the personal sign-in incarnation captured at owner approval.
    /// Refresh within that incarnation is allowed; another login, an independent
    /// API credential, or a revoked grant cannot supply replacement authority.
    // The original namespace and issuer/subject/credential each use their owner-service rules.
    // formal: core — Use the verified retained owner and its original grant before the final custody check. | command_credential_rules::retained_personal_owner_actor
    pub async fn retained_personal_owner_authority(
        &self,
        owner: &SubjectId,
        authorization: &AgentAuthorizationRevision,
    ) -> Result<(CallerContext, SecretValue), CommandAuthorizationError> {
        tokio::time::timeout(VERIFICATION_TIMEOUT, async {
            if !matches!(
                retained_owner_service_authority_route(authorization.authority_id.as_bytes()),
                RetainedOwnerService::Personal
            ) {
                return Err(CommandAuthorizationError::Revoked);
            }
            let mut custody =
                CommandCustody::Personal(self.retained_actor_state(owner, authorization).await?);
            let mut request = self.verify_command_custody(&mut custody).await?;
            let grants: Vec<_> = request.authorization.iter().collect();
            let Some(actor) = retained_personal_owner_actor(
                owner.clone(),
                &request.subject,
                request.binding.as_ref(),
                &request.credential_source,
                grants.as_slice(),
            ) else {
                return Err(CommandAuthorizationError::Revoked);
            };
            let mut context = self.resource_request_context(&request);
            context.actor = actor;
            let credential = SecretValue::new(
                request
                    .delegated_credential
                    .take()
                    .ok_or(CommandAuthorizationError::Revoked)?,
            );
            if !context.validate_principal()
                || !owner_service_credential_matches(
                    self.provider_credential_context(owner, credential.expose())
                        .as_ref(),
                    &context.credential,
                )
            {
                return Err(CommandAuthorizationError::Revoked);
            }
            self.require_command_custody(&custody).await?;
            Ok((context, credential))
        })
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)?
    }
}
