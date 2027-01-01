//! The latest turn and an append without an answer, each read from the whole log in one snapshot.
use super::{
    agent_reuse_history::legacy_row,
    history_log::{quarantined, HistoryLog},
    mongo_peer::Peer,
    startup_open_codec::claim,
    title_history::title,
};
use cma_core_store::agent_log_storage::{
    append_readback::{latest_turn, reconcile_append},
    scan_telemetry::ScanCaller,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use mongodb::bson::{Bson, Document, Timestamp};

const TIME: &str = "2026-12-31T09:00:00Z";
/// The time of the commit that had no answer.
const COMMIT: Timestamp = Timestamp {
    time: 7,
    increment: 2,
};

/// The fixture Agent after five log entries.
fn agent() -> Agent {
    let mut agent = claim().agent;
    agent.conversation.last_seq = 5;
    agent
}

fn named(seq: u64) -> AgentLogEntry {
    title(seq, "Kept", "generated", TIME)
}

/// The start of this turn at this position.
fn turn(seq: u64, turn_sequence: u64) -> AgentLogEntry {
    let kind = AgentLogKind::TurnStarted {
        turn_sequence,
        origin_key: None,
        model: None,
    };
    AgentLogEntry { kind, ..named(seq) }
}

/// Two turns, the later one at the fourth position.
fn log() -> Vec<AgentLogEntry> {
    vec![named(1), turn(2, 2), named(3), turn(4, 4), named(5)]
}

/// A peer that stores this Agent.
async fn stored(agent: &Agent) -> Peer {
    let peer = Peer::start(|_| None).await;
    peer.agent(legacy_row(agent));
    peer
}

/// One scan of the whole log for this caller, in a snapshot.
fn whole(caller: ScanCaller) -> Vec<(ScanCaller, String, u64, &'static str)> {
    vec![(caller, "agt_fixture".into(), 5, "snapshot")]
}

/// The time of the snapshot that this command names.
fn snapshot_time(command: &Document) -> Option<&Bson> {
    let concern = command.get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").ok(), Some("snapshot"));
    concern.get("atClusterTime")
}

#[tokio::test]
async fn the_latest_turn_of_the_expected_agent_is_read_from_the_whole_log() {
    let (agent, caller) = (agent(), ScanCaller::CommandAdmission);
    let without = (1..=5).map(named).collect();
    for (log, expected) in [(log(), Some(4)), (without, None)] {
        let peer = stored(&agent).await;
        let store = HistoryLog::new(&peer, Ok(log));
        let latest = latest_turn(store.logs(), &agent, caller).await;
        assert_eq!(latest.unwrap(), expected);
        assert_eq!(store.scans(), whole(caller));
        assert!(!quarantined(&peer.sent()));
    }

    let mut other = agent.clone();
    other.revision += 1;
    for (stored_agent, missing) in [(Some(&other), false), (None, true)] {
        let peer = Peer::start(|_| None).await;
        if let Some(stored_agent) = stored_agent {
            peer.agent(legacy_row(stored_agent));
        }
        let store = HistoryLog::new(&peer, Ok(log()));
        let refusal = latest_turn(store.logs(), &agent, caller).await.unwrap_err();
        let expected = match refusal {
            SandboxStoreError::NotFound => missing,
            SandboxStoreError::Conflict => !missing,
            _ => false,
        };
        assert!(expected, "{refusal:?}");
        assert!(store.scans().is_empty(), "nothing is read of another Agent");
    }
}

#[tokio::test]
async fn an_append_without_an_answer_is_found_at_the_time_of_its_commit() {
    let (agent, caller) = (agent(), ScanCaller::UnknownCommitProof);
    let mut changed = named(3);
    changed.appended_at = "2026-12-31T09:00:01Z".into();
    let peer = stored(&agent).await;
    let store = HistoryLog::new(&peer, Ok(log()));
    let found = reconcile_append(store.logs(), &named(3), COMMIT, caller).await;
    assert_eq!(found.unwrap(), Some(named(3)));
    assert_eq!(store.scans(), whole(caller));
    let sent = peer.sent();
    assert_eq!(snapshot_time(&sent[0]), Some(&Bson::Timestamp(COMMIT)));

    let refusal = reconcile_append(store.logs(), &changed, COMMIT, caller).await;
    assert!(matches!(refusal, Err(SandboxStoreError::SequenceConflict)));
    assert!(
        !quarantined(&peer.sent()),
        "another entry at the position is no damage of the log"
    );
    store.scans();

    let later = reconcile_append(store.logs(), &named(6), COMMIT, caller).await;
    assert_eq!(later.unwrap(), None, "the log ends before the append");
    assert!(store.scans().is_empty());

    let absent = Peer::start(|_| None).await;
    let store = HistoryLog::new(&absent, Ok(log()));
    let found = reconcile_append(store.logs(), &named(3), COMMIT, caller).await;
    assert_eq!(found.unwrap(), None, "the Agent is not stored");
    assert!(store.scans().is_empty());
}

/// Neither read reports damage without keeping it at the Agent.
#[tokio::test]
async fn damage_met_by_a_snapshot_read_is_written_to_its_agent() {
    let agent = agent();
    let peer = Peer::start(|_| None).await;
    let store = HistoryLog::damaged(&peer, &agent);
    let caller = ScanCaller::CommandAdmission;
    let refusal = latest_turn(store.logs(), &agent, caller).await;
    assert!(matches!(refusal, Err(SandboxStoreError::Corrupt(_))));
    assert_eq!(store.scans().len(), 1);
    assert!(quarantined(&peer.sent()));

    let peer = Peer::start(|_| None).await;
    let store = HistoryLog::damaged(&peer, &agent);
    let caller = ScanCaller::UnknownCommitProof;
    let refusal = reconcile_append(store.logs(), &named(3), COMMIT, caller).await;
    assert!(matches!(refusal, Err(SandboxStoreError::Corrupt(_))));
    assert_eq!(store.scans().len(), 1);
    assert!(quarantined(&peer.sent()));
}
