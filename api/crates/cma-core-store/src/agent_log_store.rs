//! Visit, point and command reads of one captured Agent log.
use crate::{
    agent_log_codec::read_entry,
    agent_log_reads::{
        integrity::{LogReadIntegrity, PreparedIntegrity, ReadHead},
        rules::{
            keeps_row, next_row, permits_window, window_complete, window_source, Window,
            WindowSource,
        },
        snapshot_session, transaction_error, unavailable,
    },
    agent_log_segments::{
        log_store::AgentLogs,
        read_observation::{ReadObservation, ReadPort},
        reads::{certified::visit_range, LogRange},
    },
    agent_log_storage::{
        activation_telemetry::{record, Event},
        scan_telemetry::ScanCaller,
    },
};
use layer2_core::{
    ids::AgentId,
    sandbox::{
        agent_io::CommandOutputBinding,
        store::{SandboxStoreError, MAX_PAGE_SIZE},
        AgentLogEntry,
    },
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    options::ReadConcern,
    ClientSession,
};

#[doc(hidden)]
pub mod rules;
use rules::{command_row, position_in_log, visit_span, CommandRow};

type Result<T> = std::result::Result<T, SandboxStoreError>;
type Visitor<'a> = &'a mut (dyn FnMut(AgentLogEntry) -> Result<()> + Send);
/// The operation row and the turn row of one command.
type CommandPoints = (Option<AgentLogEntry>, Option<AgentLogEntry>);

/// The interval of one visit and the rows that its visitor has seen.
struct Visit<'a> {
    id: &'a AgentId,
    head: &'a ReadHead,
    start: u64,
    end: u64,
    seen: u64,
    visitor: Visitor<'a>,
}

impl Visit<'_> {
    // formal: core — Pass on only the next row of this Agent. | Creation lineage and the caller's visitor | Check the lineage first and count the row before the visitor sees it. | agent_log_reads::rules::next_row
    fn accept(&mut self, entry: AgentLogEntry) -> Result<()> {
        self.head.validate_lineage(&entry)?;
        if !next_row(
            self.id.as_str(),
            entry.agent_id.as_str(),
            entry.seq,
            self.start,
            self.seen,
        ) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        self.seen += 1;
        (self.visitor)(entry)
    }

    // formal: core — Pass on only the visited rows of a complete scan. | Creation lineage | Check the lineage of every row, also outside the visit. | agent_log_reads::rules::keeps_row
    fn retain(&mut self, entry: AgentLogEntry) -> Result<()> {
        self.head.validate_lineage(&entry)?;
        let window = Window::Range {
            after: self.start,
            through: self.end,
            limit: self.rows(),
        };
        if keeps_row(window, entry.seq, self.seen) {
            self.accept(entry)?;
        }
        Ok(())
    }

    // formal: no decision — Return the length of a visit. A page and its predecessor always fit.
    fn rows(&self) -> u16 {
        (self.end - self.start) as u16
    }
}

/// The owning writer module delegates its visitor ports here. No visitor is
/// called for rows outside the requested interval except its explicit predecessor.
/// Tail absence belongs to this same snapshot: prepared legacy proof rejects
/// rows beyond its head, fallback scans validate the complete prefix, and the
/// segmented range reader probes past its captured head before visiting rows.
/// The buffered-page port relies on those proofs instead of reopening `point`.
// formal: core — Refuse an invalid page before the snapshot is opened. | MongoDB driver | The captured head then bounds the visit by its own rule. | agent_log_reads::rules::permits_window
pub async fn visit_page<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
    after: u64,
    through: u64,
    limit: u16,
    predecessor: bool,
    visit: Visitor<'_>,
) -> Result<()> {
    let window = Window::Range {
        after,
        through,
        limit,
    };
    if !permits_window(window, MAX_PAGE_SIZE) {
        return Err(SandboxStoreError::InvalidPage);
    }
    let mut session = snapshot_session(store).await?;
    let head = PreparedIntegrity
        .read_head(&store, id, &mut session)
        .await?;
    let page = (after, through, limit, predecessor);
    visit_head(store, id, head.as_ref(), page, &mut session, visit).await
}

/// Visit one page of an already captured log.
#[doc(hidden)]
// formal: core — Refuse a page beyond the captured head before its rows are read. | MongoDB driver | The log of an absent Agent has no row to read. | agent_log_store::rules::visit_span
pub async fn visit_head<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
    head: Option<&ReadHead>,
    (after, through, limit, predecessor): (u64, u64, u16, bool),
    session: &mut ClientSession,
    visitor: Visitor<'_>,
) -> Result<()> {
    let last = head.map(|head| head.last_seq);
    let (start, end) = visit_span(after, through, limit, predecessor, last)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let Some(head) = head else {
        return Ok(());
    };
    let visit = Visit {
        id,
        head,
        start,
        end,
        seen: 0,
        visitor,
    };
    visit_complete(store, visit, session).await
}

// formal: core — Accept a visit only with every row of its interval. | MongoDB driver | The rows were already passed on, so the caller discards them with this refusal. | agent_log_reads::rules::window_complete
async fn visit_complete<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    mut visit: Visit<'_>,
    session: &mut ClientSession,
) -> Result<()> {
    visit_source(store, &mut visit, session).await?;
    if !window_complete(visit.seen, visit.start, visit.end) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(())
}

// formal: core — Read the visit from the source that the captured head proves. | MongoDB driver | Scan an unproved log from its start. | agent_log_reads::rules::window_source
async fn visit_source<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    visit: &mut Visit<'_>,
    session: &mut ClientSession,
) -> Result<()> {
    let head = visit.head;
    match window_source(head.segmented.as_ref(), head.prefix_proved) {
        WindowSource::Segmented(segmented) => {
            let range = LogRange {
                after: visit.start,
                through: visit.end,
                limit: visit.rows(),
            };
            visit_range(store, segmented, range, session, true, |entry| {
                visit.accept(entry)
            })
            .await
            .map_err(transaction_error)?;
        }
        WindowSource::Proved => {
            visit_rows(store, visit, session).await?;
            record(Event::WindowScanAvoided);
        }
        WindowSource::Unproved => {
            let id = visit.id;
            if store.bounded_log_enabled(id) {
                record(Event::Fallback);
            }
            let scan = store.scan(
                ScanCaller::PublicWindowPrefix,
                (id, head.last_seq),
                session,
                (true, false),
                |entry| visit.retain(entry),
            );
            Box::pin(scan).await.map_err(transaction_error)?;
        }
    }
    Ok(())
}

// formal: blocked — Pass every row of the proved interval to the visit in order. | MongoDB driver | No choice here. Decided by agent_log_reads::rules::next_row. An undecodable row is a corrupt log for this reader. | agent_log_store::a_proved_visit_reads_only_its_interval
async fn visit_rows<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    visit: &mut Visit<'_>,
    session: &mut ClientSession,
) -> Result<()> {
    let source = store.agent_log.clone_with_type::<RawDocumentBuf>();
    let mut read = P::find(source.name());
    let mut cursor = source
        .find(doc! {
            "agent_id": visit.id.as_str(),
            "seq": {"$gt": visit.start as i64, "$lte": visit.end as i64},
        })
        .sort(doc! {"seq": 1})
        .batch_size(64)
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    while let Some(raw) = read
        .next_in_session(&mut cursor, session)
        .await
        .map_err(unavailable)?
    {
        let row = Document::try_from(&raw)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        visit.accept(read_entry(&row)?)?;
    }
    read.complete();
    Ok(())
}

/// Point proof shares the format dispatch; absence past the captured head is
/// distinct from a missing row within it. Legacy keeps its existing point contract.
// formal: core — Refuse position zero before the snapshot is opened. | MongoDB driver | An absent Agent has no row, and the captured head bounds the position again. | agent_log_store::rules::position_in_log
pub async fn point<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
    seq: u64,
) -> Result<Option<AgentLogEntry>> {
    if !position_in_log(seq, u64::MAX) {
        return Ok(None);
    }
    let mut session = snapshot_session(store).await?;
    let Some(head) = PreparedIntegrity
        .read_head(&store, id, &mut session)
        .await?
    else {
        return Ok(None);
    };
    point_at(store, id, seq, &head, &mut session).await
}

// formal: core — Read one row only inside the captured log. | MongoDB driver and creation lineage | The format of the captured head selects the segmented or the legacy row. | agent_log_store::rules::position_in_log
pub async fn point_at<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
    seq: u64,
    head: &ReadHead,
    session: &mut ClientSession,
) -> Result<Option<AgentLogEntry>> {
    if !position_in_log(seq, head.last_seq) {
        return Ok(None);
    }
    let Some(segmented) = &head.segmented else {
        return legacy_point(store, id, seq, head, session).await;
    };
    let range = LogRange {
        after: seq - 1,
        through: seq,
        limit: 1,
    };
    let mut result = None;
    visit_range(store, segmented, range, session, true, |entry| {
        head.validate_lineage(&entry)?;
        result = Some(entry);
        Ok(())
    })
    .await
    .map_err(transaction_error)?;
    Ok(result)
}

// formal: core — Accept only the requested row of this Agent. | MongoDB driver and creation lineage | A missing row stays distinct from a refused one. | agent_log_reads::rules::next_row
async fn legacy_point<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
    seq: u64,
    head: &ReadHead,
    session: &mut ClientSession,
) -> Result<Option<AgentLogEntry>> {
    let row = store
        .agent_log
        .find_one(doc! {"agent_id": id.as_str(), "seq": seq as i64})
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(unavailable)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let entry = read_entry(&row)?;
    head.validate_lineage(&entry)?;
    if !next_row(id.as_str(), entry.agent_id.as_str(), entry.seq, seq - 1, 0) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(Some(entry))
}

// formal: blocked — Read the rows of a command in one snapshot. | MongoDB driver | An absent Agent has no row. The rows of a present Agent name their own rules. | agent_log_store::a_command_reads_only_its_operation_and_its_turn
pub async fn command_points<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    binding: &CommandOutputBinding,
) -> Result<CommandPoints> {
    let mut session = snapshot_session(store).await?;
    let id = &binding.agent_id;
    let Some(head) = PreparedIntegrity
        .read_head(&store, id, &mut session)
        .await?
    else {
        return Ok((None, None));
    };
    command_points_at(store, binding, &head, &mut session).await
}

// formal: core — Ask only for the positions of a command inside the captured log. | MongoDB driver and creation lineage | A segmented log reads each position by its point proof. Each found row names its own rule. | agent_log_store::rules::position_in_log
async fn command_points_at<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    binding: &CommandOutputBinding,
    head: &ReadHead,
    session: &mut ClientSession,
) -> Result<CommandPoints> {
    let id = &binding.agent_id;
    let positions = [binding.operation_sequence, binding.turn_sequence];
    if head.segmented.is_some() {
        let operation = point_at(store, id, positions[0], head, session).await?;
        let turn = point_at(store, id, positions[1], head, session).await?;
        return Ok((operation, turn));
    }
    let coordinates = positions
        .into_iter()
        .filter(|seq| position_in_log(*seq, head.last_seq))
        .map(|seq| seq as i64)
        .collect::<Vec<_>>();
    let mut cursor = store
        .agent_log
        .find(doc! {"agent_id": id.as_str(), "seq": {"$in": coordinates}})
        .limit(3)
        .batch_size(3)
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut found = (None, None);
    while let Some(document) = cursor
        .next(session)
        .await
        .transpose()
        .map_err(unavailable)?
    {
        let row = read_entry(&document)?;
        head.validate_lineage(&row)?;
        keep_command_row(binding, row, &mut found)?;
    }
    Ok(found)
}

// formal: core — Keep the found row at its place in the command. | Layer 2 store error | Refuse a foreign, repeated or unasked row as a sequence conflict. | agent_log_store::rules::command_row
fn keep_command_row(
    binding: &CommandOutputBinding,
    row: AgentLogEntry,
    (operation, turn): &mut CommandPoints,
) -> Result<()> {
    match command_row(
        binding.agent_id.as_str(),
        row.agent_id.as_str(),
        row.seq,
        (binding.operation_sequence, operation.as_ref()),
        (binding.turn_sequence, turn.as_ref()),
    ) {
        CommandRow::Operation => *operation = Some(row),
        CommandRow::Turn => *turn = Some(row),
        CommandRow::Other => return Err(SandboxStoreError::SequenceConflict),
    }
    Ok(())
}

// formal: blocked — Return the turn that the command binding accepts. | Layer 2 command binding | No choice here. The binding compares both rows itself and accepts no missing turn. | agent_log_store::a_command_reads_only_its_operation_and_its_turn
pub async fn verify_command_at<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    binding: &CommandOutputBinding,
    head: &ReadHead,
    session: &mut ClientSession,
) -> Result<AgentLogEntry> {
    let (operation, turn) = command_points_at(store, binding, head, session).await?;
    binding.verify(operation.as_ref(), turn.as_ref())?;
    turn.ok_or(SandboxStoreError::CommandOutputMismatch)
}
