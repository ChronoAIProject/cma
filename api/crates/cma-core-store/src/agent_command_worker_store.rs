//! What the command worker asks of a store, and the page rule of its discovery.

use crate::agent_command_store::AgentCommandStore;
use async_trait::async_trait;
use layer2_core::{
    agent_ownership::ReconciliationOwner,
    ids::AgentCommandId,
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, CommandClaim, CommandClaimRequest, CommandFailureCode,
            CommandLane, CommandLedgerError, CommandReconcileHead,
        },
        store::{Page, PageRequest},
        Agent,
    },
    AgentId,
};

mod memory;
pub mod rules;
pub mod scan_rules;

use rules::{page_rows, row_is_next, PageRows};
use scan_rules::{listed_page, scan_cursor_goes_on};

#[async_trait]
pub trait AgentCommandWorkerStore: AgentCommandStore {
    /// Bounded, stable discovery of nonterminal ledger work. This is an internal
    /// scheduler hint, never permission to execute or a claim on the lane.
    async fn command_work_page(
        &self,
        page: &PageRequest,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError>;

    /// The store may return lease observations with this page. None keeps
    /// the separate owner read for adapters without a joined query.
    // formal: no decision — Return the page without lease observations. The worker then reads the owners itself.
    async fn command_work_page_with_owners(
        &self,
        page: &PageRequest,
    ) -> Result<(Page<AdmittedAgentCommand>, Option<Vec<ReconciliationOwner>>), CommandLedgerError>
    {
        Ok((self.command_work_page(page).await?, None))
    }

    /// Read-only, nontransactional hints for at most one discovery page (50
    /// Agents). Missing or unreadable rows are absent, never evidence of loss.
    async fn command_reconcile_heads(
        &self,
        agent_ids: &[AgentId],
    ) -> Result<Vec<CommandReconcileHead>, CommandLedgerError>;

    /// Refusal only: compare the observed revision and prove the command is
    /// still queued, unbound and without a live lease in the same atomic write.
    async fn reject_unclaimed_command(
        &self,
        id: &AgentCommandId,
        expected_revision: u64,
        code: CommandFailureCode,
        now: String,
    ) -> Result<(), CommandLedgerError>;

    /// Rebuild delivery and response state from the authoritative Agent and its
    /// complete log in one snapshot. Scheduling heads never replace this proof;
    /// every state transition still uses this path. No caller-supplied completion
    /// is accepted.
    async fn reconcile_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError>;

    /// An owner may recover a pending Stop after its exact turn ended. The
    /// snapshot is a hint only. The store must prove the terminal, command
    /// binding and expired writer in the same transaction as the retirement.
    // formal: no decision — Report that this store recovers no Stop. A store without this step leaves the Stop to its expiry.
    async fn recover_ended_interrupt(&self, _agent: &Agent) -> Result<bool, CommandLedgerError> {
        Ok(false)
    }

    /// A read-only hint for stores that claim an Interrupt in the dispatch
    /// transaction. The transaction must reselect the command and entire lane.
    // formal: no decision — Report that this store claims no Stop in its dispatch. The worker then claims it first.
    async fn interrupt_lane(
        &self,
        _agent: &AgentId,
    ) -> Result<Option<CommandLane>, CommandLedgerError> {
        Ok(None)
    }

    /// One command at a time owns this Agent's dispatch lane. A lease takeover
    /// may reclaim an unfenced command, never one already bound to execution.
    async fn claim_next_command(
        &self,
        request: CommandClaimRequest,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError>;

    /// Claim the authoritative next command only if its identity and revision
    /// still match the record whose readiness was checked. Compare inside the
    /// same transaction/lock as FIFO selection, before changing either record.
    /// A mismatch returns no claim; it must never skip earlier eligible work.
    async fn claim_observed_command(
        &self,
        request: CommandClaimRequest,
        command_id: &AgentCommandId,
        expected_revision: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError>;

    async fn renew_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
        expires_at: String,
    ) -> Result<(), CommandLedgerError>;

    async fn release_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
    ) -> Result<(), CommandLedgerError>;

    async fn reject_command(
        &self,
        claim: &CommandClaim,
        code: CommandFailureCode,
        now: String,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError>;
}

// formal: core — Make one page of open commands from the rows that a store read, in the order of their IDs. | In-memory rows | Refuse an invalid limit first, then too many rows, then the first row that is unreadable, has ended or is out of order. The cursor of a page that goes on is its last row. Also decided by agent_command_worker_store::rules::row_is_next. | agent_command_worker_store::rules::page_rows
pub fn finish_command_work_page(
    mut items: Vec<AdmittedAgentCommand>,
    page: &PageRequest,
) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
    PageRequest::new(page.limit, page.cursor.clone()).map_err(|_| CommandLedgerError::Invalid)?;
    let last = match page_rows(page.limit, items.len()) {
        PageRows::Complete => None,
        PageRows::EndsAt(last) => Some(last),
        PageRows::TooMany => return Err(CommandLedgerError::Corrupt),
    };
    let mut previous = page.cursor.as_deref();
    for item in &items {
        item.validate()?;
        let id = item.receipt.envelope.command_id.as_str();
        if !row_is_next(item.status.is_terminal(), previous, id) {
            return Err(CommandLedgerError::Corrupt);
        }
        previous = Some(id);
    }
    let next = last.map(|last| items[last].receipt.envelope.command_id.to_string());
    items.truncate(usize::from(page.limit));
    Ok(Page { items, next })
}

/// Check a page that a store made itself. A store may skip unreadable rows. Its
/// cursor is then the last row that it scanned and goes on without a command.
// formal: core — Accept a store's own page with its cursor. | In-memory rows | Check the rows as one page first and refuse a row more than was asked for. Then the cursor must go on from the requested one and cover the last row. Also decided by agent_command_worker_store::rules::page_rows, agent_command_worker_store::rules::row_is_next. | agent_command_worker_store::scan_rules::scan_cursor_goes_on
pub fn finish_command_work_scan(
    scanned: Page<AdmittedAgentCommand>,
    page: &PageRequest,
) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
    let checked = finish_command_work_page(scanned.items, page)?;
    let last = checked.items.last();
    let goes_on = scan_cursor_goes_on(
        page.cursor.as_deref(),
        last.map(|last| last.receipt.envelope.command_id.as_str()),
        scanned.next.as_deref(),
    );
    if checked.next.is_some() || !goes_on {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(Page {
        items: checked.items,
        next: scanned.next,
    })
}

/// Check a page of command IDs that another service listed.
// formal: core — Accept a list of command IDs with its cursor. | In-memory rows | Check the size and the cursor of the list first, then the order of its rows after the requested cursor. Also decided by agent_command_worker_store::rules::row_is_next. | agent_command_worker_store::scan_rules::listed_page
pub fn check_command_id_scan(
    page: &PageRequest,
    listed: &Page<AgentCommandId>,
) -> Result<(), CommandLedgerError> {
    let last = listed.items.last().map(|last| last.as_str());
    if !listed_page(page.limit, listed.items.len(), last, listed.next.as_deref()) {
        return Err(CommandLedgerError::Corrupt);
    }
    let mut previous = page.cursor.as_deref();
    for id in &listed.items {
        if !row_is_next(false, previous, id.as_str()) {
            return Err(CommandLedgerError::Corrupt);
        }
        previous = Some(id.as_str());
    }
    Ok(())
}
