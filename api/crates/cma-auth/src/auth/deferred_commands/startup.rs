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
        let source = StartupSource::capture(&retained, SystemTime::now())
            .ok_or(CommandAuthorizationError::Revoked)?;
        let guard = Arc::new(StartupCustody {
            access: access.clone(),
            standing: self.standing.clone(),
            store: self.store.clone(),
            owner: subject.clone(),
            source,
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
    source: StartupSource,
}

#[derive(PartialEq, Eq)]
struct StartupSource {
    incarnation: String,
    credential: StartupCredential,
}

#[derive(PartialEq, Eq)]
enum StartupCredential {
    Binding {
        id: SecretDigest,
        key: SecretDigest,
    },
    Token {
        generation: u64,
        access: SecretDigest,
    },
}

impl StartupSource {
    // formal: core — Follow the same binding across ordinary renewals and pin all other credentials to their exact token. | person_access::renewal
    fn capture(row: &SubjectAuthState, now: SystemTime) -> Option<Self> {
        row.validate().ok()?;
        let credential = match row.renewal() {
            crate::person_access::Renewal::Handle => {
                let handle = row.access_handle.as_ref()?;
                StartupCredential::Binding {
                    id: SecretDigest::identify("startup-binding", handle.binding_id.expose()),
                    key: SecretDigest::identify("startup-proof", handle.signing_key.expose()),
                }
            }
            _ => StartupCredential::Token {
                generation: row.token_generation,
                access: SecretDigest::identify(
                    "startup-command-custody",
                    row.usable_tokens(now)?.access_token.expose(),
                ),
            },
        };
        Some(Self {
            incarnation: row.incarnation.clone(),
            credential,
        })
    }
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
            || StartupSource::capture(&current, SystemTime::now()).as_ref() != Some(&self.source)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AccessHandle, DurableSubjectTokens, SecretValue};
    use std::time::Duration;

    #[test]
    fn a_delayed_start_follows_only_the_same_binding_and_incarnation() {
        let now = SystemTime::now();
        let later = now + Duration::from_secs(301);
        let mut row = SubjectAuthState::new(
            SubjectId::new("owner"),
            layer2_core::Authorization::none(),
            Default::default(),
            Some(DurableSubjectTokens {
                access_token: SecretValue::new("initial".into()),
                refresh_token: None,
                expires_at: now + Duration::from_secs(300),
            }),
        );
        let ordinary = StartupSource::capture(&row, now).unwrap();
        assert!(StartupSource::capture(&row, later).is_none());
        row.access_handle = Some(AccessHandle {
            binding_id: SecretValue::new("binding".into()),
            signing_key: SecretValue::new("proof".into()),
        });
        let source = StartupSource::capture(&row, now).unwrap();
        assert!(StartupSource::capture(&row, later).as_ref() == Some(&source));
        row.token_generation += 1;
        row.revision += 2;
        let tokens = row.tokens.as_mut().unwrap();
        tokens.access_token = SecretValue::new("renewed".into());
        tokens.expires_at = later + Duration::from_secs(299);
        let check = |current: &SubjectAuthState| {
            StartupSource::capture(current, later).as_ref() == Some(&source)
        };
        assert!(check(&row));
        let mut changed = row.clone();
        changed.incarnation.push('x');
        assert!(!check(&changed));
        let mut changed = row.clone();
        changed.access_handle.as_mut().unwrap().binding_id = SecretValue::new("replacement".into());
        assert!(!check(&changed));
        let mut changed = row.clone();
        changed.access_handle.as_mut().unwrap().signing_key =
            SecretValue::new("replacement".into());
        assert!(!check(&changed));
        row.access_handle = None;
        assert!(!check(&row));
        assert!(StartupSource::capture(&row, later).unwrap() != ordinary);
        row.token_generation = 1;
        assert!(StartupSource::capture(&row, later).unwrap() != ordinary);
        row.tokens = None;
        assert!(!check(&row));
    }
}
