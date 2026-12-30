//! Resolve exact Agent Profile revisions and assemble the cold Workspace roster.
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    Database,
};

use crate::rules::{pinned_agent_roster_step, PinnedAgentRosterStep};

use super::{
    index_plan::AGENT_PROFILE_REVISIONS, AgentProfileRef, AgentProfileRevision, ProfileStoreError,
};

#[derive(Debug, thiserror::Error)]
pub enum PinnedAgentReadError {
    #[error(transparent)]
    Driver(#[from] mongodb::error::Error),
    #[error("pinned Agent Profile {0} revision is missing")]
    Missing(String),
    #[error("pinned Agent Profile {0} revision is undecodable")]
    Undecodable(String),
}

/// Read each exact pin in declaration order through the existing majority read concern.
// formal: blocked — The MongoDB driver supplies the document and the active BSON decoder checks its coordinates and contents. | rules::profile_revision_row_matches
pub async fn read_pinned_agent_revisions(
    database: &Database,
    references: &[AgentProfileRef],
    read_revision: fn(&Document) -> Result<AgentProfileRevision, ProfileStoreError>,
) -> Result<Vec<AgentProfileRevision>, PinnedAgentReadError> {
    let revisions = database.collection::<Document>(AGENT_PROFILE_REVISIONS);
    let mut resolved = Vec::with_capacity(references.len());
    for reference in references {
        let row = revisions
            .find_one(doc! {
                "profile_id": reference.id.as_str(),
                "revision": i64::from(reference.revision),
            })
            .read_concern(ReadConcern::majority())
            .await?
            .ok_or_else(|| PinnedAgentReadError::Missing(reference.id.as_str().to_owned()))?;
        let revision = read_revision(&row)
            .map_err(|_| PinnedAgentReadError::Undecodable(reference.id.as_str().to_owned()))?;
        resolved.push(revision);
    }
    Ok(resolved)
}

/// Assemble the original slots in order and stop on the first refusal.
// formal: core — Advance by one only when the supplied admission constructor succeeds. | rules::pinned_agent_roster_step
pub fn admissions<T, C>(
    declared: usize,
    pinned: Option<(&[AgentProfileRevision], &C)>,
    mut build: impl FnMut(u16, &AgentProfileRevision, &C) -> Option<T>,
) -> Option<Vec<T>> {
    let resolved = pinned.map_or(0, |(revisions, _)| revisions.len());
    let mut admissions = Vec::new();
    loop {
        match pinned_agent_roster_step(admissions.len(), declared, resolved) {
            PinnedAgentRosterStep::Build(index) => {
                let (revisions, capabilities) = pinned?;
                let next = build(index, &revisions[usize::from(index)], capabilities)?;
                admissions.push(next);
            }
            PinnedAgentRosterStep::Complete => return Some(admissions),
            PinnedAgentRosterStep::Refuse => return None,
        }
    }
}
