//! The store of an application whose peer holds the log of one test.
use super::{
    agent_log_legacy_proof::{FixtureReads, LentStore},
    agent_reuse_history::legacy_row,
    mongo_peer::Peer,
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{log_store::AgentLogs, TransactionLogError},
    agent_log_storage::{
        scan_telemetry::{caller::CALLERS, Counters, ScanCaller},
        QUARANTINE_FIELD,
    },
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::bson::{doc, Document};
use std::{cell::RefCell, sync::Arc};

type Scanned = Result<Vec<AgentLogEntry>, TransactionLogError>;

thread_local! {
    /// The scans of the store that this thread tests.
    static COUNTERS: RefCell<Arc<Counters>> = RefCell::default();
}

/// A log row that no scan can read.
pub(super) fn damaged_row() -> Document {
    doc! {"_id": "damaged"}
}

/// The answer of a scan that met such a row.
pub(super) fn damage() -> TransactionLogError {
    TransactionLogError::Domain(SandboxStoreError::Corrupt("damaged".into()))
}

/// Whether the damage of a log was written to its Agent. An open transaction ends before it.
pub(super) fn quarantined(sent: &[Document]) -> bool {
    let marks = |command: &Document| {
        let updates = command.get_array("updates").ok()?;
        let change = updates[0].as_document()?.get_document("u").ok()?;
        Some(
            change
                .get_document("$set")
                .ok()?
                .contains_key(QUARANTINE_FIELD),
        )
    };
    let Some(at) = sent.iter().position(|command| marks(command) == Some(true)) else {
        return false;
    };
    assert_eq!(sent[at].get_str("update").ok(), Some("agents"));
    let in_transaction = |command: &Document| command.contains_key("autocommit");
    let ended = |command: &Document| command.contains_key("abortTransaction");
    assert!(!in_transaction(&sent[at]), "{}", sent[at]);
    assert!(!sent[..at].iter().any(in_transaction) || sent[..at].iter().any(ended));
    true
}

pub(super) struct HistoryLog {
    peer: Peer,
    pub(super) base: LentStore,
    cohort: bool,
}

impl HistoryLog {
    /// The same store, with this choice for the Agents whose logs are read in part.
    pub(super) fn in_cohort(self, cohort: bool) -> Self {
        Self { cohort, ..self }
    }

    /// Give the next complete scans this log. Damage is a row that no scan can read.
    pub(super) fn answer(&self, log: Scanned) {
        match log {
            Ok(log) => {
                let rows = log.iter().map(|entry| log_document(entry).unwrap());
                self.peer.log(rows.collect());
            }
            Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_))) => {
                self.peer.log(vec![damaged_row()]);
            }
            Err(TransactionLogError::Driver(error)) => {
                let text = error.get_custom::<&str>().copied();
                let text = text.map_or_else(|| error.to_string(), str::to_owned);
                self.peer.refuse_log(&text);
            }
            Err(TransactionLogError::Domain(error)) => panic!("no scan ends with {error:?}"),
        }
    }

    /// A store whose complete scans find this log.
    pub(super) fn new(peer: &Peer, log: Scanned) -> Self {
        COUNTERS.with(RefCell::take);
        let store = Self {
            peer: peer.clone(),
            base: LentStore::on(peer.client.clone(), "peer_fixture", true),
            cohort: true,
        };
        store.answer(log);
        store
    }

    /// A store with this Agent, whose log is damaged.
    pub(super) fn damaged(peer: &Peer, agent: &Agent) -> Self {
        peer.agent(legacy_row(agent));
        Self::new(peer, Err(damage()))
    }

    pub(super) fn logs(&self) -> AgentLogs<'_, Self, FixtureReads> {
        AgentLogs {
            counters: || COUNTERS.with(|counters| Arc::clone(&counters.borrow())),
            ..self.base.lend(self, |store, _| store.cohort)
        }
    }

    /// The caller, the Agent, the number of rows and the read mode of every scan. One test scans
    /// for one caller.
    pub(super) fn scans(&self) -> Vec<(ScanCaller, String, u64, &'static str)> {
        let counters = COUNTERS.with(RefCell::take);
        let (mut documents, mut scans, mut callers) = (0, 0, Vec::new());
        for caller in CALLERS {
            for success in [false, true] {
                let [ended, read, ..] = counters.snapshot(caller, success);
                if ended > 0 {
                    (scans, documents) = (scans + ended, documents + read);
                    callers.push(caller);
                }
            }
        }
        callers.dedup();
        let seen = self.peer.scans();
        assert_eq!(seen.len() as u64, scans, "every scan is counted once");
        assert!(callers.len() <= 1, "{callers:?}");
        let scan = |(agent, snapshot)| {
            let mode = if snapshot { "snapshot" } else { "transaction" };
            (callers[0], agent, documents / scans, mode)
        };
        seen.into_iter().map(scan).collect()
    }
}
