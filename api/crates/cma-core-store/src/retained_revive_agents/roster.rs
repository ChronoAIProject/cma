use layer2_core::{
    sandbox::{
        store::{checkpoint_capture::profile_agents_pending, SandboxStoreError},
        Agent, Workspace,
    },
    SandboxId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};

use super::{
    rules::{revive_agent_slot_available, roster_workspace_matches},
    RetainedAgentReadScope, RetainedReviveAgentReadError,
};

// formal: blocked — Page the ready Workspaces and their profile Agents in the original read order. | BSON, MongoDB and caller decoders | Decided by retained_revive_agents::rules::roster_workspace_matches and retained_revive_agents::rules::revive_agent_slot_available. | retained_revive_agents::a_pause_roster_refuses_a_foreign_or_unfinished_workspace
pub async fn verify_pause_profile_roster(
    scope: &mut impl RetainedAgentReadScope,
    workspace_collection: &Collection<Document>,
    agent_collection: &Collection<Document>,
    sandbox_id: &SandboxId,
    owner: &SubjectId,
    read_workspace: impl Fn(&Document) -> Result<Workspace, SandboxStoreError>,
    read_agent: impl Fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<(), RetainedReviveAgentReadError> {
    use RetainedReviveAgentReadError::{Domain, Driver};

    const PAGE_SIZE: u32 = 32;
    let mut workspaces_filter = doc! {"sandbox_id": sandbox_id.as_str(), "status": "ready"};
    loop {
        let rows = scope
            .read_page(
                workspace_collection,
                workspaces_filter.clone(),
                doc! {"_id": 1},
                PAGE_SIZE,
            )
            .await
            .map_err(Driver)?;
        for row in &rows {
            let workspace = read_workspace(row).map_err(Domain)?;
            if !roster_workspace_matches(
                (workspace.sandbox_id.as_str(), workspace.owner.as_str()),
                sandbox_id.as_str(),
                owner.as_str(),
            ) {
                return Err(Domain(SandboxStoreError::Corrupt(
                    "Pause Workspace lineage differs from the parent".into(),
                )));
            }
            let mut agents = Vec::new();
            let mut agents_filter = doc! {
                "sandbox_id": sandbox_id.as_str(),
                "workspace_id": workspace.id.as_str(),
                "owner": owner.as_str(),
                "creation_key": {"$regex": "^(workspace-profile|trigger-profile):"},
            };
            // Terminal Agents can still satisfy a pinned slot.
            while profile_agents_pending(&workspace, &agents) {
                let candidates = scope
                    .read_page(
                        agent_collection,
                        agents_filter.clone(),
                        doc! {"_id": 1},
                        PAGE_SIZE,
                    )
                    .await
                    .map_err(Driver)?;
                for candidate in &candidates {
                    agents.push(read_agent(candidate).map_err(Domain)?);
                }
                if revive_agent_slot_available(candidates.len(), PAGE_SIZE) {
                    if profile_agents_pending(&workspace, &agents) {
                        return Err(Domain(SandboxStoreError::Conflict));
                    }
                    break;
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
            .map_err(|error| Domain(SandboxStoreError::Corrupt(error.to_string())))?;
        workspaces_filter.insert("_id", doc! {"$gt": last});
    }
}
