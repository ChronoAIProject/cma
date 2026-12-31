//! Human deferred authority is bound to the sign-in incarnation that admitted
//! it. Refresh may rotate tokens within that incarnation; another sign-in may
//! not inherit old commands. No raw credential enters the command ledger.

use layer2_core::sandbox::agent_io::AdmissionIntegrity as _;
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::agent_io::{
    AgentActor, AgentAuthorizationRevision, AgentCommandAdmissionAuthority, AgentCommandAuthorizer,
    AgentCommandEnvelope, AgentOwner, CommandAuthorizationError, CommandExecutionAuthorization,
    PersonalCommandAdmissionAuthority, QueuedCommandAuthorization,
    ResourceCommandAuthorizationError,
};
use layer2_core::{Caller, Capability};
use sha2::{Digest as _, Sha256};

use super::{
    cookie_authorization, persistence::SubjectAuthState, AuthMode, AuthState, RequestAuth,
};

#[cfg(test)]
mod account_read_tests;
mod api_bearer;
mod binding;
mod computer_recovery;
mod custody;
mod delegated;
mod direct_api_bearer;
mod human_verification;
#[cfg(test)]
mod human_verification_tests;
#[cfg(test)]
mod input_receipt_custody_tests;
#[cfg(test)]
mod owner_link_tests;
mod owner_service_access;
mod personal_owner;
mod proxy_approval;
mod receipt;
mod resource;
#[cfg(test)]
mod responses_receipt_fixture;
#[cfg(test)]
mod responses_receipt_tests;
mod sandbox_controls;
mod startup;
#[cfg(test)]
mod test_fixture;

const POLICY_REVISION: u64 = 1;
const VERIFICATION_TIMEOUT: Duration = Duration::from_secs(15);

#[async_trait::async_trait]
impl AgentCommandAdmissionAuthority for AuthState {
    async fn input_receipt_authority(
        &self,
        context: &layer2_core::resource_access::CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        if !matches!(
            context.credential_source,
            layer2_core::resource_access::CredentialSource::Independent { .. }
        ) {
            return Err(CommandAuthorizationError::Revoked);
        }
        self.read_receipt_authority(context, credential, owner)
            .await
    }

    async fn control_receipt_authority(
        &self,
        context: &layer2_core::resource_access::CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        self.read_receipt_authority(context, credential, owner)
            .await
    }

    fn prepare_direct_personal_authority(
        &self,
        context: &layer2_core::resource_access::CallerContext,
        credential: &str,
    ) -> Option<layer2_core::sandbox::agent_io::DirectPersonalAuthority> {
        self.prepare_direct_independent_authority(context, credential)
    }

    async fn command_admission_authority(
        &self,
        context: &layer2_core::resource_access::CallerContext,
        credential: &str,
        owner: &AgentOwner,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        self.require_admission_actor_owner_accounts(&context.actor, owner)
            .await?;
        if matches!(
            context.credential_source,
            layer2_core::resource_access::CredentialSource::IdentityProxy { .. }
        ) {
            return tokio::time::timeout(
                VERIFICATION_TIMEOUT,
                self.proxy_command_authority(context, credential),
            )
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?;
        }
        if matches!(
            context.credential_source,
            layer2_core::resource_access::CredentialSource::RequestBoundRead { .. }
        ) {
            return Err(CommandAuthorizationError::Revoked);
        }
        if context.credential_source == layer2_core::resource_access::CredentialSource::Binding {
            return tokio::time::timeout(
                VERIFICATION_TIMEOUT,
                self.binding_admission_authority(context, credential, owner),
            )
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?;
        }
        if !context.validate_principal()
            || self
                .provider_credential_context(&context.caller.subject, credential)
                .as_ref()
                != Some(&context.credential)
            || !matches!(
                &context.actor,
                AgentActor::Human { .. } | AgentActor::Api { .. }
            )
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        if matches!(
            &context.actor,
            AgentActor::Api {
                delegation_id: Some(_),
                ..
            }
        ) {
            return tokio::time::timeout(
                VERIFICATION_TIMEOUT,
                self.delegated_command_authority(context, credential),
            )
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?;
        }
        if matches!(
            context.credential_source,
            layer2_core::resource_access::CredentialSource::Independent { .. }
        ) {
            return tokio::time::timeout(
                VERIFICATION_TIMEOUT,
                self.independent_command_authority(context, credential),
            )
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?;
        }
        // Resource policy was independently checked by AgentCommandService.
        // Capture only this actual human's custody; the owner supplies no login.
        self.bind_personal_command(&context.caller, credential, Some(context))
            .await
    }
}

#[async_trait::async_trait]
impl PersonalCommandAdmissionAuthority for AuthState {
    async fn owner_service_access_authority(
        &self,
        context: &layer2_core::resource_access::CallerContext,
        credential: &str,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        self.admit_owner_service_access(context, credential).await
    }

    // formal: core — Project the credential source and read approval evidence only for the selected source. | approval_consent_read_rule
    async fn owner_service_consent_id(
        &self,
        context: &layer2_core::resource_access::CallerContext,
        credential: &str,
    ) -> Result<Option<[u8; 16]>, layer2_core::sandbox::agent_access::AgentAccessError> {
        use layer2_core::resource_access::CredentialSource;
        use layer2_core::sandbox::agent_access::AgentAccessError;
        let independent = match context.credential_source {
            CredentialSource::Independent { expires_at } => Some(expires_at),
            _ => None,
        };
        if !super::owner_renewal_rules::should_read_approval_consent(independent) {
            return Ok(None);
        }
        self.observe_sandbox_approval_consent(credential)
            .await
            .map_err(|_| AgentAccessError::Unavailable)
    }

    async fn confirm_owner_service_scope(
        &self,
        context: &layer2_core::resource_access::CallerContext,
        credential: &str,
        services: &[String],
    ) -> Result<(), layer2_core::sandbox::agent_access::AgentAccessError> {
        self.verify_owner_service_scope(context, credential, services)
            .await
    }

    /// Bind admission to explicit credential custody. A bearer-only caller with
    /// no matching durable token cannot silently borrow another login's grant.
    async fn personal_command_authority(
        &self,
        caller: &Caller,
        credential: &str,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        self.bind_personal_command(caller, credential, None).await
    }
}

impl AuthState {
    async fn bind_personal_command(
        &self,
        caller: &Caller,
        credential: &str,
        context: Option<&layer2_core::resource_access::CallerContext>,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        if !super::identity_lifetime::request_opening_standing_covers(self, &caller.subject) {
            self.require_command_account(&caller.subject).await?;
        }
        tokio::time::timeout(VERIFICATION_TIMEOUT, async {
            let admission = context.zip(super::identity_lifetime::request_browser_command(self));
            let mut state = if let Some((context, proof)) = &admission {
                use layer2_core::resource_access::CredentialSource;
                if context.credential_source != CredentialSource::Retained
                    || !proof.authorizes(context)
                    || !caller.authorization.allows(Capability::UseOwnSandboxes)
                {
                    return Err(CommandAuthorizationError::Revoked);
                }
                proof
                    .current_session(self, context)
                    .await
                    .map_err(|status| match status {
                        axum::http::StatusCode::SERVICE_UNAVAILABLE => {
                            CommandAuthorizationError::Unavailable
                        }
                        _ => CommandAuthorizationError::Revoked,
                    })?
            } else {
                self.store
                    .subject(&caller.subject)
                    .await
                    .map_err(|_| CommandAuthorizationError::Unavailable)?
                    .ok_or(CommandAuthorizationError::Revoked)?
            };
            if state.subject != caller.subject
                || !state.tokens.as_ref().is_some_and(|tokens| {
                    tokens.access_token.expose() == credential
                        && super::bearer::permits_personal_authority(credential)
                })
            {
                return Err(CommandAuthorizationError::Revoked);
            }
            let initial_generation = state.token_generation;
            let authority = self.command_authority_revision(&state)?;
            // The worker renews this custody before its first use. Resolve a
            // due renewal through the request login before creating work.
            if super::refresh::due(&state) {
                return Err(CommandAuthorizationError::RenewalRequired);
            }
            // Only this request's admission can reuse ingress permissions after
            // rechecking live custody. Deferred execution always reauthenticates.
            if admission.is_some_and(|(_, proof)| proof.recent()) {
                return Ok(authority);
            }
            self.verify_human_state(&mut state).await?;
            if self.command_authority_revision(&state)? != authority {
                return Err(CommandAuthorizationError::Revoked);
            }
            if state.token_generation != initial_generation && super::refresh::due(&state) {
                return Err(CommandAuthorizationError::RenewalRequired);
            }
            Ok(authority)
        })
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)?
    }

    fn command_authority_revision(
        &self,
        state: &SubjectAuthState,
    ) -> Result<AgentAuthorizationRevision, CommandAuthorizationError> {
        state
            .validate()
            .map_err(|_| CommandAuthorizationError::Unavailable)?;
        let AuthMode::Provider { base_url, .. } = &self.mode else {
            return Err(CommandAuthorizationError::Revoked);
        };
        let bytes = serde_json::to_vec(&(
            "personal-command-authority-v1",
            base_url.trim_end_matches('/'),
            &state.subject,
            &state.incarnation,
        ))
        .map_err(|_| CommandAuthorizationError::Unavailable)?;
        Ok(AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: format!("personal:{:x}", Sha256::digest(bytes)),
            policy_revision: POLICY_REVISION,
            grant_revision: None,
        })
    }
}

#[async_trait::async_trait]
impl AgentCommandAuthorizer for AuthState {
    async fn authorize_command(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Result<Caller, CommandAuthorizationError> {
        tokio::time::timeout(VERIFICATION_TIMEOUT, async {
            self.require_actor_owner_accounts(&envelope.actor, &envelope.owner)
                .await?;
            if envelope.authorization.authority_id.starts_with("binding:") {
                return Ok(self.retained_binding_context(envelope).await?.caller);
            }
            envelope
                .validate_integrity()
                .map_err(|_| CommandAuthorizationError::Revoked)?;
            let (
                AgentOwner::Person { subject: owner },
                AgentActor::Human { subject } | AgentActor::Api { subject, .. },
            ) = (&envelope.owner, &envelope.actor)
            else {
                return Err(CommandAuthorizationError::Revoked);
            };
            if owner != subject {
                return Err(CommandAuthorizationError::Revoked);
            }
            let mut state = self.retained_command_state(envelope).await?;
            let request = self.verify_command_custody(&mut state).await?;
            if !request.authorization.allows(Capability::UseOwnSandboxes) {
                return Err(CommandAuthorizationError::Revoked);
            }
            self.require_command_custody(&state).await?;
            Ok(Caller::new(request.subject, request.authorization))
        })
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)?
    }

    async fn authorize_resource_command(
        &self,
        access: &layer2_core::resource_access::ResourceAccessService,
        envelope: &AgentCommandEnvelope,
    ) -> Result<CommandExecutionAuthorization, ResourceCommandAuthorizationError> {
        let result = tokio::time::timeout(
            VERIFICATION_TIMEOUT,
            self.retained_resource_command(access, envelope, None),
        )
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)??;
        match result {
            QueuedCommandAuthorization::Execute(proof) => Ok(proof),
            QueuedCommandAuthorization::Revive(_) => Err(CommandAuthorizationError::Revoked.into()),
        }
    }

    async fn authorize_queued_command(
        &self,
        access: &layer2_core::resource_access::ResourceAccessService,
        command: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    ) -> Result<QueuedCommandAuthorization, ResourceCommandAuthorizationError> {
        tokio::time::timeout(
            VERIFICATION_TIMEOUT,
            super::identity_lifetime::command_scope(
                self,
                self.retained_resource_command(access, &command.receipt.envelope, Some(command)),
                || CommandAuthorizationError::Unavailable.into(),
            ),
        )
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)?
    }

    async fn authorize_command_revival(
        &self,
        access: &layer2_core::resource_access::ResourceAccessService,
        command: &layer2_core::sandbox::agent_io::AdmittedAgentCommand,
    ) -> Result<
        std::sync::Arc<layer2_core::sandbox::agent_io::CommandRevivalAuthorization>,
        ResourceCommandAuthorizationError,
    > {
        tokio::time::timeout(
            VERIFICATION_TIMEOUT,
            self.retained_command_revival(access, command),
        )
        .await
        .map_err(|_| CommandAuthorizationError::Unavailable)?
    }
}
