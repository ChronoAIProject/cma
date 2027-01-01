//! The history of a retried Stop, with a real Agent, a real kept summary and the log rows of a peer.
use super::{
    agent_reuse_history::legacy_row,
    history_log::{damage, quarantined, HistoryLog},
    mongo_peer::{found, Peer},
};
use cma_core_store::{
    agent_control_retry::{
        history::{legacy_history, rules::*, RetriedControl},
        RETRY_FIELD,
    },
    agent_log_codec::log_document,
    agent_log_segments::{publication::result_digest, TransactionLogError},
    agent_log_storage::{
        legacy_proof::rules::ProofResult,
        metadata::{hash_raw, history_identity},
        scan_telemetry::ScanCaller,
        summary::LogSummary,
        LogIntegrity, INTEGRITY_FIELD, QUARANTINE_FIELD,
    },
    agent_worker_transaction::retry_audit::RetryAudits,
};
use layer2_core::{
    ids::WorkspaceId,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::{SandboxStoreError, AGENT_LOG_CAPACITY_FAILURE},
        Agent, AgentLogCheckpoint, AgentLogEntry, AgentLogKind, AgentStatus, TypedFailure,
    },
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, Document, RawDocumentBuf};
use std::time::Instant;

type History = Result<(LogSummary, Option<Instant>), TransactionLogError>;
type Scans = Vec<(ScanCaller, String, u64, &'static str)>;

/// A stopping Agent whose log holds only its creation.
fn stopping() -> Agent {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Stopping;
    agent.revision = 5;
    agent.conversation.runtime_generation = None;
    agent.conversation.last_seq = 1;
    agent
}

fn lease() -> ActiveOpLease {
    let kind = MajorOpKind::StopAgent;
    let mut lease =
        ActiveOpLease::successor(None, "1".into(), kind, "member".into(), 1_000).unwrap();
    lease.op_fence = 3;
    lease
}

fn created(agent: &Agent) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: 1,
        appended_at: "2026-12-31T00:00:00Z".into(),
        kind: AgentLogKind::Created {
            workspace_id: agent.workspace_id.clone(),
            worktree_id: agent.creation_worktree_id().clone(),
        },
    }
}

/// The Agent row of a retry that kept this observed entry over this stored one.
fn kept(agent: &Agent, observed: &AgentLogEntry, stored: &AgentLogEntry) -> Document {
    let raw = RawDocumentBuf::try_from(&log_document(stored).unwrap()).unwrap();
    let proof = LogIntegrity {
        head_seq: 1,
        entry_count: 1,
        encoded_bytes: raw.as_bytes().len(),
        head_hash: hash_raw(raw.as_bytes()),
        bound_agent_revision: agent.revision,
        history_identity: history_identity(agent),
        semantic: AgentLogCheckpoint::from_entries(agent, &[created(agent)]).unwrap(),
    };
    doc! {
        RETRY_FIELD: {
            "operation_id": "1",
            "originating_fence": 3_i64,
            "published_tail_seq": 1_i64,
            "published_tail_digest": Bson::Binary(result_digest(observed).unwrap()),
            "published_raw_tail_hash": Bson::Binary(Binary {
                subtype: BinarySubtype::Generic,
                bytes: proof.head_hash.to_vec(),
            }),
        },
        INTEGRITY_FIELD: proof.to_document().unwrap(),
    }
}

/// What the database holds, and what the process remembers.
struct Case {
    row: Document,
    observed: Option<AgentLogEntry>,
    stored: AgentLogEntry,
    later: bool,
    answers: bool,
    enabled: bool,
    audited: bool,
    pending: usize,
    log: Result<Vec<AgentLogEntry>, TransactionLogError>,
}

impl Case {
    /// A recently audited log whose kept summary still proves its end.
    fn new(agent: &Agent) -> Self {
        let entry = created(agent);
        Self {
            row: kept(agent, &entry, &entry),
            observed: Some(entry.clone()),
            stored: entry.clone(),
            later: false,
            answers: true,
            enabled: true,
            audited: true,
            pending: 0,
            log: Ok(vec![entry]),
        }
    }

    /// Return the history, the scans and the other commands. Only a scan that fails has its Agent.
    async fn run(self, agent: &Agent) -> (History, Scans, Vec<Document>) {
        let (stored, later, answers) = (
            log_document(&self.stored).unwrap(),
            self.later,
            self.answers,
        );
        let peer = Peer::start(move |command| {
            if !answers {
                return Some(doc! {"ok": 0, "code": 8000, "errmsg": "refused"});
            }
            if command.get_str("find").ok() != Some("agent_log") {
                return None;
            }
            let filter = command.get_document("filter").unwrap();
            let row = match (filter.contains_key("_id"), later) {
                (true, _) => vec![stored.clone()],
                (false, true) => vec![doc! {"_id": "a later entry"}],
                (false, false) => vec![],
            };
            found(command, row)
        })
        .await;
        if self.log.is_err() {
            peer.agent(legacy_row(agent));
        }
        let store = HistoryLog::new(&peer, self.log);
        let audits = RetryAudits::default();
        if self.audited {
            audits.record(agent, Instant::now());
        }
        let pending = vec![RawDocumentBuf::try_from(&doc! {"a": 1}).unwrap(); self.pending];
        let mut session = peer.client.start_session().await.unwrap();
        let retry = RetriedControl {
            agent,
            lease: &lease(),
            row: &self.row,
            observed_tail: self.observed.as_ref(),
            pending: &pending,
            bounded: self.enabled,
            audits: &audits,
        };
        let history = legacy_history(store.logs(), retry, &mut session).await;
        (history, store.scans(), peer.sent())
    }
}

/// The one scan of a publication, with the number of rows that it read.
fn publication(rows: u64) -> Scans {
    let caller = ScanCaller::WorkerPublication(MajorOpKind::StopAgent);
    vec![(caller, "agt_fixture".into(), rows, "transaction")]
}

fn refusal(history: History) -> &'static str {
    match history {
        Ok((_, None)) => "kept",
        Ok((_, Some(_))) => "scanned",
        Err(TransactionLogError::Domain(SandboxStoreError::SequenceConflict)) => "moved",
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_))) => "corrupt",
        Err(TransactionLogError::Domain(_)) => "refused",
        Err(TransactionLogError::Driver(_)) => "driver",
    }
}

#[test]
fn a_kept_summary_answers_only_with_the_observed_end() {
    for (read, same_end, step) in [
        (ProofResult::Proved, true, KeptStep::Answer),
        (ProofResult::Proved, false, KeptStep::Moved),
        (ProofResult::Unproved, true, KeptStep::Scan),
        (ProofResult::Unproved, false, KeptStep::Scan),
        (ProofResult::Corrupt, true, KeptStep::Scan),
        (ProofResult::Corrupt, false, KeptStep::Scan),
        (ProofResult::Refused, true, KeptStep::Answer),
        (ProofResult::Refused, false, KeptStep::Answer),
    ] {
        assert_eq!(kept_step(read, same_end), step, "{read:?} {same_end}");
    }
}

#[test]
fn a_scan_is_counted_for_its_reason() {
    assert_eq!(scan_reason(true, "capacity", "publication"), "capacity");
    assert_eq!(scan_reason(false, "capacity", "publication"), "publication");
}

#[test]
fn only_a_checked_scan_with_the_observed_end_proves() {
    for (same_end, checked, end) in [
        (true, Some(("checked", true)), HistoryEnd::Proved("checked")),
        (true, Some(("checked", false)), HistoryEnd::Invalid),
        (true, None, HistoryEnd::Moved),
        (false, Some(("checked", true)), HistoryEnd::Moved),
        (false, Some(("checked", false)), HistoryEnd::Moved),
        (false, None, HistoryEnd::Moved),
    ] {
        assert_eq!(history_end(same_end, checked), end);
    }
}

#[tokio::test]
async fn a_recent_audit_saves_the_complete_scan() {
    let agent = stopping();
    let (history, scans, reads) = Case::new(&agent).run(&agent).await;
    let (proved, audited_at) = history.unwrap();
    assert_eq!(proved.entry_count, 1);
    assert_eq!(proved.semantic().map(|semantic| semantic.valid), Some(true));
    assert!(audited_at.is_none() && scans.is_empty());
    assert_eq!(reads.len(), 2, "the last entry and any later one");

    let mut other = created(&agent);
    other.appended_at = "2026-12-31T00:00:01Z".into();
    let mut moved = Case::new(&agent);
    moved.row = kept(&agent, &created(&agent), &other);
    moved.stored = other;
    let (history, scans, _) = moved.run(&agent).await;
    assert_eq!((refusal(history), scans.len()), ("moved", 0));

    let mut silent = Case::new(&agent);
    silent.answers = false;
    let (history, scans, _) = silent.run(&agent).await;
    assert_eq!((refusal(history), scans.len()), ("driver", 0));
}

#[tokio::test]
async fn an_unproved_summary_leads_to_the_complete_scan() {
    let agent = stopping();
    let changes: [(&str, fn(&mut Case), usize); 7] = [
        (
            "quarantined",
            |case| {
                case.row.insert(QUARANTINE_FIELD, doc! {"format": 1_i64});
            },
            0,
        ),
        ("a later entry", |case| case.later = true, 2),
        ("no recent audit", |case| case.audited = false, 0),
        ("switched off", |case| case.enabled = false, 0),
        ("a new entry", |case| case.pending = 1, 0),
        (
            "another operation",
            |case| {
                let retry = case.row.get_document_mut(RETRY_FIELD).unwrap();
                retry.insert("operation_id", "2");
            },
            0,
        ),
        (
            "no stored proof",
            |case| {
                case.row.remove(INTEGRITY_FIELD);
            },
            0,
        ),
    ];
    for (name, change, points) in changes {
        let mut case = Case::new(&agent);
        change(&mut case);
        let (history, scans, reads) = case.run(&agent).await;
        let (proved, audited_at) = history.unwrap();
        assert_eq!(scans, publication(1), "{name}");
        assert_eq!(reads.len(), points, "{name}");
        assert_eq!(proved.entry_count, 1, "{name}");
        assert_eq!(proved.semantic().map(|semantic| semantic.valid), Some(true));
        assert!(audited_at.is_some(), "{name}");
    }
}

#[tokio::test]
async fn a_scan_proves_only_the_observed_entries_of_this_agent() {
    let agent = stopping();
    let scanned = |change: fn(&mut Case)| {
        let mut case = Case::new(&agent);
        case.audited = false;
        change(&mut case);
        case
    };
    for (name, case, expected) in [
        ("the observed end", scanned(|_| ()), "scanned"),
        (
            "an empty scan",
            scanned(|case| case.log = Ok(vec![])),
            "moved",
        ),
        (
            "no observed end",
            scanned(|case| case.observed = None),
            "moved",
        ),
        (
            "another end",
            scanned(|case| case.observed.as_mut().unwrap().appended_at = "later".into()),
            "moved",
        ),
        (
            "the creation of another Workspace",
            scanned(|case| {
                let mut foreign = case.stored.clone();
                if let AgentLogKind::Created { workspace_id, .. } = &mut foreign.kind {
                    *workspace_id = WorkspaceId("wks_other".into());
                }
                case.observed = Some(foreign.clone());
                case.log = Ok(vec![foreign]);
            }),
            "corrupt",
        ),
        (
            "a damaged log",
            scanned(|case| case.log = Err(damage())),
            "corrupt",
        ),
        (
            "no answer",
            scanned(|case| {
                let error = mongodb::error::Error::custom("no answer");
                case.log = Err(TransactionLogError::Driver(error));
            }),
            "driver",
        ),
    ] {
        let rows = case.log.as_ref().map_or(1, |log| log.len() as u64);
        let (history, scans, sent) = case.run(&agent).await;
        let answer = refusal(history);
        assert_eq!(answer, expected, "{name}");
        let read = if answer == "driver" { 0 } else { rows };
        assert_eq!(scans, publication(read), "{name}");
        assert_eq!(quarantined(&sent), name == "a damaged log", "{name}");
    }
}

#[tokio::test]
async fn a_full_log_is_scanned_for_its_capacity() {
    let agent = stopping();
    let mut marker = created(&agent);
    marker.kind = AgentLogKind::LifecycleCapacityExhausted {
        failure: TypedFailure {
            class: AGENT_LOG_CAPACITY_FAILURE.into(),
            detail: "full".into(),
        },
    };
    let mut case = Case::new(&agent);
    case.audited = false;
    case.observed = Some(marker);
    let (_, scans, _) = case.run(&agent).await;
    let caller = ScanCaller::CapacitySettlement(MajorOpKind::StopAgent);
    assert_eq!(scans, [(caller, "agt_fixture".into(), 1, "transaction")]);
}
