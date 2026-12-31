//! Direct owner API custody for service grants; runtime keys cannot self-escalate.
use super::*;
use crate::auth::{
    keys::{KeyIssuer, KeyIssuerError},
    persistence::SecretValue,
};
use layer2_core::resource_access::{CallerContext, CredentialSource};
use layer2_core::sandbox::agent_access::{validate_access_services, AgentAccessError};
use layer2_core::{ServiceId, SubjectId};

use crate::command_credential_rules::{
    owner_service_actor_matches, owner_service_authority_id, owner_service_credential_matches,
    owner_service_custody, retained_owner_service_authority_route,
    retained_owner_service_context_matches, OwnerServiceCustody, RetainedOwnerService,
};

impl AuthState {
    // The actor, credential and returned namespace also use their exact owner-service rules.
    // formal: core — Apply the verified caller and custody checks before selecting retained or independent owner authority. | command_credential_rules::owner_service_custody
    pub(super) async fn admit_owner_service_access(
        &self,
        context: &CallerContext,
        credential: &str,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        if !context.validate_principal()
            || !context
                .caller
                .authorization
                .allows(Capability::UseOwnSandboxes)
            || !owner_service_credential_matches(
                self.provider_credential_context(&context.caller.subject, credential)
                    .as_ref(),
                &context.credential,
            )
            || !owner_service_actor_matches(&context.actor, &context.caller.subject)
            || !super::super::bearer::permits_personal_authority(credential)
            || super::super::agent_keys::is_agent_key(credential)
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        match owner_service_custody(&context.credential_source) {
            OwnerServiceCustody::RetainedPersonal => {
                return self
                    .personal_command_authority(&context.caller, credential)
                    .await;
            }
            OwnerServiceCustody::Refuse => {
                return Err(CommandAuthorizationError::Revoked);
            }
            OwnerServiceCustody::Independent => {}
        }
        let mut authority = tokio::time::timeout(
            VERIFICATION_TIMEOUT,
            self.independent_command_authority(context, credential),
        )
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)??;
        // A separate namespace prevents ordinary Agent-key command custody
        // from being mistaken for owner service-management consent.
        authority.authority_id = owner_service_authority_id(&authority.authority_id);
        Ok(authority)
    }

    // The final context also uses the exact retained owner and credential rule.
    // formal: core — Select the original retained authority before revalidating its custody. | command_credential_rules::retained_owner_service_authority_route
    pub async fn retained_owner_service_authority(
        &self,
        owner: &SubjectId,
        authorization: &AgentAuthorizationRevision,
    ) -> Result<(CallerContext, SecretValue), CommandAuthorizationError> {
        let route = retained_owner_service_authority_route(authorization.authority_id.as_bytes());
        if let RetainedOwnerService::Personal = route {
            return self
                .retained_personal_owner_authority(owner, authorization)
                .await;
        }
        tokio::time::timeout(VERIFICATION_TIMEOUT, async {
            let RetainedOwnerService::Api(suffix) = route else {
                return Err(CommandAuthorizationError::Revoked);
            };
            let mut api = authorization.clone();
            // The proved route strips only the ASCII owner prefix from the original String.
            api.authority_id = std::str::from_utf8(suffix)
                .map_err(|_| CommandAuthorizationError::Revoked)?
                .to_owned();
            let custody = self.retained_api_custody(owner, &api).await?;
            if super::super::agent_keys::is_agent_key(custody.access_token.expose())
                || !super::super::bearer::permits_personal_authority(custody.access_token.expose())
                || custody.expires_at.is_none()
            {
                return Err(CommandAuthorizationError::Revoked);
            }
            let request = self.verify_api_custody(&custody).await?;
            let context = self.resource_request_context(&request);
            if !context.validate_principal()
                || !retained_owner_service_context_matches(
                    &context.actor,
                    &context.caller.subject,
                    owner,
                    &context.credential.credential_id,
                    &custody.credential_id,
                )
            {
                return Err(CommandAuthorizationError::Revoked);
            }
            self.require_api_custody(&custody).await?;
            Ok((context, custody.access_token.clone()))
        })
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)?
    }

    pub(super) async fn verify_owner_service_scope(
        &self,
        context: &CallerContext,
        credential: &str,
        services: &[String],
    ) -> Result<(), AgentAccessError> {
        validate_access_services(services)?;
        if context.credential_source == CredentialSource::Retained {
            return Ok(());
        }
        let AuthMode::Provider { base_url, .. } = &self.mode else {
            return Err(AgentAccessError::OwnerAuthorityRequired);
        };
        self.admit_owner_service_access(context, credential)
            .await
            .map_err(|error| match error {
                CommandAuthorizationError::Revoked | CommandAuthorizationError::RenewalRequired => {
                    AgentAccessError::OwnerAuthorityRequired
                }
                CommandAuthorizationError::Unavailable => AgentAccessError::Unavailable,
            })?;
        let issuer = KeyIssuer::new(self.http.clone(), base_url, "scope-verification");
        tokio::time::timeout(
            VERIFICATION_TIMEOUT,
            issuer.confirm_service_scope(
                &context.caller.subject,
                credential,
                &services
                    .iter()
                    .cloned()
                    .map(ServiceId::new)
                    .collect::<Vec<_>>(),
            ),
        )
        .await
        .map_err(|_| AgentAccessError::Unavailable)?
        .map_err(|error| match error {
            KeyIssuerError::ServiceNotGranted(_) | KeyIssuerError::Refused(400 | 403 | 409) => {
                AgentAccessError::ServiceConnectionRequired
            }
            KeyIssuerError::Refused(401) => AgentAccessError::OwnerAuthorityRequired,
            _ => AgentAccessError::Unavailable,
        })
    }
}
