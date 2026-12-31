//! Personal inventory uses the same per-resource policy with a batched release fence.
use super::*;
use crate::sandbox::store::{Page, PageRequest};
use crate::sandbox::{Agent, AgentListQuery};
use crate::Caller;

impl ResourceAccessService {
    pub(crate) async fn personal_agent_orphans(
        &self,
        caller: &Caller,
        query: &AgentListQuery,
        request: &PageRequest,
        page: &Page<Agent>,
    ) -> Result<Option<std::collections::BTreeSet<crate::AgentId>>, ResourceAccessError> {
        let Some(fence) = self.store.personal_agent_orphan_fence(&page.items).await? else {
            return Ok(None);
        };
        Self::validate_personal_agent_orphans(caller, query, request, page, fence)
    }

    pub fn validate_personal_agent_orphans(
        caller: &Caller,
        query: &AgentListQuery,
        request: &PageRequest,
        page: &Page<Agent>,
        fence: PersonalAgentOrphanFence,
    ) -> Result<Option<std::collections::BTreeSet<crate::AgentId>>, ResourceAccessError> {
        use std::collections::{BTreeMap, BTreeSet};

        if page.items.len() > usize::from(request.limit)
            || (page.next.is_some() && page.items.len() != usize::from(request.limit))
        {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        if fence.orphaned.is_empty() {
            return Ok(None);
        }
        let mut selected = BTreeMap::new();
        let mut previous = request.cursor.as_deref();
        for agent in &page.items {
            if agent.owner != caller.subject
                || !query.matches(&agent.sandbox_id, &agent.workspace_id, agent.status)
                || previous.is_some_and(|cursor| cursor >= agent.id.as_str())
            {
                return Err(ResourceAccessStoreError::Corrupt.into());
            }
            previous = Some(agent.id.as_str());
            selected.insert(&agent.id, agent);
        }
        if page.next.as_deref() != page.next.as_ref().and(previous) {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        for snapshot in &fence.complete {
            let agent = personal_agent(caller, snapshot)?;
            if selected.remove(&agent.id) != Some(agent) {
                return Err(ResourceAccessStoreError::Conflict.into());
            }
        }
        let mut orphaned = BTreeSet::new();
        for agent in fence.orphaned {
            if selected.remove(&agent.id) != Some(&agent) {
                return Err(ResourceAccessStoreError::Conflict.into());
            }
            AccessDecision::personal(caller, &agent.owner)
                .require(ResourceCapability::ViewDetails)?;
            orphaned.insert(agent.id);
        }
        if !selected.is_empty() {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        tracing::warn!(
            count = orphaned.len(),
            "Personal Agent inventory contains missing Sandboxes"
        );
        Ok(Some(orphaned))
    }

    pub(crate) async fn personal_inventory_parents(
        &self,
        caller: &Caller,
        targets: &[ResourceTarget],
    ) -> Result<Option<Vec<(ResourceTarget, AuthorizedResource)>>, ResourceAccessError> {
        if targets.is_empty() {
            return Ok(None);
        }
        let Some(current) = self
            .store
            .personal_agent_inventory_fence(&[], targets)
            .await?
        else {
            return Ok(None);
        };
        if !current.agents.is_empty() || current.parents.len() != targets.len() {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        targets
            .iter()
            .cloned()
            .zip(current.parents)
            .map(|(target, snapshot)| {
                let ResourceOwner::Person { subject } = snapshot.scope(&target)?.owner else {
                    return Err(AccessError::NotFound.into());
                };
                let decision = AccessDecision::personal(caller, &subject);
                decision.require(ResourceCapability::ViewDetails)?;
                Ok((
                    target,
                    AuthorizedResource {
                        snapshot,
                        decision,
                        caller: caller.clone(),
                        binding: None,
                    },
                ))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    /// Reuse complete current snapshots for a personal provenance scan, including
    /// its hidden lookahead. Each original decision keeps its own policy fence.
    pub(crate) async fn personal_agent_fences(
        &self,
        authorized: &[AuthorizedResource],
        parents: &[(ResourceTarget, AuthorizedResource)],
    ) -> Result<Option<Vec<ResourceAccessSnapshot>>, ResourceAccessError> {
        let agents = authorized
            .iter()
            .map(|held| {
                held.snapshot
                    .lineage
                    .agent
                    .clone()
                    .ok_or(ResourceAccessStoreError::Corrupt)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let current = if parents.is_empty() {
            let Some(current) = self.store.personal_agent_page_fence(&agents).await? else {
                return Ok(None);
            };
            current
        } else {
            let targets = parents
                .iter()
                .map(|(target, _)| target.clone())
                .collect::<Vec<_>>();
            let current = self
                .store
                .personal_agent_inventory_fence(&agents, &targets)
                .await?
                .ok_or(ResourceAccessStoreError::Unavailable)?;
            if current.parents.len() != parents.len() {
                return Err(ResourceAccessStoreError::Conflict.into());
            }
            for ((target, held), snapshot) in parents.iter().zip(&current.parents) {
                self.validate_current_read_snapshot(
                    held,
                    target,
                    ResourceCapability::ViewDetails,
                    snapshot,
                )
                .await?;
            }
            current.agents
        };
        if current.len() != authorized.len() {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        for ((held, agent), snapshot) in authorized.iter().zip(agents).zip(&current) {
            if snapshot.lineage.agent.as_ref() != Some(&agent) {
                return Err(ResourceAccessStoreError::Conflict.into());
            }
            self.validate_current_read_snapshot(
                held,
                &ResourceTarget::Agent { agent_id: agent.id },
                ResourceCapability::ViewDetails,
                snapshot,
            )
            .await?;
        }
        Ok(Some(current))
    }

    /// Reuse the same bounded final-fence boundary for organization inventory.
    /// Organization policy evaluation remains in the inventory service.
    pub(crate) async fn organization_agent_fences(
        &self,
        authorized: &[AuthorizedResource],
    ) -> Result<Option<Vec<ResourceAccessSnapshot>>, ResourceAccessError> {
        let agents = authorized
            .iter()
            .map(|held| {
                held.snapshot
                    .lineage
                    .agent
                    .clone()
                    .ok_or(ResourceAccessStoreError::Corrupt)
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.store
            .organization_agent_page_fence(&agents)
            .await
            .map_err(Into::into)
    }

    pub(crate) async fn personal_agent_page(
        &self,
        caller: &Caller,
        query: &AgentListQuery,
        request: &PageRequest,
        page: &Page<Agent>,
    ) -> Result<bool, ResourceAccessError> {
        let Some(current) = self.store.personal_agent_page_fence(&page.items).await? else {
            return Ok(false);
        };
        if page.items.len() > usize::from(request.limit)
            || (page.next.is_some() && page.items.len() != usize::from(request.limit))
        {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        if current.len() != page.items.len() {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        let mut previous = request.cursor.as_deref();
        for (selected, snapshot) in page.items.iter().zip(&current) {
            let agent = personal_agent(caller, snapshot)?;
            // Selection is not authority. Release only the exact selected Agent
            // under this fresh, complete parent/policy/share snapshot.
            if agent != selected {
                return Err(ResourceAccessStoreError::Conflict.into());
            }
            if !query.matches(&agent.sandbox_id, &agent.workspace_id, agent.status) || previous.is_some_and(|id| agent.id.as_str() <= id) {
                return Err(ResourceAccessStoreError::Corrupt.into());
            }
            previous = Some(agent.id.as_str());
        }
        if page.next.as_deref() != page.next.as_ref().and(previous) {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        Ok(true)
    }

    pub(crate) async fn require_personal_caller_standing(
        &self,
        caller: &Caller,
    ) -> Result<(), ResourceAccessError> {
        self.require_account_available(&caller.subject, false).await
    }

    /// Fence a bounded personal Sandbox inventory page with one batched authority
    /// snapshot read and one caller standing check instead of per-row reads.
    pub(crate) async fn validate_personal_sandbox_page(
        &self,
        caller: &Caller,
        query: &crate::sandbox::OwnerSandboxQuery,
        sandboxes: &[crate::sandbox::Sandbox],
    ) -> Result<(), ResourceAccessError> {
        if sandboxes.is_empty() {
            return Ok(());
        }
        let targets: Vec<ResourceTarget> = sandboxes
            .iter()
            .map(|sandbox| ResourceTarget::Sandbox {
                sandbox_id: sandbox.id.clone(),
            })
            .collect();
        let (fences, standing, active) = tokio::join!(
            async {
                match self.store.personal_sandbox_page_fence(sandboxes).await? {
                    Some(fences) => Ok(fences),
                    None => self
                        .store
                        .resource_access_snapshots(&targets)
                        .await?
                        .into_iter()
                        .map(PersonalSandboxFence::from_snapshot)
                        .collect(),
                }
            },
            self.require_account_available(&caller.subject, false),
            async {
                if let Some(policy) = &self.execution {
                    policy
                        .require_active()
                        .await
                        .map_err(execution::access_error)
                } else {
                    Ok(())
                }
            },
        );
        let fences = fences?;
        standing?;
        active?;
        if fences.len() != sandboxes.len() {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        for ((selected, target), fence) in sandboxes.iter().zip(&targets).zip(&fences) {
            let scope = fence.scope(target)?;
            let ResourceOwner::Person { subject } = scope.owner else {
                return Err(AccessError::NotFound.into());
            };
            AccessDecision::personal(caller, &subject).require(ResourceCapability::ViewDetails)?;
            let current = &fence.sandbox;
            if current.id != selected.id
                || current.owner != selected.owner
                || current.created_at != selected.created_at
                || !query.matches_status(current.status)
            {
                return Err(ResourceAccessStoreError::Conflict.into());
            }
        }
        Ok(())
    }
}

#[tracing::instrument(
    level = "debug",
    target = "cma.agent_inventory",
    name = "authorize",
    skip_all
)]
fn personal_agent<'a>(
    caller: &Caller,
    snapshot: &'a ResourceAccessSnapshot,
) -> Result<&'a Agent, ResourceAccessError> {
    let agent = snapshot
        .lineage
        .agent
        .as_ref()
        .ok_or(ResourceAccessStoreError::Corrupt)?;
    let target = ResourceTarget::Agent {
        agent_id: agent.id.clone(),
    };
    let ResourceOwner::Person { subject } = snapshot.scope(&target)?.owner else {
        return Err(AccessError::NotFound.into());
    };
    AccessDecision::personal(caller, &subject).require(ResourceCapability::ViewDetails)?;
    Ok(agent)
}
