//! Public windows share one snapshot with their integrity proof.
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_storage::scan_telemetry::ScanCaller;
use crate::{
    agent_log_codec::read_entry,
    agent_log_segments::{
        read_observation::{ReadObservation, ReadPort},
        TransactionLogError,
    },
    agent_log_storage::activation_telemetry::{record, Event},
    agent_log_store::verify_command_at,
};
use cma_kit_mongo::signed;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_io::CommandOutputBinding,
        store::{SandboxStoreError, MAX_PAGE_SIZE},
        Agent, AgentLogEntry,
    },
};
use mongodb::{
    bson::{deserialize_from_slice, doc, Document, RawDocumentBuf},
    options::{FindOptions, ReadConcern},
    ClientSession,
};

pub mod integrity;
#[doc(hidden)]
pub mod rules;
mod segmented;

use integrity::{LogReadIntegrity, PreparedIntegrity, ReadHead};
pub use rules::Window;
use rules::{
    answer_range_end, charge_row, command_in_prefix, keeps_row, next_row, permits_window,
    window_bounds, window_complete, window_source, WindowSource,
};

// formal: core — Read a window with the shared prepared proof. | agent_log_reads::rules::permits_window
pub async fn read_window<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    window: Window,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    read_with_integrity(store, agent_id, window, &PreparedIntegrity).await
}

// formal: core — Read the captured Agent's complete prefix. | agent_log_reads::rules::permits_window
pub async fn read_prefix_with_tail<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    read_with_integrity(
        store,
        &agent.id,
        Window::Prefix {
            through: agent.conversation.last_seq,
        },
        &integrity::CapturedIntegrity(agent),
    )
    .await
}

// formal: core — Refuse a foreign or later command before the snapshot is opened. | MongoDB driver and the command evidence of this log | Verify the command at the captured head before the prefix is read. | agent_log_reads::rules::command_in_prefix
pub async fn read_bound_prefix<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    binding: &CommandOutputBinding,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let through = agent.conversation.last_seq;
    if !command_in_prefix(
        agent.id.as_str(),
        binding.agent_id.as_str(),
        binding.turn_sequence,
        through,
    ) {
        return Err(SandboxStoreError::CommandOutputMismatch);
    }
    let mut session = snapshot_session(store).await?;
    let head = integrity::CapturedIntegrity(agent)
        .read_head(&store, &agent.id, &mut session)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    verify_command_at(store, binding, &head, &mut session).await?;
    read_captured_window(
        store,
        &agent.id,
        Window::Prefix { through },
        &head,
        &mut session,
    )
    .await
}

// formal: core — Refuse an invalid request before the snapshot is opened. | MongoDB driver | An absent Agent has an empty log, so its bounds are still checked. | agent_log_reads::rules::permits_window
pub async fn read_with_integrity<
    'a,
    A: Sync,
    P: ReadPort,
    I: LogReadIntegrity<AgentLogs<'a, A, P>>,
>(
    store: AgentLogs<'a, A, P>,
    agent_id: &AgentId,
    window: Window,
    integrity: &I,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    if !permits_window(window, MAX_PAGE_SIZE) {
        return Err(SandboxStoreError::InvalidPage);
    }
    let mut session = snapshot_session(store).await?;
    let Some(head) = integrity.read_head(&store, agent_id, &mut session).await? else {
        bounds(window, 0)?;
        return Ok(Vec::new());
    };
    read_captured_window(store, agent_id, window, &head, &mut session).await
}

// formal: core — Refuse rows beyond the captured head. | Layer 2 store error | Report a sequence conflict. | agent_log_reads::rules::window_bounds
fn bounds(window: Window, head: u64) -> Result<(u64, u64), SandboxStoreError> {
    window_bounds(window, head).ok_or(SandboxStoreError::SequenceConflict)
}

// formal: core — Read the window from the source that the captured head proves. | MongoDB driver | Return only a complete window, and scan an unproved log from its start. | agent_log_reads::rules::window_source
async fn read_captured_window<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    window: Window,
    head: &ReadHead,
    session: &mut ClientSession,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let entries = match window_source(head.segmented.as_ref(), head.prefix_proved) {
        WindowSource::Segmented(segmented) => {
            let (after, through) = bounds(window, head.last_seq)?;
            segmented::read_compatibility_window(store, head, segmented, after, through, session)
                .await?
        }
        WindowSource::Proved => {
            let (after, through) = bounds(window, head.last_seq)?;
            let entries = read_bounded(
                store,
                agent_id,
                after,
                through,
                head,
                session,
                usize::MAX,
                true,
            )
            .await?
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
            if !matches!(window, Window::Prefix { .. }) {
                record(Event::WindowScanAvoided);
            }
            entries
        }
        WindowSource::Unproved => {
            if store.bounded_log_enabled(agent_id) {
                record(Event::Fallback);
            }
            scan_window(store, agent_id, window, head, session).await?
        }
    };
    let (after, through) = bounds(window, head.last_seq)?;
    if !window_complete(entries.len() as u64, after, through) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(entries)
}

// formal: core — Keep only the requested rows of a complete scan. | Creation lineage of the captured head | Check the lineage of every row, also outside the window. | agent_log_reads::rules::keeps_row
fn retain_row(
    head: &ReadHead,
    window: Window,
    entries: &mut Vec<AgentLogEntry>,
    entry: AgentLogEntry,
) -> Result<(), SandboxStoreError> {
    head.validate_lineage(&entry)?;
    if keeps_row(window, entry.seq, entries.len() as u64) {
        entries.push(entry);
    }
    Ok(())
}

// formal: blocked — Pass every row of the complete scan to the window. | MongoDB driver | No choice here. Decided by agent_log_reads::rules::keeps_row. | agent_log_window::a_scanned_window_checks_every_row_and_keeps_its_own
async fn scan_window<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    window: Window,
    head: &ReadHead,
    session: &mut ClientSession,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let mut entries = Vec::new();
    let visit = |entry: AgentLogEntry| retain_row(head, window, &mut entries, entry);
    let log = (agent_id, head.last_seq);
    let scan = store.scan(
        ScanCaller::PublicWindowPrefix,
        log,
        session,
        (true, false),
        visit,
    );
    Box::pin(scan).await.map_err(transaction_error)?;
    Ok(entries)
}

// formal: core — Admit one complete answer page before the snapshot is opened. | MongoDB driver | A log that became segmented is refused after its head is read. | agent_log_reads::rules::answer_range_end
pub async fn read_answer_range<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    after: u64,
    limit: u16,
    byte_budget: usize,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    let through = answer_range_end(after, limit, MAX_PAGE_SIZE, agent.conversation.last_seq)
        .ok_or(SandboxStoreError::InvalidPage)?;
    let mut session = snapshot_session(store).await?;
    let head = integrity::CapturedIntegrity(agent)
        .read_head(&store, &agent.id, &mut session)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    if head.segmented.is_some() {
        return Err(SandboxStoreError::CaptureAdvanced);
    }
    // Use the same indexed interval and identity checks as point reads. A
    // complete legacy scan on every page would make the cost depend on history
    // outside the answer being proved.
    read_bounded(
        store,
        &agent.id,
        after,
        through,
        &head,
        &mut session,
        byte_budget,
        true,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
// formal: core — Read every row of one interval in order. | BSON and MongoDB driver | Read the original range in sequence order on the snapshot, and charge the raw row after its identity is checked. | agent_log_reads::rules::next_row
pub async fn read_bounded<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    after: u64,
    through: u64,
    head: &ReadHead,
    session: &mut ClientSession,
    byte_budget: usize,
    standalone_snapshot: bool,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    let count = through - after;
    if count == 0 {
        return Ok(Some(Vec::new()));
    }
    let mut read = P::find(store.agent_log.name());
    let mut cursor = store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .find(doc! {
            "agent_id": agent_id.as_str(),
            "seq": {
                "$gt": signed(after, "window start").map_err(SandboxStoreError::Corrupt)?,
                "$lte": signed(through, "window end").map_err(SandboxStoreError::Corrupt)?,
            },
        })
        .with_options(
            FindOptions::builder()
                .read_concern(standalone_snapshot.then(ReadConcern::snapshot))
                .build(),
        )
        .sort(doc! { "seq": 1 })
        .limit(signed(count, "window count").map_err(SandboxStoreError::Corrupt)?)
        .batch_size(u32::try_from(count).map_err(|_| SandboxStoreError::SequenceConflict)?)
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut entries = Vec::new();
    let mut bytes = 0_usize;
    while let Some(raw) = read
        .next_in_session(&mut cursor, session)
        .await
        .map_err(unavailable)?
    {
        // An undecodable row was a driver error for this reader, never a corrupt log.
        let document: Document =
            deserialize_from_slice(raw.as_bytes()).map_err(|error| unavailable(error.into()))?;
        let entry = read_entry(&document)?;
        head.validate_lineage(&entry)?;
        if !next_row(
            agent_id.as_str(),
            entry.agent_id.as_str(),
            entry.seq,
            after,
            entries.len() as u64,
        ) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let Some(charged) = charge_row(bytes, raw.as_bytes().len(), byte_budget) else {
            read.complete();
            return Ok(None);
        };
        bytes = charged;
        entries.push(entry);
    }
    if !window_complete(entries.len() as u64, after, through) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    read.complete();
    Ok(Some(entries))
}

// formal: no decision — Open a snapshot session on the application's client.
pub async fn snapshot_session<A, P>(
    store: AgentLogs<'_, A, P>,
) -> Result<ClientSession, SandboxStoreError> {
    store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)
}

// formal: no decision — Report a driver error as unavailable.
pub(crate) fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[doc(hidden)]
// formal: blocked — Keep a domain refusal and report a driver error as unavailable. | MongoDB driver error | The driver's text is kept. | agent_log_segment_readback::a_transaction_error_keeps_its_domain_refusal
pub fn transaction_error(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => unavailable(error),
    }
}
