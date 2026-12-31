use super::{conflict, corrupt};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::agents::read_agent;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::workspaces::read_workspace;
use cma_core_store::sandbox_transactions::pause_roster::{
    revive_agent_slot_available, roster_step, roster_workspace_matches, RosterStep,
};
use layer2_core::sandbox::store::checkpoint_capture::profile_agents_pending;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::doc;

impl MongoSandboxStore {
    // formal: core — Keep the proved Workspace lineage and profile-page decisions on the original scoped reads. | sandbox_transactions::pause_roster::roster_step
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
                if !roster_workspace_matches(
                    (workspace.sandbox_id.as_str(), workspace.owner.as_str()),
                    expected.id.as_str(),
                    expected.owner.as_str(),
                ) {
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
                let mut pending = profile_agents_pending(&workspace, &agents);
                while pending {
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
                    pending = profile_agents_pending(&workspace, &agents);
                    match roster_step(pending, candidates.len(), PAGE_SIZE) {
                        RosterStep::Complete => break,
                        RosterStep::Conflict => return Err(conflict()),
                        RosterStep::ReadNext => {}
                    }
                    let last = &agents[agents.len() - 1];
                    agents_filter.insert("_id", doc! {"$gt": last.id.as_str()});
                }
            }
            if revive_agent_slot_available(rows.len(), PAGE_SIZE) {
                return Ok(());
            }
            let last = rows[rows.len() - 1]
                .get_str("_id")
                .map_err(|error| corrupt(error.to_string()))?;
            workspaces_filter.insert("_id", doc! {"$gt": last});
        }
    }
}
