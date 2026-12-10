use super::{conflict, corrupt};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::agents::read_agent;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::workspaces::read_workspace;
use layer2_core::sandbox::store::checkpoint_capture::profile_agents_pending;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::doc;

impl MongoSandboxStore {
    pub(super) async fn verify_pause_profile_roster(
        &self,
        scope: &mut TransactionScope<'_>,
        expected: &Sandbox,
    ) -> Result<(), ApplyError> {
        const PAGE_SIZE: u32 = 32;
        let mut workspaces_filter = doc! {"sandbox_id": expected.id.as_str(), "status": "ready"};
        loop {
            let rows = scope
                .find_page(
                    &self.workspaces,
                    workspaces_filter.clone(),
                    doc! {"_id": 1},
                    PAGE_SIZE,
                )
                .await
                .map_err(ApplyError::Driver)?;
            for row in &rows {
                let workspace = read_workspace(row).map_err(ApplyError::Domain)?;
                if workspace.sandbox_id != expected.id || workspace.owner != expected.owner {
                    return Err(corrupt(
                        "Pause Workspace lineage differs from the parent".into(),
                    ));
                }
                let mut agents = Vec::new();
                let mut agents_filter = doc! {
                    "sandbox_id": expected.id.as_str(),
                    "workspace_id": workspace.id.as_str(),
                    "owner": expected.owner.as_str(),
                    "creation_key": {"$regex": "^(workspace-profile|trigger-profile):"},
                };
                // Terminal Agents can still satisfy a pinned slot.
                while profile_agents_pending(&workspace, &agents) {
                    let candidates = scope
                        .find_page(
                            &self.agents,
                            agents_filter.clone(),
                            doc! {"_id": 1},
                            PAGE_SIZE,
                        )
                        .await
                        .map_err(ApplyError::Driver)?;
                    for candidate in &candidates {
                        agents.push(read_agent(candidate).map_err(ApplyError::Domain)?);
                    }
                    if candidates.len() < PAGE_SIZE as usize {
                        if profile_agents_pending(&workspace, &agents) {
                            return Err(conflict());
                        }
                        break;
                    }
                    let last = &agents[agents.len() - 1];
                    agents_filter.insert("_id", doc! {"$gt": last.id.as_str()});
                }
            }
            if rows.len() < PAGE_SIZE as usize {
                return Ok(());
            }
            let last = rows[rows.len() - 1]
                .get_str("_id")
                .map_err(|error| corrupt(error.to_string()))?;
            workspaces_filter.insert("_id", doc! {"$gt": last});
        }
    }
}
