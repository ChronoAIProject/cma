//! The store of an application whose peer holds the log of one test.
use super::{
    agent_log_legacy_proof::{FixtureReads, LentStore},
    mongo_peer::Peer,
};
use cma_core_store::{
    agent_log_codec::log_document,
    agent_log_segments::{log_store::AgentLogs, TransactionLogError},
    agent_log_storage::scan_telemetry::{caller::CALLERS, Counters, ScanCaller},
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
use mongodb::bson::doc;
use std::{cell::RefCell, sync::Arc};

type Scanned = Result<Vec<AgentLogEntry>, TransactionLogError>;

thread_local! {
    /// The scans of the store that this thread tests.
    static COUNTERS: RefCell<Arc<Counters>> = RefCell::default();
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
                self.peer.log(vec![doc! {"_id": "damaged"}]);
            }
            Err(TransactionLogError::Driver(error)) => self.peer.refuse_log(&error.to_string()),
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
