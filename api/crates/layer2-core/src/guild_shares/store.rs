use super::{GuildShare, GuildShareError};
use crate::{ids::GuildShareId, AgentId, SubjectId};

#[async_trait::async_trait]
pub trait GuildShareStore: Send + Sync {
    /// Within one owner and Guild workspace an Agent may appear in the lineage
    /// of one share only. A write that would break this fails with
    /// `AgentAlreadyShared` and changes nothing.
    async fn insert(&self, share: &GuildShare) -> Result<(), GuildShareError>;
    async fn get(&self, id: &GuildShareId) -> Result<Option<GuildShare>, GuildShareError>;
    /// The share whose lineage holds this Agent, whatever its state.
    async fn for_agent(
        &self,
        owner: &SubjectId,
        guild_workspace_id: &str,
        agent: &AgentId,
    ) -> Result<Option<GuildShare>, GuildShareError>;
    async fn list(
        &self,
        owner: &SubjectId,
        after: Option<&GuildShareId>,
        limit: usize,
    ) -> Result<Vec<GuildShare>, GuildShareError>;
    /// Replace the record only while it is still at `expected_version`.
    /// Otherwise fail with `VersionConflict` and change nothing.
    async fn replace(
        &self,
        expected_version: u64,
        share: &GuildShare,
    ) -> Result<(), GuildShareError>;
    /// Whether a record of `id` is stored that this version cannot read.
    /// Reading such a record fails every time, as reading from a store
    /// that is out of reach fails for a while: this tells the two apart.
    async fn unreadable(&self, id: &GuildShareId) -> Result<bool, GuildShareError> {
        let _ = id;
        Ok(false)
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::InMemoryGuildShareStore;

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;
    use std::{
        collections::{BTreeMap, BTreeSet},
        sync::Mutex,
    };

    #[derive(Default)]
    pub struct InMemoryGuildShareStore(
        Mutex<BTreeMap<String, GuildShare>>,
        /// Shares whose record reads as one this version cannot read.
        Mutex<BTreeSet<String>>,
    );

    impl InMemoryGuildShareStore {
        /// Removes the share, as erasing its owner's account does.
        pub fn erase(&self, id: &GuildShareId) {
            self.0.lock().unwrap().remove(id.as_str());
        }

        /// Makes the share's record one this version cannot read, or one
        /// it can read again.
        pub fn spoil(&self, id: &GuildShareId, spoiled: bool) {
            let mut unreadable = self.1.lock().unwrap();
            if spoiled {
                unreadable.insert(id.to_string());
            } else {
                unreadable.remove(id.as_str());
            }
        }

        fn spoiled(&self, id: &GuildShareId) -> Result<bool, GuildShareError> {
            let unreadable = self.1.lock().map_err(|_| GuildShareError::Unavailable)?;
            Ok(unreadable.contains(id.as_str()))
        }
    }

    fn overlaps(row: &GuildShare, share: &GuildShare) -> bool {
        row.share_id != share.share_id
            && row.owner == share.owner
            && row.guild_workspace_id == share.guild_workspace_id
            && row
                .agent_lineage
                .iter()
                .any(|agent| share.agent_lineage.contains(agent))
    }

    #[async_trait::async_trait]
    impl GuildShareStore for InMemoryGuildShareStore {
        async fn insert(&self, share: &GuildShare) -> Result<(), GuildShareError> {
            share.validate()?;
            let mut rows = self.0.lock().map_err(|_| GuildShareError::Unavailable)?;
            if rows.contains_key(share.share_id.as_str())
                || rows.values().any(|row| overlaps(row, share))
            {
                return Err(GuildShareError::AgentAlreadyShared);
            }
            rows.insert(share.share_id.to_string(), share.clone());
            Ok(())
        }

        async fn get(&self, id: &GuildShareId) -> Result<Option<GuildShare>, GuildShareError> {
            if self.spoiled(id)? {
                return Err(GuildShareError::Unavailable);
            }
            Ok(self
                .0
                .lock()
                .map_err(|_| GuildShareError::Unavailable)?
                .get(id.as_str())
                .cloned())
        }

        async fn for_agent(
            &self,
            owner: &SubjectId,
            guild_workspace_id: &str,
            agent: &AgentId,
        ) -> Result<Option<GuildShare>, GuildShareError> {
            Ok(self
                .0
                .lock()
                .map_err(|_| GuildShareError::Unavailable)?
                .values()
                .find(|row| {
                    &row.owner == owner
                        && row.guild_workspace_id == guild_workspace_id
                        && row.agent_lineage.contains(agent)
                })
                .cloned())
        }

        async fn list(
            &self,
            owner: &SubjectId,
            after: Option<&GuildShareId>,
            limit: usize,
        ) -> Result<Vec<GuildShare>, GuildShareError> {
            Ok(self
                .0
                .lock()
                .map_err(|_| GuildShareError::Unavailable)?
                .values()
                .filter(|row| {
                    &row.owner == owner
                        && after.is_none_or(|after| row.share_id.as_str() > after.as_str())
                })
                .take(limit)
                .cloned()
                .collect())
        }

        async fn replace(
            &self,
            expected_version: u64,
            share: &GuildShare,
        ) -> Result<(), GuildShareError> {
            share.validate()?;
            let mut rows = self.0.lock().map_err(|_| GuildShareError::Unavailable)?;
            let current = rows
                .get(share.share_id.as_str())
                .ok_or(GuildShareError::VersionConflict)?;
            if current.mapping_version != expected_version || current.owner != share.owner {
                return Err(GuildShareError::VersionConflict);
            }
            if rows.values().any(|row| overlaps(row, share)) {
                return Err(GuildShareError::AgentAlreadyShared);
            }
            rows.insert(share.share_id.to_string(), share.clone());
            Ok(())
        }

        async fn unreadable(&self, id: &GuildShareId) -> Result<bool, GuildShareError> {
            self.spoiled(id)
        }
    }
}
