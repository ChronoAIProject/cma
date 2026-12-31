//! Whole-publication semantic planning, independent of database transport.
use super::*;

fn publication_head(agent: &Agent) -> PublicationHead<'_> {
    PublicationHead {
        agent: agent.id.as_str(),
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        workspace: agent.workspace_id.as_str(),
        created_at: &agent.created_at,
        creation_key: &agent.creation_key,
        creation_fingerprint: &agent.creation_fingerprint,
        creation_worktree: agent.creation_worktree_id().as_str(),
        revision: agent.revision,
        sequence: agent.conversation.last_seq,
    }
}

impl AgentLogProjectionState {
    /// Plan one bounded publication against a certified source state. The store
    /// separately proves source/session identity, gate authority and original
    /// queued inputs. This method grants none of those capabilities.
    ///
    /// Validate the complete batch before returning any changes. An incomplete
    /// intermediate turn is allowed only when later rows in the same publication
    /// finish its required facts. The source state is never mutated on failure.
    pub fn plan_publication(
        &self,
        current: &Agent,
        next: &Agent,
        entries: &[AgentLogEntry],
    ) -> Result<(Self, Vec<AgentLogEvidenceChange>), String> {
        self.validate_aggregate(current)?;
        let mut stamps = [""; MAX_PUBLICATION_ROWS];
        for (stamp, entry) in stamps.iter_mut().zip(entries) {
            *stamp = entry.appended_at.as_str();
        }
        if !valid_publication_head(
            publication_head(current),
            publication_head(next),
            entries.len() as u64,
        ) || !valid_publication_stamps(&stamps[..entries.len()])
        {
            return Err("Agent publication differs from its original source or batch".into());
        }
        let mut planned = self.clone();
        let mut changes = Vec::new();
        for entry in entries {
            changes.extend(planned.observe(next, entry, Self::queued_owner(entry))?);
        }
        planned.validate_aggregate(next)?;
        Ok((planned, changes))
    }
}

#[cfg(test)]
#[path = "publication_tests.rs"]
mod tests;
