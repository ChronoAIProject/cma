//! The approving key limits this decision. Only the owner's retained sign-in
//! supplies the command revision used for execution and recovery.
use super::*;
use crate::auth::{
    agent_keys, identity_lifetime,
    keys::{KeyIssuer, KeyIssuerError},
};
use layer2_core::{
    resource_access::{CallerContext, CredentialSource},
    sandbox::agent_access::{AgentAccessError as Error, ApprovingKey},
    ServiceId,
};

fn owner_error(error: CommandAuthorizationError) -> Error {
    match error {
        CommandAuthorizationError::Unavailable => Error::Unavailable,
        CommandAuthorizationError::Revoked | CommandAuthorizationError::RenewalRequired => {
            Error::OwnerAuthorityRequired
        }
    }
}

impl AuthState {
    /// Use the exact, live receipt of this bearer. No new custody is created.
    pub fn direct_approving_key(
        &self,
        context: &CallerContext,
        bearer: &str,
    ) -> Result<Option<ApprovingKey>, Error> {
        if !agent_keys::is_agent_key(bearer) {
            return Ok(None);
        }
        let owner = &context.caller.subject;
        let evidence =
            identity_lifetime::request_bearer_evidence(self, bearer).ok_or(Error::Forbidden)?;
        if !matches!(
            context.credential_source,
            CredentialSource::Independent { .. }
        ) || &evidence.subject != owner
            || self.provider_credential_context(owner, bearer).as_ref() != Some(&context.credential)
        {
            return Err(Error::Forbidden);
        }
        Ok(Some(ApprovingKey {
            key_id: evidence.agent_key_id.clone().ok_or(Error::Forbidden)?,
            key_sha256: format!("{:x}", Sha256::digest(bearer.as_bytes())),
            expires_at: evidence.api_expires_at,
        }))
    }

    pub async fn approval_owner_authority(
        &self,
        context: &CallerContext,
        key: Option<&ApprovingKey>,
        services: &[ServiceId],
        requested: &[String],
    ) -> Result<AgentAuthorizationRevision, Error> {
        let owner = &context.caller.subject;
        if !context.validate_principal()
            || !context
                .caller
                .authorization
                .allows(Capability::UseOwnSandboxes)
            || !matches!(&context.actor, AgentActor::Api {subject, delegation_id: None} if subject == owner)
        {
            return Err(Error::Forbidden);
        }
        tokio::time::timeout(VERIFICATION_TIMEOUT, async {
            let token = self
                .delegated_credential_for(owner)
                .await
                .map_err(|_| Error::Unavailable)?
                .filter(|t| !agent_keys::is_agent_key(t.expose()))
                .ok_or(Error::OwnerAuthorityRequired)?;
            if matches!(
                context.credential_source,
                CredentialSource::IdentityProxy { .. }
            ) {
                self.proxy_command_authority(context, token.expose())
                    .await
                    .map_err(owner_error)?;
            }
            let authority = self
                .personal_command_authority(&context.caller, token.expose())
                .await
                .map_err(owner_error)?;
            if let Some(key) = key {
                self.check_approval_scope(owner, token.expose(), &key.key_id, services, requested)
                    .await?;
            }
            Ok(authority)
        })
        .await
        .map_err(|_| Error::Unavailable)?
    }

    // formal: core — Verify the issuer's scope and classify its response. | account_access_rules::approval_scope_refusal
    pub(in crate::auth) async fn check_approval_scope(
        &self,
        owner: &layer2_core::SubjectId,
        token: &str,
        key_id: &str,
        services: &[ServiceId],
        requested: &[String],
    ) -> Result<(), Error> {
        let AuthMode::Provider { base_url, .. } = &self.mode else {
            return Err(Error::Forbidden);
        };
        let cma = self
            .agent_key_service_id
            .as_deref()
            .ok_or(Error::Forbidden)?;
        KeyIssuer::new(self.http.clone(), base_url, "scope-verification")
            .approval_scope(owner, token, key_id, services, cma, requested)
            .await
            .map_err(|error| {
                use crate::account_access_rules::{approval_scope_refusal, ApprovalScopeRefusal};
                let missing_grant = matches!(&error, KeyIssuerError::ServiceNotGranted(_));
                let unavailable = matches!(&error, KeyIssuerError::Unavailable(_));
                let status = match error {
                    KeyIssuerError::Refused(status) => Some(status),
                    _ => None,
                };
                match approval_scope_refusal(missing_grant, unavailable, status) {
                    ApprovalScopeRefusal::ConnectionRequired => Error::ServiceConnectionRequired,
                    ApprovalScopeRefusal::OwnerRequired => Error::OwnerAuthorityRequired,
                    ApprovalScopeRefusal::Unavailable => Error::Unavailable,
                    ApprovalScopeRefusal::Forbidden => Error::Forbidden,
                }
            })
    }
}
