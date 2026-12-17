//! A manual Create owns one startup prompt. Personal command revisions still
//! govern custody of the signed-in owner.
use std::sync::Arc;

use layer2_core::{
    account_deletion::AccountStanding,
    resource_access::{ResourceAccessService, ResourceAccessStoreError, ResourceOwner},
    sandbox::agent_io::CommandSourceGuard,
    SubjectId,
};

use super::*;
use crate::auth::persistence::{AuthStore, SecretDigest};

impl AuthState {
    pub(super) async fn retained_startup_command(
        &self,
        access: &ResourceAccessService,
        envelope: &AgentCommandEnvelope,
    ) -> Result<CommandExecutionAuthorization, ResourceCommandAuthorizationError> {
        require_create(access, envelope).await?;
        let ResourceOwner::Person { subject } = &envelope.owner else {
            return Err(CommandAuthorizationError::Revoked.into());
        };
        let initial = self
            .store
            .subject(subject)
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?
            .ok_or(CommandAuthorizationError::Revoked)?;
        let revision = self.command_authority_revision(&initial)?;
        let mut retained = self.retained_actor_state(subject, &revision).await?;
        let request = self.verify_human_state(&mut retained).await?;
        if self.command_authority_revision(&retained)? != revision
            || request.subject != *subject
            || !request.authorization.allows(Capability::UseOwnSandboxes)
        {
            return Err(CommandAuthorizationError::Revoked.into());
        }
        let mut context = self.resource_request_context(&request);
        context.actor = envelope.actor.clone();
        let credential = request
            .delegated_credential
            .as_deref()
            .ok_or(CommandAuthorizationError::Revoked)?;
        let proof = access
            .authorize_command_execution(&context, credential, envelope)
            .await?;
        let tokens = retained
            .usable_tokens(SystemTime::now())
            .ok_or(CommandAuthorizationError::Revoked)?;
        let guard = Arc::new(StartupCustody {
            access: access.clone(),
            standing: self.standing.clone(),
            store: self.store.clone(),
            owner: subject.clone(),
            incarnation: retained.incarnation.clone(),
            token_generation: retained.token_generation,
            access_token: SecretDigest::identify(
                "startup-command-custody",
                tokens.access_token.expose(),
            ),
        });
        self.require_command_custody(&super::custody::CommandCustody::Personal(retained))
            .await?;
        guard.check(envelope).await?;
        proof.fence().require_current()?;
        Ok(proof.with_source_guard(guard))
    }
}

struct StartupCustody {
    access: ResourceAccessService,
    standing: Arc<dyn AccountStanding>,
    store: Arc<dyn AuthStore>,
    owner: SubjectId,
    incarnation: String,
    token_generation: u64,
    access_token: SecretDigest,
}

#[async_trait::async_trait]
impl CommandSourceGuard for StartupCustody {
    async fn check(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Result<(), CommandAuthorizationError> {
        require_create(&self.access, envelope).await?;
        if self
            .standing
            .authoritative(&self.owner)
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        let current = self
            .store
            .subject(&self.owner)
            .await
            .map_err(|_| CommandAuthorizationError::Unavailable)?
            .ok_or(CommandAuthorizationError::Revoked)?;
        if current.subject != self.owner
            || current.incarnation != self.incarnation
            || current.token_generation != self.token_generation
            || current
                .usable_tokens(SystemTime::now())
                .is_none_or(|tokens| {
                    SecretDigest::identify("startup-command-custody", tokens.access_token.expose())
                        != self.access_token
                })
        {
            return Err(CommandAuthorizationError::Revoked);
        }
        Ok(())
    }
}

async fn require_create(
    access: &ResourceAccessService,
    envelope: &AgentCommandEnvelope,
) -> Result<(), CommandAuthorizationError> {
    match access.manual_startup_command_is_current(envelope).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(CommandAuthorizationError::Revoked),
        Err(ResourceAccessStoreError::Unavailable) => Err(CommandAuthorizationError::Unavailable),
        Err(_) => Err(CommandAuthorizationError::Revoked),
    }
}
