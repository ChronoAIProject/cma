//! Direct owner API custody for service grants; runtime keys cannot self-escalate.
use super::*;
use crate::auth::{
    keys::{KeyIssuer, KeyIssuerError},
    owner_renewal_rules::{approval_bearer_route, may_renew_approved_scope, ApprovalBearerRoute},
    persistence::SecretValue,
};
use layer2_core::account_presence::AccountPresence;
use layer2_core::bots::BotError;
use layer2_core::resource_access::{CallerContext, CredentialSource};
use layer2_core::sandbox::agent_access::{validate_access_services, AgentAccessError};
use layer2_core::{ServiceId, SubjectId};
use std::collections::BTreeSet;

impl AuthState {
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
            || self
                .provider_credential_context(&context.caller.subject, credential)
                .as_ref()
                != Some(&context.credential)
            || !matches!(&context.actor, AgentActor::Human { subject } | AgentActor::Api { subject, delegation_id: None } if subject == &context.caller.subject)
            || !super::super::bearer::permits_personal_authority(credential)
            || super::super::agent_keys::is_agent_key(credential)
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        if context.credential_source == CredentialSource::Retained {
            return self
                .personal_command_authority(&context.caller, credential)
                .await;
        }
        if !matches!(
            context.credential_source,
            CredentialSource::Independent {
                expires_at: Some(_)
            }
        ) {
            return Err(CommandAuthorizationError::Revoked);
        }
        let mut authority = tokio::time::timeout(
            VERIFICATION_TIMEOUT,
            self.independent_command_authority(context, credential),
        )
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)??;
        // A separate namespace prevents ordinary Agent-key command custody
        // from being mistaken for owner service-management consent.
        authority.authority_id = format!("owner-{}", authority.authority_id);
        Ok(authority)
    }

    pub async fn retained_owner_service_authority(
        &self,
        owner: &SubjectId,
        authorization: &AgentAuthorizationRevision,
    ) -> Result<(CallerContext, SecretValue), CommandAuthorizationError> {
        if authorization.authority_id.starts_with("personal:") {
            return self
                .retained_personal_owner_authority(owner, authorization)
                .await;
        }
        tokio::time::timeout(VERIFICATION_TIMEOUT, async {
            let mut api = authorization.clone();
            api.authority_id = api.authority_id.strip_prefix("owner-")
                .filter(|value| value.starts_with("api:"))
                .ok_or(CommandAuthorizationError::Revoked)?.into();
            let custody = self.retained_api_custody(owner, &api).await?;
            if super::super::agent_keys::is_agent_key(custody.access_token.expose())
                || !super::super::bearer::permits_personal_authority(custody.access_token.expose())
                || custody.expires_at.is_none()
            { return Err(CommandAuthorizationError::Revoked); }
            let request = self.verify_api_custody(&custody).await?;
            let context = self.resource_request_context(&request);
            if !context.validate_principal()
                || context.caller.subject != *owner
                || context.credential.credential_id != custody.credential_id
                || !matches!(&context.actor, AgentActor::Api { subject, delegation_id: None } if subject == owner)
            { return Err(CommandAuthorizationError::Revoked); }
            self.require_api_custody(&custody).await?;
            Ok((context, custody.access_token.clone()))
        }).await.map_err(|_| CommandAuthorizationError::Unavailable)?
    }

    /// Read the expiry written by owner approval. The bearer row has a TTL and
    /// can already be gone. Only the Sandbox's validated approval may use this.
    // formal: core — Parse the server-recorded approval and sample the clock. | owner_renewal_rules::approval_bearer_route
    pub fn owner_approval_bearer_route(
        &self,
        authorization: Option<&AgentAuthorizationRevision>,
        now: SystemTime,
    ) -> Result<ApprovalBearerRoute, CommandAuthorizationError> {
        let authority_id = authorization.map(|value| value.authority_id.as_str());
        let expiry = authority_id
            .and_then(|id| id.strip_prefix("owner-"))
            .filter(|api| super::api_bearer::api_custody_id(api).is_ok())
            .and_then(|api| api.split_once(':'))
            .and_then(|(_, id_and_expiry)| id_and_expiry.split_once(':'))
            .and_then(|(_, seconds)| seconds.parse::<u64>().ok());
        let now = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| CommandAuthorizationError::Unavailable)?;
        Ok(approval_bearer_route(
            authority_id.map(str::as_bytes),
            expiry,
            now.as_secs(),
            authorization.map_or(POLICY_REVISION, |value| value.policy_revision),
            POLICY_REVISION,
            authorization
                .and_then(|value| value.grant_revision)
                .is_some(),
            authorization.is_some_and(|value| value.replay_principal.is_some()),
        ))
    }

    /// Resolve refreshable owner custody for a candidate renewal. The caller
    /// must still check the live grant against the prepared key's service IDs.
    // formal: core — Read owner custody and sample provider presence after an unavailable token read. | renewal_token_unavailable_rule
    pub async fn sandbox_renewal_owner_token(
        &self,
        owner: &SubjectId,
    ) -> Result<SecretValue, CommandAuthorizationError> {
        self.require_command_account(owner).await?;
        match self
            .renewable_actor_token(owner, None, Some(Capability::UseOwnSandboxes))
            .await
        {
            Ok(token) => Ok(token),
            Err(BotError::Unavailable) => {
                // An inactive identity can refuse verification before a token
                // is recovered. Keep transport failures distinct from that refusal.
                let presence = if let Some(provider) = self.account_presence() {
                    match tokio::time::timeout(
                        Duration::from_secs(3),
                        provider.present(std::slice::from_ref(owner)),
                    )
                    .await
                    {
                        Ok(Ok(people)) => match people.as_slice() {
                            [person] => Some(person.present),
                            _ => None,
                        },
                        _ => None,
                    }
                } else {
                    None
                };
                if crate::auth::owner_renewal_rules::renewal_token_unavailable_requires_approval(
                    presence,
                ) {
                    return Err(CommandAuthorizationError::RenewalRequired);
                }
                Err(CommandAuthorizationError::Unavailable)
            }
            Err(_) => Err(CommandAuthorizationError::RenewalRequired),
        }
    }

    /// Check current provider evidence for the exact service IDs in a prepared
    /// renewal. Use the same owner token for evidence and the eventual POST.
    // formal: core — Obtain fenced consent and account presence, then apply the renewal rule. | owner_renewal_rules::may_renew_approved_scope
    pub async fn require_sandbox_renewal_authority(
        &self,
        owner: &SubjectId,
        token: &SecretValue,
        approved_ms: i64,
        recorded_id: Option<Option<[u8; 16]>>,
        required: &BTreeSet<ServiceId>,
    ) -> Result<(), CommandAuthorizationError> {
        let presence = self
            .account_presence()
            .ok_or(CommandAuthorizationError::Unavailable)?;
        let (answers, grant) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                presence.present(std::slice::from_ref(owner)),
                self.sandbox_renewal_grant(owner, token, required),
            )
        })
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)?;
        let answers = answers.map_err(|_| CommandAuthorizationError::Unavailable)?;
        let [account] = answers.as_slice() else {
            return Err(CommandAuthorizationError::Unavailable);
        };
        let grant = grant
            .map_err(|_| CommandAuthorizationError::Unavailable)?
            .map(|grant| (u128::from_be_bytes(grant.grant), grant.granted_at_ms));
        if !may_renew_approved_scope(
            approved_ms,
            account.present,
            account.last_disabled_ms,
            recorded_id.map(|id| id.map(u128::from_be_bytes)),
            grant,
        ) {
            return Err(CommandAuthorizationError::RenewalRequired);
        }
        Ok(())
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
