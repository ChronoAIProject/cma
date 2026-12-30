use super::{
    valid_guild_workspace_id, AgentFacts, AgentPresence, GuildShare, GuildShareAgents,
    GuildShareError, GuildShareState, GuildShareStore,
};
use crate::rules::{guild_agent_owned, guild_share_change, GuildShareChange};
use layer2_core::{
    account_deletion::AccountStanding, authz::Capability, ids::GuildShareId, AgentId, Caller,
    SubjectId,
};
use std::sync::Arc;

const MAX_PAGE: usize = 100;
const CLOSE_ATTEMPTS: usize = 4;

/// A share as a worker must see it before the shared Agent takes work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildShareResolution {
    pub share: GuildShare,
    /// The replaced Agent still has a turn running or input waiting.
    pub handover_pending: bool,
}

pub struct GuildShareService {
    store: Arc<dyn GuildShareStore>,
    agents: Arc<dyn GuildShareAgents>,
    standing: Arc<dyn AccountStanding>,
    admission: bool,
}

impl GuildShareService {
    /// With `admission` off no share is created, restored or given a new
    /// Agent. Reading, cancelling and closing stay available.
    // formal: no decision — Store the supplied fields and service references.
    pub fn new(
        store: Arc<dyn GuildShareStore>,
        agents: Arc<dyn GuildShareAgents>,
        standing: Arc<dyn AccountStanding>,
        admission: bool,
    ) -> Self {
        Self {
            store,
            agents,
            standing,
            admission,
        }
    }

    /// Returns the share and whether this call created it. An existing share
    /// is returned as it stands; a cancelled one is not reactivated.
    pub async fn create(
        &self,
        caller: &Caller,
        agent: &AgentId,
        guild_workspace_id: &str,
    ) -> Result<(GuildShare, bool), GuildShareError> {
        require(caller)?;
        if !valid_guild_workspace_id(guild_workspace_id) {
            return Err(GuildShareError::Invalid("invalid guild workspace id"));
        }
        let owner = &caller.subject;
        self.require_admission(owner).await?;
        self.require_own_agent(owner, agent).await?;
        if let Some(existing) = self
            .store
            .for_agent(owner, guild_workspace_id, agent)
            .await?
        {
            return Ok((self.existing(existing, agent).await?, false));
        }
        let share = GuildShare::new(
            owner.clone(),
            guild_workspace_id.to_owned(),
            agent.clone(),
            layer2_core::now_rfc3339(),
        );
        share.validate()?;
        match self.store.insert(&share).await {
            Ok(()) => Ok((share, true)),
            Err(GuildShareError::AgentAlreadyShared) => {
                let existing = self
                    .store
                    .for_agent(owner, guild_workspace_id, agent)
                    .await?
                    .ok_or(GuildShareError::Unavailable)?;
                Ok((self.existing(existing, agent).await?, false))
            }
            Err(error) => Err(error),
        }
    }

    pub async fn get(
        &self,
        caller: &Caller,
        id: &GuildShareId,
    ) -> Result<GuildShare, GuildShareError> {
        require(caller)?;
        let share = self.owned(caller, id).await?;
        self.settled(share).await
    }

    pub async fn list(
        &self,
        caller: &Caller,
        after: Option<&GuildShareId>,
        limit: usize,
    ) -> Result<Vec<GuildShare>, GuildShareError> {
        require(caller)?;
        if !(1..=MAX_PAGE).contains(&limit) {
            return Err(GuildShareError::Invalid("limit must be between 1 and 100"));
        }
        let mut shares = Vec::new();
        for share in self.store.list(&caller.subject, after, limit).await? {
            shares.push(self.settled(share).await?);
        }
        Ok(shares)
    }

    pub async fn cancel(
        &self,
        caller: &Caller,
        id: &GuildShareId,
        expected_version: u64,
    ) -> Result<GuildShare, GuildShareError> {
        require(caller)?;
        let share = self.open(caller, id, expected_version).await?;
        if share.state != GuildShareState::Active {
            return Err(GuildShareError::StateConflict);
        }
        self.commit(&share, share.cancelled(layer2_core::now_rfc3339())?)
            .await
    }

    /// Shares the same Agent with the same workspace again under its id.
    pub async fn restore(
        &self,
        caller: &Caller,
        id: &GuildShareId,
        expected_version: u64,
    ) -> Result<GuildShare, GuildShareError> {
        require(caller)?;
        self.require_admission(&caller.subject).await?;
        let share = self.open(caller, id, expected_version).await?;
        if share.state != GuildShareState::Cancelled {
            return Err(GuildShareError::StateConflict);
        }
        self.check_grant_origin(&caller.subject, &share.current_agent_id)
            .await?;
        self.commit(&share, share.restored(layer2_core::now_rfc3339())?)
            .await
    }

    /// Declares that `successor` continues the shared Agent. The current
    /// Agent must still exist; a share whose Agent was deleted is closed.
    pub async fn replace_agent(
        &self,
        caller: &Caller,
        id: &GuildShareId,
        expected_version: u64,
        successor: &AgentId,
    ) -> Result<GuildShare, GuildShareError> {
        require(caller)?;
        self.require_admission(&caller.subject).await?;
        let share = self.open(caller, id, expected_version).await?;
        if share.state != GuildShareState::Active {
            return Err(GuildShareError::StateConflict);
        }
        let next = share.replaced(successor, layer2_core::now_rfc3339())?;
        // One unfinished handover at a time, so the Agent replaced last is
        // the only one that can still hold work begun before its replacement.
        if self.handover_pending(&share).await? {
            return Err(GuildShareError::HandoverPending);
        }
        self.require_own_agent(&caller.subject, successor).await?;
        let next = self.commit(&share, next).await?;
        // The successor may have been deleted since it was checked.
        self.settled(next).await
    }

    /// Unscoped read for workers. An error means the answer is unknown and
    /// the caller must not start the Agent.
    pub async fn resolve(
        &self,
        id: &GuildShareId,
    ) -> Result<Option<GuildShareResolution>, GuildShareError> {
        let Some(share) = self.store.get(id).await? else {
            return Ok(None);
        };
        let share = self.settled(share).await?;
        let handover_pending =
            share.state != GuildShareState::Closed && self.handover_pending(&share).await?;
        Ok(Some(GuildShareResolution {
            share,
            handover_pending,
        }))
    }

    /// What the Agent's own record says now, for what works on a share's
    /// behalf. An error means the answer is unknown.
    pub(super) async fn agent_facts(
        &self,
        id: &AgentId,
    ) -> Result<Option<AgentFacts>, GuildShareError> {
        self.agents.facts(id).await
    }

    async fn require_admission(&self, owner: &SubjectId) -> Result<(), GuildShareError> {
        if !self.admission {
            return Err(GuildShareError::Disabled);
        }
        if self
            .standing
            .erasing(owner)
            .await
            .map_err(|_| GuildShareError::Unavailable)?
        {
            return Err(GuildShareError::AccountDeletionInProgress);
        }
        Ok(())
    }

    pub(super) async fn check_grant_origin(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
    ) -> Result<(), GuildShareError> {
        use layer2_core::sandbox::agent_io::ApprovalOrigin;
        if let Some(ApprovalOrigin::AgentKey { id, sha256 }) = ApprovalOrigin::current() {
            let (Some(key), Some(hash)) = (id, sha256) else {
                return Err(GuildShareError::Forbidden);
            };
            if !self
                .agents
                .approval_key_allowed(owner, agent, &key, &hash)
                .await?
            {
                return Err(GuildShareError::Forbidden);
            }
        }
        Ok(())
    }

    // Open proof obligation — guild_agent_owned proves exact owner and present state; the typed retained AgentFacts projection and read error contract remain open.
    async fn require_own_agent(
        &self,
        owner: &SubjectId,
        agent: &AgentId,
    ) -> Result<(), GuildShareError> {
        self.agents
            .facts(agent)
            .await?
            .filter(|facts| {
                guild_agent_owned(
                    owner.as_str(),
                    facts.owner.as_str(),
                    facts.presence == AgentPresence::Present,
                )
            })
            .ok_or(GuildShareError::NotFound)?;
        self.check_grant_origin(owner, agent).await
    }

    async fn owned(
        &self,
        caller: &Caller,
        id: &GuildShareId,
    ) -> Result<GuildShare, GuildShareError> {
        self.store
            .get(id)
            .await?
            .filter(|share| share.owner == caller.subject)
            .ok_or(GuildShareError::NotFound)
    }

    // Open proof obligation — guild_share_change proves closed-before-stale; ordering against the owned read and terminal-state write remains open.
    async fn open(
        &self,
        caller: &Caller,
        id: &GuildShareId,
        expected_version: u64,
    ) -> Result<GuildShare, GuildShareError> {
        let share = self.owned(caller, id).await?;
        let share = self.settled(share).await?;
        match guild_share_change(
            share.state == GuildShareState::Closed,
            share.mapping_version,
            expected_version,
        ) {
            GuildShareChange::Closed => Err(GuildShareError::Closed),
            GuildShareChange::VersionConflict => Err(GuildShareError::VersionConflict),
            GuildShareChange::Proceed => Ok(share),
        }
    }

    async fn existing(
        &self,
        share: GuildShare,
        agent: &AgentId,
    ) -> Result<GuildShare, GuildShareError> {
        let share = self.settled(share).await?;
        if share.state == GuildShareState::Closed {
            return Err(GuildShareError::Closed);
        }
        if &share.current_agent_id != agent {
            return Err(GuildShareError::AgentSuperseded);
        }
        Ok(share)
    }

    async fn commit(
        &self,
        prior: &GuildShare,
        next: GuildShare,
    ) -> Result<GuildShare, GuildShareError> {
        next.validate()?;
        self.store.replace(prior.mapping_version, &next).await?;
        Ok(next)
    }

    /// Closes the share once its current Agent is known to be gone. Closing
    /// cannot be undone, so only a successful read may cause it.
    async fn settled(&self, mut share: GuildShare) -> Result<GuildShare, GuildShareError> {
        for _ in 0..CLOSE_ATTEMPTS {
            if share.state == GuildShareState::Closed || !self.agent_gone(&share).await? {
                return Ok(share);
            }
            let closed = share.closed(layer2_core::now_rfc3339())?;
            match self.store.replace(share.mapping_version, &closed).await {
                Ok(()) => return Ok(closed),
                Err(GuildShareError::VersionConflict) => {
                    share = self
                        .store
                        .get(&share.share_id)
                        .await?
                        .ok_or(GuildShareError::NotFound)?;
                }
                Err(error) => return Err(error),
            }
        }
        Err(GuildShareError::VersionConflict)
    }

    // Open proof obligation — guild_agent_owned proves exact live owner; absent observation and closure-write sequencing remain open.
    async fn agent_gone(&self, share: &GuildShare) -> Result<bool, GuildShareError> {
        Ok(self
            .agents
            .facts(&share.current_agent_id)
            .await?
            .is_none_or(|facts| {
                !guild_agent_owned(
                    share.owner.as_str(),
                    facts.owner.as_str(),
                    facts.presence == AgentPresence::Present,
                )
            }))
    }

    async fn handover_pending(&self, share: &GuildShare) -> Result<bool, GuildShareError> {
        let Some(previous) = share.previous_agent_id() else {
            return Ok(false);
        };
        Ok(self
            .agents
            .facts(previous)
            .await?
            .is_some_and(|facts| facts.holds_handover()))
    }
}

fn require(caller: &Caller) -> Result<(), GuildShareError> {
    caller
        .require(Capability::UseOwnSandboxes)
        .map_err(|_| GuildShareError::Forbidden)
}
