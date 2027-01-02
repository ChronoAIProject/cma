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

struct StartupSource {
    incarnation: String,
    credential: StartupCredential,
}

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

impl StartupCredential {
    // formal: no decision — Borrow the binding or token digests for comparison.
    fn identity(&self) -> crate::person_access::AccessIdentity<'_> {
        use crate::person_access::AccessIdentity;
        match self {
            Self::Binding { id, key } => AccessIdentity::Binding {
                id: id.as_bytes(),
                key: key.as_bytes(),
            },
            Self::Token { generation, access } => AccessIdentity::Token {
                generation: *generation,
                access: access.as_bytes(),
            },
        }
    }
}

impl StartupSource {
    // formal: core — A missing capture ends continuity before comparing the two identities. | access_renewal::startup_matches
    fn still_matches(&self, owner: &SubjectId, row: &SubjectAuthState, now: SystemTime) -> bool {
        let current = Self::capture(row, now);
        crate::access_renewal::startup_matches(
            owner.as_str(),
            row.subject.as_str(),
            &self.incarnation,
            self.credential.identity(),
            current
                .as_ref()
                .map(|source| (source.incarnation.as_str(), source.credential.identity())),
        )
    }

    // formal: core — Use person_access::complete_row and fencing::SubjectFencing::validate before choosing a handle or live token from access_renewal::renewal_source. | access_renewal::verification_step
    fn capture(row: &SubjectAuthState, now: SystemTime) -> Option<Self> {
        use crate::access_renewal::{verification_step, VerificationPoint, VerificationStep};
        let tokens = row.usable_tokens(now);
        let credential = match verification_step(VerificationPoint::Capture {
            valid: row.validate().is_ok(),
            handle: row.renewal() == crate::person_access::Renewal::Handle,
            usable: tokens.is_some(),
        }) {
            VerificationStep::Binding => {
                let handle = row.access_handle.as_ref()?;
                StartupCredential::Binding {
                    id: SecretDigest::identify("startup-binding", handle.binding_id.expose()),
                    key: SecretDigest::identify("startup-proof", handle.signing_key.expose()),
                }
            }
            VerificationStep::Token => StartupCredential::Token {
                generation: row.token_generation,
                access: SecretDigest::identify(
                    "startup-command-custody",
                    tokens?.access_token.expose(),
                ),
            },
            _ => return None,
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
        if !self
            .source
            .still_matches(&self.owner, &current, SystemTime::now())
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
        let owner = row.subject.clone();
        let ordinary = StartupSource::capture(&row, now).unwrap();
        assert!(ordinary.still_matches(&owner, &row, now));
        assert!(!ordinary.still_matches(&SubjectId::new("other"), &row, now));
        let mut other_generation = row.clone();
        other_generation.token_generation += 1;
        assert!(!ordinary.still_matches(&owner, &other_generation, now));
        assert!(StartupSource::capture(&row, later).is_none());
        row.access_handle = Some(AccessHandle {
            binding_id: SecretValue::new("binding".into()),
            signing_key: SecretValue::new("proof".into()),
        });
        let source = StartupSource::capture(&row, now).unwrap();
        assert!(source.still_matches(&owner, &row, later));
        row.token_generation += 1;
        row.revision += 2;
        let tokens = row.tokens.as_mut().unwrap();
        tokens.access_token = SecretValue::new("renewed".into());
        tokens.expires_at = later + Duration::from_secs(299);
        let check = |current: &SubjectAuthState| source.still_matches(&owner, current, later);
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
        assert!(!ordinary.still_matches(&owner, &row, later));
        row.token_generation = 1;
        assert!(!ordinary.still_matches(&owner, &row, later));
        row.tokens = None;
        assert!(!check(&row));
    }
}
