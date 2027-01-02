//! Authenticated resource policy boundary. Public metadata and historical
//! receipts cannot provide the actor, owner or live organization evidence.

use std::{collections::BTreeSet, sync::Arc, time::SystemTime};

use cma_access::guild_launch::{self, GuildLaunchResources};
use futures_util::future::BoxFuture;

use crate::{Authorization, SubjectId};

use super::{agent_projection::AgentProjectionOwner, *};

mod deferred_standing;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResourceAccessError {
    #[error("account deletion is in progress")]
    AccountDeletionInProgress,
    #[error("the personal Agent's Sandbox is missing")]
    OwnerAgentSandboxMissing,
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error(transparent)]
    Store(#[from] ResourceAccessStoreError),
    #[error(transparent)]
    Membership(#[from] MembershipError),
}

/// This result is internal evidence, not a public resource projection. A narrow
/// Agent decision authorizes only that Agent; parent metadata needs its own check.
pub struct AuthorizedResource {
    pub snapshot: ResourceAccessSnapshot,
    pub decision: AccessDecision,
    pub(crate) caller: crate::Caller,
    pub(crate) binding: Option<crate::sandbox::binding::BindingConversationAuthority>,
}

#[derive(Clone, Copy, Default)]
struct OpeningAuthorization {
    runtime: Option<crate::RuntimeCapability>,
    caller_standing_checked: bool,
    allow_deferred_opening: bool,
}

#[derive(Clone)]
pub struct ResourceAccessService {
    pub(super) execution: Option<execution::ResourceExecutionPolicy>,
    pub(super) store: Arc<dyn ResourceShareStore>,
    pub(super) bindings: Option<Arc<super::binding::BindingAuthority>>,
    pub(super) organizations: Arc<dyn OrganizationAuthority>,
    pub(super) standing: Arc<dyn crate::account_deletion::AccountStanding>,
    pub(super) directory: Option<Arc<crate::UserDirectory>>,
    observation_snapshot: bool,
}

#[async_trait::async_trait]
impl GuildLaunchResources for ResourceAccessService {
    type Snapshot = ResourceAccessSnapshot;
    type Error = ResourceAccessError;

    async fn require_standing(&self, owner: &SubjectId) -> Result<(), Self::Error> {
        self.require_account_available(owner, false).await
    }

    async fn read_snapshot(&self, target: &ResourceTarget) -> Result<Self::Snapshot, Self::Error> {
        self.opening_snapshot(target, None).await
    }

    fn snapshot_owner(
        snapshot: &Self::Snapshot,
        target: &ResourceTarget,
    ) -> Result<ResourceOwner, Self::Error> {
        Ok(snapshot.scope(target)?.owner)
    }
}

impl ResourceAccessService {
    pub fn new(
        store: Arc<dyn ResourceShareStore>,
        organizations: Arc<dyn OrganizationAuthority>,
    ) -> Self {
        Self {
            store,
            organizations,
            directory: None,
            observation_snapshot: false,
            standing: Arc::new(crate::account_deletion::AvailableAccounts),
            bindings: None,
            execution: None,
        }
    }

    // formal: no decision — Forward the exact command to the configured internal reservation reader.
    pub(crate) async fn read_credit_interrupt_reservation(
        &self,
        command: &crate::sandbox::agent_io::AdmittedAgentCommand,
    ) -> Result<Option<crate::sandbox::agent_io::CreditInterruptReservation>, ResourceAccessError>
    {
        self.store
            .credit_interrupt_reservation(command)
            .await
            .map_err(Into::into)
    }

    // formal: no decision — Run the existing account-deletion check for the original payer, then read the target.
    pub(crate) async fn read_credit_interrupt_snapshot(
        &self,
        payer: &SubjectId,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        self.require_account_available(payer, false).await?;
        self.read_snapshot(target).await.map_err(Into::into)
    }

    pub async fn manual_startup_command_is_current(
        &self,
        envelope: &crate::sandbox::agent_io::AgentCommandEnvelope,
    ) -> Result<bool, ResourceAccessStoreError> {
        self.store.manual_startup_command_is_current(envelope).await
    }

    pub(crate) async fn authorize_guild_launch(
        &self,
        owner: &SubjectId,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        let authorized =
            guild_launch::authorize_guild_launch(self, owner, target, capability).await?;
        Ok(AuthorizedResource {
            snapshot: authorized.snapshot,
            decision: authorized.decision,
            caller: authorized.caller,
            binding: None,
        })
    }

    pub(crate) fn for_control_receipt(&self) -> Self {
        Self {
            observation_snapshot: true,
            ..self.clone()
        }
    }

    pub(super) fn read_snapshot<'a>(
        &'a self,
        target: &'a ResourceTarget,
    ) -> BoxFuture<'a, Result<ResourceAccessSnapshot, ResourceAccessStoreError>> {
        // Keep the snapshot read out of its callers' poll frames.
        Box::pin(async move {
            if self.observation_snapshot {
                self.store
                    .resource_access_observation_snapshot(target)
                    .await
            } else {
                self.store.resource_access_snapshot(target).await
            }
        })
    }

    /// Read current stores and obtain new evidence for all relevant organizations.
    /// Call again before each deferred effect and before a stream's deadline.
    pub async fn authorize(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_initial(
            context,
            credential,
            target,
            capability,
            purpose,
            OpeningAuthorization::default(),
        )
        .await
    }

    pub(crate) fn accepts_opening_standing(
        &self,
        opening: &crate::account_deletion::OpeningAccountStanding,
        caller: &crate::SubjectId,
    ) -> bool {
        opening.covers(&self.standing, caller)
    }

    pub(crate) fn supports_direct_personal_command_admission(&self) -> bool {
        self.execution.is_none() && self.store.supports_direct_personal_command_admission()
    }

    pub(crate) async fn require_opening_standing(
        &self,
        subject: &crate::SubjectId,
        opening: Option<&crate::account_deletion::OpeningAccountStanding>,
    ) -> Result<(), ResourceAccessError> {
        if opening.is_some_and(|proof| self.accepts_opening_standing(proof, subject)) {
            return Ok(());
        }
        if let Some(deferred) = deferred_standing::claim_deferred_standing(subject) {
            let covered = deferred.covers(&self.standing, subject);
            deferred_standing::resolve_deferred_standing(deferred).await?;
            if covered {
                return Ok(());
            }
        }
        self.require_account_available(subject, false).await
    }

    pub(crate) async fn authorize_sandbox_detail(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        opening: &crate::account_deletion::OpeningAccountStanding,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_with_opening_standing(
            context,
            credential,
            target,
            ResourceCapability::ViewDetails,
            opening,
        )
        .await
    }

    pub(crate) async fn authorize_with_opening_standing(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        opening: &crate::account_deletion::OpeningAccountStanding,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_for_purpose_with_opening_standing(
            context,
            credential,
            target,
            capability,
            AccessPurpose::Read,
            Some(opening),
        )
        .await
    }

    pub(crate) async fn authorize_for_purpose_with_opening_standing(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        opening: Option<&crate::account_deletion::OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        let caller_standing_checked = opening
            .is_some_and(|proof| self.accepts_opening_standing(proof, &context.caller.subject));
        self.authorize_initial(
            context,
            credential,
            target,
            capability,
            purpose,
            OpeningAuthorization {
                runtime: None,
                caller_standing_checked,
                allow_deferred_opening: !caller_standing_checked && opening.is_none(),
            },
        )
        .await
    }

    pub(crate) async fn authorize_agent_projection(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        runtime: crate::RuntimeCapability,
        opening: Option<&crate::account_deletion::OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_initial(
            context,
            credential,
            target,
            capability,
            AccessPurpose::Read,
            OpeningAuthorization {
                runtime: Some(runtime),
                caller_standing_checked: opening.is_some_and(|proof| {
                    self.accepts_opening_standing(proof, &context.caller.subject)
                }),
                allow_deferred_opening: false,
            },
        )
        .await
    }

    async fn authorize_initial(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        opening: OpeningAuthorization,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        if !context.validate_principal() {
            return Err(AccessError::NotFound.into());
        }
        if !opening.caller_standing_checked && opening.allow_deferred_opening {
            if let Some(deferred) =
                deferred_standing::claim_deferred_standing(&context.caller.subject)
            {
                return self
                    .authorize_after_deferred_standing(
                        context, credential, target, capability, purpose, deferred,
                    )
                    .await;
            }
        }
        if !opening.caller_standing_checked {
            self.require_account_available(&context.caller.subject, false)
                .await?;
        }
        if let Some(policy) = &self.execution {
            policy
                .require_active()
                .await
                .map_err(execution::access_error)?;
        }
        self.authorize_after_account_check(
            context, credential, target, capability, purpose, opening,
        )
        .await
    }

    // Construct the heavier future after the account check, outside its polling frame.
    fn authorize_after_account_check<'a>(
        &'a self,
        context: &'a CallerContext,
        credential: Option<&'a str>,
        target: &'a ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        opening: OpeningAuthorization,
    ) -> BoxFuture<'a, Result<AuthorizedResource, ResourceAccessError>> {
        Box::pin(self.authorize_resource(context, credential, target, capability, purpose, opening))
    }

    async fn authorize_resource(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        opening: OpeningAuthorization,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        if context.credential_source == CredentialSource::Binding {
            return self.authorize_binding(context, target, capability).await;
        }
        let snapshot = self
            .opening_snapshot(
                target,
                opening.runtime.map(|runtime| AgentProjectionOwner {
                    caller: &context.caller,
                    context: Some(context),
                    capability,
                    runtime,
                }),
            )
            .await?;
        self.authorize_with_snapshot(context, credential, target, capability, purpose, snapshot)
            .await
    }

    async fn authorize_with_snapshot(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        snapshot: ResourceAccessSnapshot,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        let scope = snapshot.scope(target)?;
        let mut current = context.clone();
        // Admission/stream callers cannot smuggle old evidence into a new check.
        current.memberships.clear();
        let independent =
            AccessDecision::evaluate(&current, &scope, &[], purpose, SystemTime::now())?;
        if independent.allows(capability)
            && (matches!(&scope.owner, ResourceOwner::Person { subject } if subject == &context.caller.subject)
                || !context
                    .caller
                    .authorization
                    .allows(crate::Capability::UseOwnSandboxes))
        {
            // Caller standing was already verified either by the opening proof
            // or at the top of authorize_initial; skip re-checking the same owner.
            if !matches!(&scope.owner, ResourceOwner::Person { subject } if subject == &context.caller.subject)
            {
                self.require_owner_available(&scope.owner, false).await?;
            }
            return Ok(AuthorizedResource {
                snapshot,
                decision: independent,
                caller: context.caller.clone(),
                binding: None,
            });
        }
        let organizations: BTreeSet<_> = snapshot
            .shares
            .iter()
            .filter(|share| {
                share
                    .link
                    .as_ref()
                    .is_none_or(|link| link.accepted_subjects.contains(&context.caller.subject))
            })
            .filter_map(|share| {
                share
                    .organization_recipient()
                    .map(|id| id.as_str().to_owned())
            })
            .chain(match &scope.owner {
                ResourceOwner::Organization { subject } => Some(subject.as_str().to_owned()),
                ResourceOwner::Person { .. } => None,
            })
            .collect();
        let mut unavailable = false;
        // Bound the entire lookup set, including a resource with many grants.
        // Successfully obtained independent grants survive another org's outage.
        let lookup = async {
            for organization in organizations {
                let Some(credential) = credential else {
                    unavailable = true;
                    break;
                };
                match self
                    .organizations
                    .organization_context(
                        &context.caller,
                        credential,
                        &SubjectId::new(organization.clone()),
                    )
                    .await
                {
                    Ok(evidence) => {
                        if !evidence.validate_principal()
                            || evidence.credential != context.credential
                            || evidence.caller.subject != context.caller.subject
                            || evidence.memberships.len() != 1
                            || evidence.memberships[0].organization.as_str() != organization
                        {
                            unavailable = true;
                            continue;
                        }
                        current.caller.authorization =
                            Authorization::new(current.caller.authorization.iter().filter(
                                |capability| evidence.caller.authorization.allows(*capability),
                            ));
                        current.memberships.extend(evidence.memberships);
                    }
                    Err(MembershipError::NotMember) => {}
                    Err(_) => unavailable = true,
                }
            }
        };
        if tokio::time::timeout(std::time::Duration::from_secs(15), lookup)
            .await
            .is_err()
        {
            unavailable = true;
        }
        // Membership IO must not hold a stale grant or retain an old root identity.
        let mut refreshed = self.read_snapshot(target).await?;
        if let Some(policy) = &self.execution {
            policy
                .filter_shares(&mut refreshed)
                .await
                .map_err(execution::access_error)?;
        }
        if snapshot.fence() != refreshed.fence() {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        self.require_account_available(&context.caller.subject, false)
            .await?;
        let decision = AccessDecision::evaluate(
            &current,
            &refreshed.scope(target)?,
            &refreshed.shares,
            purpose,
            SystemTime::now(),
        )?;
        if let Err(error) = decision.require(capability) {
            if unavailable {
                return Err(MembershipError::Unavailable.into());
            }
            return Err(error.into());
        }
        self.require_owner_available(&refreshed.scope(target)?.owner, false)
            .await?;
        Ok(AuthorizedResource {
            snapshot: refreshed,
            binding: None,
            caller: context.caller.clone(),
            decision,
        })
    }

    pub(super) async fn personal_owner(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        if !context.validate_principal() || context.actor.ordinary_subject().is_none() {
            return Err(AccessError::NotFound.into());
        }
        let snapshot = self
            .authorize(
                context,
                credential,
                target,
                ResourceCapability::ManageSharing,
                AccessPurpose::Mutation {
                    started_at: SystemTime::now(),
                },
            )
            .await?
            .snapshot;
        if !matches!(snapshot.scope(target)?.owner, ResourceOwner::Person { subject }
            if subject == context.caller.subject)
        {
            return Err(AccessError::Forbidden.into());
        }
        Ok(snapshot)
    }
}
