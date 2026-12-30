use super::*;
use layer2_core::{
    account_deletion::{AccountDeletionError, AccountStanding, AvailableAccounts},
    authz::{Authorization, Capability},
    AgentId, Caller, SubjectId,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

pub(super) const OWNER: &str = "owner-a";
pub(super) const OTHER: &str = "owner-b";
pub(super) const WORKSPACE: &str = "gws_alpha";

pub(super) fn caller(subject: &str) -> Caller {
    Caller::new(
        SubjectId::new(subject),
        Authorization::new([Capability::UseOwnSandboxes]),
    )
}

pub(super) fn agent(id: &str) -> AgentId {
    AgentId(id.into())
}

#[derive(Default)]
pub(super) struct Agents {
    rows: Mutex<BTreeMap<String, AgentFacts>>,
    unreadable: Mutex<BTreeSet<String>>,
    deleted_after: Mutex<BTreeMap<String, usize>>,
}

impl Agents {
    pub(super) fn set(&self, id: &str, owner: &str, presence: AgentPresence, turn_open: bool) {
        self.rows.lock().unwrap().insert(
            id.into(),
            AgentFacts {
                owner: SubjectId::new(owner),
                presence,
                turn_open,
                turn_running: false,
                awaiting_approval: None,
            },
        );
    }
    pub(super) fn live(&self, id: &str, owner: &str) {
        self.set(id, owner, AgentPresence::Present, false);
    }
    pub(super) fn busy(&self, id: &str, owner: &str) {
        self.set(id, owner, AgentPresence::Present, true);
    }
    pub(super) fn deleting(&self, id: &str, owner: &str) {
        self.set(id, owner, AgentPresence::Deleting, false);
    }
    pub(super) fn deleted(&self, id: &str, owner: &str) {
        self.set(id, owner, AgentPresence::Deleted, false);
    }
    pub(super) fn erase(&self, id: &str) {
        self.rows.lock().unwrap().remove(id);
    }
    pub(super) fn unreadable(&self, id: &str, unreadable: bool) {
        let mut ids = self.unreadable.lock().unwrap();
        if unreadable {
            ids.insert(id.into());
        } else {
            ids.remove(id);
        }
    }
    /// The Agent reads as deleted once it has been read `reads` more times.
    pub(super) fn delete_after(&self, id: &str, reads: usize) {
        self.deleted_after.lock().unwrap().insert(id.into(), reads);
    }
}

#[async_trait::async_trait]
impl GuildShareAgents for Agents {
    async fn facts(&self, id: &AgentId) -> Result<Option<AgentFacts>, GuildShareError> {
        if self.unreadable.lock().unwrap().contains(id.as_str()) {
            return Err(GuildShareError::Unavailable);
        }
        let mut facts = self.rows.lock().unwrap().get(id.as_str()).cloned();
        if let Some(remaining) = self.deleted_after.lock().unwrap().get_mut(id.as_str()) {
            if *remaining == 0 {
                if let Some(facts) = facts.as_mut() {
                    facts.presence = AgentPresence::Deleted;
                }
            } else {
                *remaining -= 1;
            }
        }
        Ok(facts)
    }
}

pub(super) struct Erasing;
#[async_trait::async_trait]
impl AccountStanding for Erasing {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        Ok(true)
    }
}

/// Yields before each write so that concurrent callers interleave between
/// their read and their write.
pub(super) struct Interleaved(pub(super) Arc<InMemoryGuildShareStore>);

#[async_trait::async_trait]
impl GuildShareStore for Interleaved {
    async fn insert(&self, share: &GuildShare) -> Result<(), GuildShareError> {
        tokio::task::yield_now().await;
        self.0.insert(share).await
    }
    async fn get(&self, id: &GuildShareId) -> Result<Option<GuildShare>, GuildShareError> {
        self.0.get(id).await
    }
    async fn for_agent(
        &self,
        owner: &SubjectId,
        guild_workspace_id: &str,
        agent: &AgentId,
    ) -> Result<Option<GuildShare>, GuildShareError> {
        self.0.for_agent(owner, guild_workspace_id, agent).await
    }
    async fn list(
        &self,
        owner: &SubjectId,
        after: Option<&GuildShareId>,
        limit: usize,
    ) -> Result<Vec<GuildShare>, GuildShareError> {
        self.0.list(owner, after, limit).await
    }
    async fn replace(
        &self,
        expected_version: u64,
        share: &GuildShare,
    ) -> Result<(), GuildShareError> {
        tokio::task::yield_now().await;
        self.0.replace(expected_version, share).await
    }
}

pub(super) struct World {
    pub(super) service: GuildShareService,
    pub(super) store: Arc<InMemoryGuildShareStore>,
    pub(super) agents: Arc<Agents>,
}

impl World {
    pub(super) fn new() -> Self {
        Self::build(Arc::new(AvailableAccounts), true)
    }

    pub(super) fn build(standing: Arc<dyn AccountStanding>, admission: bool) -> Self {
        let store = Arc::new(InMemoryGuildShareStore::default());
        let agents = Arc::new(Agents::default());
        Self {
            service: GuildShareService::new(
                Arc::new(Interleaved(store.clone())),
                agents.clone(),
                standing,
                admission,
            ),
            store,
            agents,
        }
    }

    /// A service over the same records and Agents with other admission.
    pub(super) fn service(
        &self,
        standing: Arc<dyn AccountStanding>,
        admission: bool,
    ) -> GuildShareService {
        GuildShareService::new(
            Arc::new(Interleaved(self.store.clone())),
            self.agents.clone(),
            standing,
            admission,
        )
    }

    /// An active share of a live Agent owned by `OWNER`.
    pub(super) async fn shared(&self, agent_id: &str) -> GuildShare {
        self.agents.live(agent_id, OWNER);
        let (share, created) = self
            .service
            .create(&caller(OWNER), &agent(agent_id), WORKSPACE)
            .await
            .unwrap();
        assert!(created);
        share
    }

    pub(super) async fn stored(&self, id: &GuildShareId) -> GuildShare {
        self.store.get(id).await.unwrap().unwrap()
    }
}
