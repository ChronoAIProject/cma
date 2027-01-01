//! Read the next page under the original connection sweep placement.

use std::future::Future;

use layer2_core::{
    agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope},
    sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError},
    AgentId,
};

use crate::agent_worker::connection_page_rules::{connection_page_valid, ConnectionPageRow};
use crate::worker::authority_rules::lifecycle_roster_fits;

/// A scoped Store page with all of its original rows and continuation checked.
pub struct AdmittedConnectionPage(DuePage<AgentConnectionRecoveryCandidate, AgentId>);

impl AdmittedConnectionPage {
    // formal: no decision — Borrow the original admitted rows in Store order.
    pub fn candidates(&self) -> &[ScopedCandidate<AgentConnectionRecoveryCandidate>] {
        &self.0.candidates
    }

    // formal: no decision — Read the admitted continuation without consuming it.
    pub fn next(&self) -> Option<&ScopedCursor<AgentId>> {
        self.0.next.as_ref()
    }

    // formal: no decision — Forward the unchanged checked page to the visit driver.
    pub(super) fn into_page(self) -> DuePage<AgentConnectionRecoveryCandidate, AgentId> {
        self.0
    }
}

// formal: blocked — Read the original scoped Store page, preserving its first error before its routing and continuation checks. | scoped Store read | connection_page_valid, lifecycle_roster_fits | retained_connection::connection_page_qualifies_the_actual_store_rows
pub async fn read_connection_page<Read>(
    scope: &WorkScope<'_>,
    previous: Option<&str>,
    limit: u16,
    read: impl FnOnce(Option<ScopedCursor<AgentId>>, u16) -> Read,
) -> Result<AdmittedConnectionPage, SandboxStoreError>
where
    Read: Future<
        Output = Result<DuePage<AgentConnectionRecoveryCandidate, AgentId>, SandboxStoreError>,
    >,
{
    let after = previous.map(|id| ScopedCursor {
        placement_revision: scope.placement_revision,
        after: AgentId(id.to_owned()),
    });
    let page = read(after, limit).await?;
    qualify_connection_page(page, scope, previous, limit).map(AdmittedConnectionPage)
}

// formal: core — Bind the same WorkScope, every original Store row and the typed continuation to their proved admission. | agent_worker::connection_page_rules::connection_page_valid
fn qualify_connection_page(
    page: DuePage<AgentConnectionRecoveryCandidate, AgentId>,
    scope: &WorkScope<'_>,
    previous: Option<&str>,
    limit: u16,
) -> Result<DuePage<AgentConnectionRecoveryCandidate, AgentId>, SandboxStoreError> {
    let invalid = SandboxStoreError::InvalidTransaction("Invalid scoped Agent connection page");
    if !lifecycle_roster_fits(page.candidates.len(), usize::from(limit)) {
        return Err(invalid);
    }
    let placed: Vec<_> = page
        .candidates
        .iter()
        .map(|candidate| ConnectionPageRow {
            scoped: scope.accepts(candidate),
            observed_sandbox: candidate.id.sandbox_id.as_str(),
            routed_sandbox: candidate.sandbox_id.as_str(),
        })
        .collect();
    if !connection_page_valid(
        &placed,
        limit,
        scope.placement_revision,
        previous.map(str::as_bytes),
        page.next
            .as_ref()
            .map(|cursor| (cursor.placement_revision, cursor.after.as_str().as_bytes())),
    ) {
        return Err(invalid);
    }
    Ok(page)
}

/// Apply the exact Store disposition to the original visit.
// formal: blocked — Project the Store variant and record corrupt evidence at the original visit. | SandboxStoreError and diagnostics | connection_visit_progress | retained_connection::connection_visit_settlement_preserves_the_original_store_error
pub fn settle_connection_visit(
    agent: &AgentId,
    promoted: bool,
    resumable: bool,
    result: Result<(), SandboxStoreError>,
) -> Result<
    crate::agent_worker::connection_visit_rules::ConnectionVisitProgress<'_>,
    SandboxStoreError,
> {
    use crate::agent_worker::connection_visit_rules::{
        connection_visit_progress, ConnectionVisitObservation,
    };
    let observation = match result {
        Ok(()) => ConnectionVisitObservation::Completed,
        Err(SandboxStoreError::Corrupt(_)) => ConnectionVisitObservation::Corrupt,
        Err(error) => ConnectionVisitObservation::Refused(error),
    };
    let progress = connection_visit_progress(observation, agent.as_str(), promoted, resumable)?;
    if progress.warn {
        tracing::warn!(agent_id = %agent, "Stored Agent attachment evidence is corrupt");
    }
    Ok(progress)
}
