//! Public windows share one snapshot with their integrity proof.

use layer2_core::ids::AgentId;
use layer2_core::sandbox::agent_io::CommandOutputBinding;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::{Agent, AgentLogEntry};
use mongodb::bson::doc;
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use super::agent_log::read_entry;
use super::agent_log_integrity::{scan_collection, TransactionLogError};
use super::agent_log_telemetry::ScanCaller;
use super::sandbox_mongo::{signed, MongoSandboxStore};

pub(super) mod integrity;
mod segmented;
use integrity::{LogReadIntegrity, PreparedIntegrity, ReadHead};

#[derive(Clone, Copy)]
pub(super) enum Window {
    Page {
        after: u64,
        limit: u16,
    },
    Range {
        after: u64,
        through: u64,
        limit: u16,
    },
    Prefix {
        through: u64,
    },
}

impl Window {
    fn validate(self) -> Result<(), SandboxStoreError> {
        match self {
            Self::Page { limit, .. } | Self::Range { limit, .. }
                if limit == 0 || limit > MAX_PAGE_SIZE =>
            {
                Err(SandboxStoreError::InvalidPage)
            }
            Self::Range { after, through, .. } if after > through => {
                Err(SandboxStoreError::InvalidPage)
            }
            _ => Ok(()),
        }
    }

    fn contains(self, sequence: u64) -> bool {
        match self {
            Self::Page { after, .. } => sequence > after,
            Self::Range { after, through, .. } => sequence > after && sequence <= through,
            Self::Prefix { through } => sequence <= through,
        }
    }

    fn limit(self) -> u64 {
        match self {
            Self::Page { limit, .. } | Self::Range { limit, .. } => u64::from(limit),
            Self::Prefix { through } => through,
        }
    }

    fn bounds(self, head: u64) -> Result<(u64, u64), SandboxStoreError> {
        let (after, through) = match self {
            Self::Page { after, limit } => {
                let after = after.min(head);
                (after, after.saturating_add(u64::from(limit)).min(head))
            }
            Self::Range {
                after,
                through,
                limit,
            } => (after, after + (through - after).min(u64::from(limit))),
            Self::Prefix { through } => (0, through),
        };
        // An empty range may be beyond the head, but still needs its proof.
        if after != through && through > head {
            return Err(SandboxStoreError::SequenceConflict);
        }
        Ok((after, through))
    }
}

pub(super) async fn read_window(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    window: Window,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    read_with_integrity(store, agent_id, window, &PreparedIntegrity).await
}

pub(super) async fn read_prefix_with_tail(
    store: &MongoSandboxStore,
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

pub(super) async fn read_bound_prefix(
    store: &MongoSandboxStore,
    agent: &Agent,
    binding: &CommandOutputBinding,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let through = agent.conversation.last_seq;
    if agent.id != binding.agent_id || binding.turn_sequence > through {
        return Err(SandboxStoreError::CommandOutputMismatch);
    }
    let mut session = snapshot_session(store).await?;
    let head = integrity::CapturedIntegrity(agent)
        .read_head(store, &agent.id, &mut session)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    super::agent_log_store::verify_command_at(store, binding, &head, &mut session).await?;
    read_captured_window(
        store,
        &agent.id,
        Window::Prefix { through },
        &head,
        &mut session,
    )
    .await
}

pub(super) async fn read_with_integrity<P: LogReadIntegrity>(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    window: Window,
    integrity: &P,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    window.validate()?;
    let mut session = snapshot_session(store).await?;
    let Some(head) = integrity.read_head(store, agent_id, &mut session).await? else {
        window.bounds(0)?;
        return Ok(Vec::new());
    };
    read_captured_window(store, agent_id, window, &head, &mut session).await
}

async fn read_captured_window(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    window: Window,
    head: &ReadHead,
    session: &mut ClientSession,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let entries = if let Some(segmented) = &head.segmented {
        let (after, through) = window.bounds(head.last_seq)?;
        segmented::read_compatibility_window(store, head, segmented, after, through, session)
            .await?
    } else if head.trusted {
        let (after, through) = window.bounds(head.last_seq)?;
        let entries = read_bounded(store, agent_id, after, through, head, session, usize::MAX)
            .await?
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        if !matches!(window, Window::Prefix { .. }) {
            super::agent_log_integrity::fleet::telemetry::record(
                super::agent_log_integrity::fleet::telemetry::Event::WindowScanAvoided,
            );
        }
        entries
    } else {
        if store.bounded_log_enabled(agent_id) {
            super::agent_log_integrity::fleet::telemetry::record(
                super::agent_log_integrity::fleet::telemetry::Event::Fallback,
            );
        }
        let mut entries = Vec::new();
        scan_collection(
            ScanCaller::PublicWindowPrefix,
            &store.agent_log,
            agent_id,
            head.last_seq,
            session,
            crate::store::agent_log_integrity::ScanOptions::new(true, store.scan_cooperation),
            |entry| {
                head.validate_lineage(&entry)?;
                if window.contains(entry.seq) && (entries.len() as u64) < window.limit() {
                    entries.push(entry);
                }
                Ok(())
            },
        )
        .await
        .map_err(transaction_error)?;
        entries
    };
    let (after, through) = window.bounds(head.last_seq)?;
    if entries.len() as u64 != through - after {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(entries)
}

pub(super) async fn read_answer_range(
    store: &MongoSandboxStore,
    agent: &Agent,
    after: u64,
    limit: u16,
    byte_budget: usize,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    if limit == 0 || limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage);
    }
    let through = after
        .checked_add(u64::from(limit))
        .filter(|through| *through <= agent.conversation.last_seq)
        .ok_or(SandboxStoreError::InvalidPage)?;
    let mut session = snapshot_session(store).await?;
    let head = integrity::CapturedIntegrity(agent)
        .read_head(store, &agent.id, &mut session)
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
    )
    .await
}

pub(super) async fn read_bounded(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    after: u64,
    through: u64,
    head: &ReadHead,
    session: &mut ClientSession,
    byte_budget: usize,
) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
    let count = through - after;
    if count == 0 {
        return Ok(Some(Vec::new()));
    }
    let mut read = super::mongo_read_telemetry::Read::find(store.agent_log.name());
    let mut cursor = store
        .agent_log
        .find(doc! {
            "agent_id": agent_id.as_str(),
            "seq": {
                "$gt": signed(after, "window start").map_err(SandboxStoreError::Corrupt)?,
                "$lte": signed(through, "window end").map_err(SandboxStoreError::Corrupt)?,
            },
        })
        .sort(doc! { "seq": 1 })
        .limit(signed(count, "window count").map_err(SandboxStoreError::Corrupt)?)
        .batch_size(u32::try_from(count).map_err(|_| SandboxStoreError::SequenceConflict)?)
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut entries = Vec::new();
    let mut bytes = 0_usize;
    while let Some(document) = read
        .next_in_session(&mut cursor, session)
        .await
        .map_err(unavailable)?
    {
        let entry = read_entry(&document)?;
        head.validate_lineage(&entry)?;
        if entry.agent_id != *agent_id || entry.seq != after + entries.len() as u64 + 1 {
            return Err(SandboxStoreError::SequenceConflict);
        }
        if byte_budget != usize::MAX {
            bytes = bytes.saturating_add(cursor.current().as_bytes().len());
            if bytes > byte_budget {
                read.complete();
                return Ok(None);
            }
        }
        entries.push(entry);
    }
    if entries.len() as u64 != count {
        return Err(SandboxStoreError::SequenceConflict);
    }
    read.complete();
    Ok(Some(entries))
}

pub(super) async fn snapshot_session(
    store: &MongoSandboxStore,
) -> Result<ClientSession, SandboxStoreError> {
    store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn transaction_error(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => unavailable(error),
    }
}

#[cfg(test)]
mod tests;
