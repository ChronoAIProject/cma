//! Resolve and admit the Agents a cold Workspace pins, with its publication.
use crate::sandbox::worker::native_create::PinnedAgents;
use crate::store::sandbox_mongo::{MongoSandboxStore, AGENT_PROFILE_REVISIONS};
use layer2_core::profiles::{AgentProfileRevision, WorkspaceProfileSnapshot};
use layer2_core::sandbox::store::AgentAdmission;
use layer2_core::sandbox::{SandboxStoreError, Workspace};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;

impl MongoSandboxStore {
    /// Read each pinned revision exactly. An unresolvable pin leaves the whole
    /// roster to reconciliation, which reports the same refusal.
    pub(crate) async fn read_pinned_agent_revisions(
        &self,
        profile: &WorkspaceProfileSnapshot,
    ) -> Result<Option<Vec<AgentProfileRevision>>, SandboxStoreError> {
        let revisions = self
            .client
            .database(&self.agents.namespace().db)
            .collection::<Document>(AGENT_PROFILE_REVISIONS);
        let mut resolved = Vec::with_capacity(profile.content.agent_profiles.len());
        for reference in &profile.content.agent_profiles {
            let row = revisions
                .find_one(doc! {
                    "profile_id": reference.id.as_str(),
                    "revision": i64::from(reference.revision),
                })
                .read_concern(ReadConcern::majority())
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            let Some(revision) = row
                .as_ref()
                .and_then(|row| crate::store::agent_profiles::read_revision(row).ok())
            else {
                tracing::warn!(
                    profile_id = reference.id.as_str(),
                    revision = reference.revision,
                    "pinned Agent Profile revision is unavailable to Create"
                );
                return Ok(None);
            };
            resolved.push(revision);
        }
        Ok(Some(resolved))
    }
}

/// One admission per pinned slot, keyed by the slot's stable creation key.
pub(super) fn admissions(
    pinned: Option<&PinnedAgents>,
    workspace: &Workspace,
    at: &str,
) -> Vec<AgentAdmission> {
    let Some(pinned) = pinned else {
        return Vec::new();
    };
    let admissions = pinned
        .revisions
        .iter()
        .enumerate()
        .map(|(index, revision)| {
            let index = u16::try_from(index).map_err(|_| {
                layer2_core::profiles::store::ProfileStoreError::Corrupt(
                    "automatic agent index is invalid".into(),
                )
            })?;
            AgentAdmission::workspace_profile_slot(
                workspace,
                index,
                revision,
                pinned.capabilities.clone(),
                at.to_owned(),
            )
        })
        .collect::<Result<Vec<_>, _>>();
    match admissions {
        Ok(admissions) if admissions.len() == workspace.profile.content.agent_profiles.len() => {
            admissions
        }
        Ok(_) | Err(_) => {
            tracing::warn!(
                workspace_id = %workspace.id,
                "pinned Agent Profiles disagree with the published Workspace"
            );
            Vec::new()
        }
    }
}
