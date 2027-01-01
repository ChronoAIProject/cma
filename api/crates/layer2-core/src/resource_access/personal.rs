use crate::Caller;

use super::{agent_projection::AgentProjectionOwner, *};

impl ResourceAccessService {
    /// Compatibility boundaries remain personal-only, but still read the actual
    /// owner kind. A retained organization sidecar cannot become a person by
    /// passing its raw owner ID through an older interface.
    pub async fn authorize_personal(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_personal_with_opening_standing(caller, target, capability, None)
            .await
    }

    pub(crate) async fn authorize_personal_with_opening_standing(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
        opening: Option<&crate::account_deletion::OpeningAccountStanding>,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        let caller_standing_checked =
            opening.is_some_and(|proof| self.accepts_opening_standing(proof, &caller.subject));
        self.authorize_personal_inner(caller, target, capability, None, caller_standing_checked)
            .await
    }

    pub(crate) async fn authorize_personal_initial(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
        runtime: Option<crate::RuntimeCapability>,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_personal_inner(caller, target, capability, runtime, false)
            .await
    }

    async fn authorize_personal_inner(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
        runtime: Option<crate::RuntimeCapability>,
        caller_standing_checked: bool,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        if !caller_standing_checked {
            self.require_account_available(&caller.subject, false)
                .await?;
        }
        let snapshot = self
            .opening_snapshot(
                target,
                runtime.map(|runtime| AgentProjectionOwner {
                    caller,
                    context: None,
                    capability,
                    runtime,
                }),
            )
            .await?;
        let ResourceOwner::Person { subject } = snapshot.scope(target)?.owner else {
            return Err(AccessError::NotFound.into());
        };
        let decision = AccessDecision::personal(caller, &subject);
        decision.require(capability)?;
        if subject != caller.subject {
            self.require_owner_available(&snapshot.scope(target)?.owner, false)
                .await?;
        }
        Ok(AuthorizedResource {
            snapshot,
            decision,
            caller: caller.clone(),
            binding: None,
        })
    }

    /// Fence a buffered result immediately before release. This does not renew
    /// membership evidence; expired decisions require a fresh authorization.
    pub async fn validate_read_result(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<(), ResourceAccessError> {
        self.current_read_snapshot(authorized, target, capability)
            .await
            .map(|_| ())
    }

    pub(crate) async fn validate_sandbox_detail_result(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
    ) -> Result<(), ResourceAccessError> {
        self.validate_read_result(authorized, target, ResourceCapability::ViewDetails)
            .await
    }

    /// Obtain the next aggregate under the original policy and lifetime. This
    /// cannot renew a stream or adopt changed ownership/shares/target ancestry.
    #[doc(hidden)]
    pub async fn current_read_snapshot(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        authorized.decision.require(capability)?;
        let original_scope = authorized.snapshot.scope(target)?;
        let distinct_owner = !matches!(
            &original_scope.owner,
            ResourceOwner::Person { subject } if subject == &authorized.caller.subject
        );
        // Snapshot reads and account standing queries use independent stores/sessions;
        // overlap them while preserving exact snapshot-first error precedence.
        let (current, caller_standing, owner_standing) = tokio::join!(
            self.read_snapshot(target),
            self.require_account_available(&authorized.caller.subject, false),
            async {
                if distinct_owner {
                    self.require_owner_available(&original_scope.owner, false)
                        .await
                } else {
                    Ok(())
                }
            },
        );
        let current = current?;
        caller_standing?;
        owner_standing?;
        self.validate_current_read_snapshot_after_standing(
            authorized,
            target,
            capability,
            &original_scope,
            &current,
        )
        .await?;
        Ok(current)
    }

    /// One response for one atomic pair. The first check covers the caller
    /// and owner, and both capabilities must still match this exact scope.
    #[doc(hidden)]
    pub async fn validate_paired_read_result(
        &self,
        target: &ResourceTarget,
        first: (&AuthorizedResource, ResourceCapability),
        second: (&AuthorizedResource, ResourceCapability),
    ) -> Result<(), ResourceAccessError> {
        let (first, first_capability) = first;
        let (second, second_capability) = second;
        if first.caller.subject != second.caller.subject {
            return Err(AccessError::NotFound.into());
        }
        let current = self
            .current_read_snapshot(first, target, first_capability)
            .await?;
        second.decision.require(second_capability)?;
        let scope = second.snapshot.scope(target)?;
        self.validate_current_read_snapshot_after_standing(
            second,
            target,
            second_capability,
            &scope,
            &current,
        )
        .await
    }

    /// Validate a snapshot already read under the store's current transaction.
    /// Inventory release validation uses this to check every row while keeping
    /// all current reads on one Mongo session.
    #[tracing::instrument(
        level = "debug",
        target = "cma.agent_inventory",
        name = "authorize",
        skip_all
    )]
    pub(crate) async fn validate_current_read_snapshot(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        capability: ResourceCapability,
        current: &ResourceAccessSnapshot,
    ) -> Result<(), ResourceAccessError> {
        authorized.decision.require(capability)?;
        let original_scope = authorized.snapshot.scope(target)?;
        self.require_account_available(&authorized.caller.subject, false)
            .await?;
        if !matches!(
            &original_scope.owner,
            ResourceOwner::Person { subject } if subject == &authorized.caller.subject
        ) {
            self.require_owner_available(&original_scope.owner, false)
                .await?;
        }
        self.validate_current_read_snapshot_after_standing(
            authorized,
            target,
            capability,
            &original_scope,
            current,
        )
        .await
    }

    async fn validate_current_read_snapshot_after_standing(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        capability: ResourceCapability,
        original_scope: &ResourceScope,
        current: &ResourceAccessSnapshot,
    ) -> Result<(), ResourceAccessError> {
        if current.fence() != authorized.snapshot.fence()
            || &current.scope(target)? != original_scope
        {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        self.validate_binding_authority(authorized).await?;
        if let Some(policy) = &self.execution {
            policy
                .validate_read(authorized, capability)
                .await
                .map_err(execution::access_error)?;
        }
        authorized.decision.require(capability)?;
        Ok(())
    }

    /// Recheck the captured caller and owner without renewing policy evidence
    /// or reading the resource store. Live batches use this before every delta.
    pub(crate) async fn validate_read_standing(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
    ) -> Result<(), ResourceAccessError> {
        self.require_account_available(&authorized.caller.subject, false)
            .await?;
        let owner = authorized.snapshot.scope(target)?.owner;
        if !matches!(&owner, ResourceOwner::Person { subject } if subject == &authorized.caller.subject)
        {
            self.require_owner_available(&owner, false).await?;
        }
        Ok(())
    }
}

impl ResourceAccessService {
    pub(crate) async fn computer_recovery_snapshot(
        &self,
        requester: &crate::sandbox::agent_access_tool::AgentAccessRequester,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        let target = ResourceTarget::Agent {
            agent_id: requester.agent_id.clone(),
        };
        self.require_account_available(&requester.owner, false)
            .await?;
        if let Some(policy) = &self.execution {
            policy
                .require_active()
                .await
                .map_err(super::execution::access_error)?;
        }
        let snapshot = self.store.resource_access_snapshot(&target).await?;
        let scope = snapshot.scope(&target)?;
        let sandbox = &snapshot.lineage.sandbox;
        let agent = snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(AccessError::NotFound)?;
        if scope.owner
            != (ResourceOwner::Person {
                subject: requester.owner.clone(),
            })
            || requester.creation.owner != scope.owner
            || sandbox.id != requester.sandbox_id
            || sandbox.created_at != requester.creation.sandbox_created_at
            || sandbox.runtime.as_ref() != Some(&requester.runtime)
            || agent.id != requester.creation.agent_id
            || agent.created_at != requester.creation.agent_created_at
            || agent.creation_fingerprint != requester.creation.creation_fingerprint
            || agent.workspace_id != requester.creation.workspace_id
            || agent.worktree_id != requester.creation.worktree_id
            || agent.conversation.conversation_id.as_deref() != Some(&requester.conversation)
            || agent.conversation.runtime_generation != requester.runtime.provision_generation
        {
            return Err(AccessError::NotFound.into());
        }
        Ok(snapshot)
    }
}
