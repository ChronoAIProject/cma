use super::*;
use crate::resource_access::{ResourceAccessError, ResourceAccessStoreError};

pub struct AgentInventoryItem {
    pub agent: Agent,
    pub sandbox_missing: bool,
}

impl AgentInventoryItem {
    pub fn page(page: Page<Agent>, missing: &std::collections::BTreeSet<AgentId>) -> Page<Self> {
        Page {
            items: page
                .items
                .into_iter()
                .map(|agent| Self {
                    sandbox_missing: missing.contains(&agent.id),
                    agent,
                })
                .collect(),
            next: page.next,
        }
    }
}

impl AgentReadService {
    pub async fn list_inventory(
        &self,
        caller: &Caller,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Page<AgentInventoryItem>, AgentReadError> {
        require(caller)?;
        let result = self
            .store
            .list_owned_agents(&caller.subject, query, page)
            .await
            .map_err(store_error)?;
        let missing = match self
            .validate_selected_page(caller, query, page, &result)
            .await
        {
            Ok(()) => Default::default(),
            Err(
                error @ AgentReadError::Access(ResourceAccessError::Store(
                    ResourceAccessStoreError::Corrupt,
                )),
            ) => {
                let Some(access) = &self.access else {
                    return Err(error);
                };
                // Release the same page only after a fresh, complete recheck.
                // A generic corruption error alone never grants access.
                access
                    .personal_agent_orphans(caller, query, page, &result)
                    .await
                    .map_err(authorized::access_error)?
                    .ok_or(error)?
            }
            Err(error) => return Err(error),
        };
        Ok(AgentInventoryItem::page(result, &missing))
    }
}
