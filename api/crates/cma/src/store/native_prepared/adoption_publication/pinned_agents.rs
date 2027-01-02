//! Resolve and admit the Agents a cold Workspace pins, with its publication.
use crate::sandbox::worker::native_create::PinnedAgents;
use crate::store::sandbox_mongo::{MongoSandboxStore, AGENT_PROFILE_REVISIONS};
use cma_operation_runner::fenced_timeout::provision_store_rules::{
    cold_roster_publication, ColdRosterAction, ColdRosterObservation,
};
use layer2_core::profiles::{AgentProfileRevision, WorkspaceProfileSnapshot};
use layer2_core::sandbox::store::AgentAdmission;
use layer2_core::sandbox::{SandboxStoreError, Workspace};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;

impl MongoSandboxStore {
    /// Read each pinned revision exactly. A missing or undecodable pin is
    /// corrupt configuration, never an empty roster; only a driver failure is
    /// reported as unavailable.
    pub(crate) async fn read_pinned_agent_revisions(
        &self,
        profile: &WorkspaceProfileSnapshot,
    ) -> Result<Vec<AgentProfileRevision>, SandboxStoreError> {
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
            let revision = row
                .as_ref()
                .ok_or_else(|| unresolved(reference.id.as_str(), "missing"))
                .and_then(|row| {
                    crate::store::agent_profiles::read_revision(row)
                        .map_err(|_| unresolved(reference.id.as_str(), "undecodable"))
                })?;
            resolved.push(revision);
        }
        Ok(resolved)
    }
}

fn unresolved(profile_id: &str, reason: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(format!(
        "pinned Agent Profile {profile_id} revision is {reason}"
    ))
}

/// One admission per pinned slot, keyed by the slot's stable creation key.
/// A Workspace that declares pins publishes only with its complete roster.
pub(super) fn admissions(
    pinned: Option<&PinnedAgents>,
    workspace: &Workspace,
    at: &str,
) -> Result<Vec<AgentAdmission>, SandboxStoreError> {
    let declared = workspace.profile.content.agent_profiles.len();
    let incomplete =
        || SandboxStoreError::InvalidTransaction("Create Workspace roster is unresolved");
    let pinned = match cold_roster_publication(declared, ColdRosterObservation::Revisions(pinned)) {
        ColdRosterAction::Build(pinned) => pinned,
        ColdRosterAction::Publish(admissions) => return Ok(admissions),
        ColdRosterAction::Refuse => return Err(incomplete()),
        ColdRosterAction::UseSlot(_) => unreachable!("no roster slot has been selected"),
    };
    let admissions = pinned
        .revisions
        .iter()
        .enumerate()
        .map(|(index, revision)| {
            let plan = cold_roster_publication::<&PinnedAgents, AgentAdmission>(
                declared,
                ColdRosterObservation::Slot(index),
            );
            let ColdRosterAction::UseSlot(index) = plan else {
                return Err(incomplete());
            };
            AgentAdmission::workspace_profile_slot(
                workspace,
                index,
                revision,
                pinned.capabilities.clone(),
                at.to_owned(),
            )
            .map_err(|_| incomplete())
        })
        .collect::<Result<Vec<_>, _>>()?;
    match cold_roster_publication::<&PinnedAgents, _>(
        declared,
        ColdRosterObservation::Admissions(admissions),
    ) {
        ColdRosterAction::Publish(admissions) => Ok(admissions),
        _ => Err(incomplete()),
    }
}
