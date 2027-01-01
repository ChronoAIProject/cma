//! The restart route of a disconnected Agent and the evidence it reads.
use super::adoption_store::PeerLog;
use super::agent_log_legacy_proof::agent_at;
use super::mongo_peer::{found, Peer};
use super::recovery_authority::{rows, Collections};
use cma_core_store::{
    agent_capacity_recovery::{
        authority::RecoveryStore,
        restart::{rules::*, *},
        result_rules::ResultPhase,
        COLLECTION,
    },
    agent_log_segments::{incarnation, FORMAT, PUBLICATIONS},
};
use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;
use mongodb::bson::{doc, Document};

#[test]
fn only_completed_work_goes_to_the_last_proof() {
    for (phase, expected) in [
        (ResultPhase::Admitted, RetainedStep::Next),
        (ResultPhase::Attaching, RetainedStep::Next),
        (ResultPhase::Completed, RetainedStep::Prove(7)),
        (ResultPhase::Superseded, RetainedStep::Next),
    ] {
        assert_eq!(retained_step(Some(7), Some(phase)), expected);
        assert_eq!(retained_step(None::<u8>, Some(phase)), RetainedStep::Wait);
    }
    assert_eq!(retained_step(None::<u8>, None), RetainedStep::Wait);
    assert_eq!(retained_step(Some(7), None), RetainedStep::Wait);
}

#[test]
fn a_restart_asks_for_the_publications_of_this_creation() {
    assert_eq!(
        surviving_publications(&agent_at(1).id, "incarnation"),
        doc! {
            "agent_id": agent_at(1).id.as_str(),
            "incarnation": "incarnation",
            "publication_key": {"$gte": "capacity-recovery:", "$lt": "capacity-recovery;"},
        }
    );
}

#[test]
fn capacity_recovery_key_range_bounds_prefix_exactly() {
    let prefix = CAPACITY_RECOVERY_KEY_PREFIX.as_bytes();
    let upper = CAPACITY_RECOVERY_KEY_UPPER_BOUND.as_bytes();
    assert_eq!(prefix.len(), upper.len());
    assert_eq!(&prefix[..prefix.len() - 1], &upper[..upper.len() - 1]);
    assert_eq!(prefix[prefix.len() - 1] + 1, upper[upper.len() - 1]);
    assert!("capacity-recovery:0" >= CAPACITY_RECOVERY_KEY_PREFIX);
    assert!("capacity-recovery:ffff:step:2" < CAPACITY_RECOVERY_KEY_UPPER_BOUND);
    assert!("capacity-recovery;" >= CAPACITY_RECOVERY_KEY_UPPER_BOUND);
}

/// What the peer holds about the Agent.
#[derive(Clone, Copy, Debug)]
struct Held {
    version: i64,
    carrier: bool,
    publication: bool,
    /// What the bounded search for the original requests returns.
    candidates: usize,
}

const NOTHING: Held = Held {
    version: 1,
    carrier: false,
    publication: false,
    candidates: 0,
};

/// The route of one Agent, and its commands: the collection of a read, else the command itself.
async fn route(held: Option<Held>) -> (Result<RestartDecision, RecoveryError>, Vec<String>) {
    let agent = rows().remove(0).2;
    let id = agent_at(1).id;
    let creation = incarnation(&agent_at(1));
    let peer = Peer::start(move |command| {
        let one = |held: bool| Vec::from_iter(held.then(|| doc! {"_id": "one"}));
        let rows: Vec<Document> = match (command.get_str("find").ok()?, held) {
            ("agents", Some(held)) => {
                let mut row = agent.clone();
                row.insert("document_schema_version", held.version);
                if held.version == 2 {
                    row.insert("agent_log_format", FORMAT);
                    row.insert("agent_log_incarnation", "a".repeat(64));
                    row.insert("agent_log_head_revision", 1_i64);
                }
                vec![row]
            }
            (COLLECTION, Some(held)) if command.contains_key("hint") => {
                vec![doc! {"_id": "unreadable"}; held.candidates]
            }
            (COLLECTION, Some(held)) => one(held.carrier),
            (PUBLICATIONS, Some(held)) => Vec::from_iter(held.publication.then(|| {
                doc! {
                    "_id": "publication",
                    "agent_id": id.as_str(),
                    "incarnation": &creation,
                    "publication_key": "capacity-recovery:receipt",
                }
            })),
            _ => Vec::new(),
        };
        found(command, rows)
    })
    .await;
    let (log, core, collections) = (PeerLog::new(&peer), peer.store(), Collections::new(&peer));
    let store = RecoveryStore {
        log: log.logs(),
        core: &core,
        lineage: collections.records(),
    };
    let answer = decision(&store, &agent_at(1).id).await;
    let steps = peer.sent().into_iter().map(|command| {
        let name = command.keys().next().unwrap().clone();
        command.get_str("find").map_or(name, str::to_owned)
    });
    (answer, steps.collect())
}

#[tokio::test]
async fn a_restart_reads_its_evidence_in_one_transaction_and_never_writes() {
    let segmented = Held {
        version: 2,
        ..NOTHING
    };
    let ordinary = Ok(RestartDecision::Ordinary {
        expected_revision: agent_at(1).revision,
    });
    let deferred = Ok(RestartDecision::Deferred);
    let invalid = Err(RecoveryError::InvalidEvidence);
    let evidence = ["agents", COLLECTION, PUBLICATIONS];
    let search = ["agents", COLLECTION, PUBLICATIONS, COLLECTION];
    let carrier = |held| Held {
        carrier: true,
        ..held
    };
    let publication = |held| Held {
        publication: true,
        ..held
    };
    let unreadable = Held {
        candidates: 1,
        ..carrier(segmented)
    };
    let unknown = Held {
        version: 9,
        ..NOTHING
    };
    for (held, expected, reads) in [
        (None, &Err(RecoveryError::Unavailable), &evidence[..1]),
        (Some(unknown), &invalid, &evidence[..1]),
        (Some(NOTHING), &ordinary, &evidence[..]),
        (Some(carrier(NOTHING)), &invalid, &evidence[..]),
        (Some(publication(NOTHING)), &invalid, &evidence[..]),
        (Some(segmented), &ordinary, &evidence[..]),
        (Some(publication(segmented)), &deferred, &evidence[..]),
        (Some(carrier(segmented)), &deferred, &search[..]),
        (Some(unreadable), &invalid, &search[..]),
    ] {
        let (answer, steps) = route(held).await;
        assert_eq!(&answer, expected, "{held:?}");
        let (last, first) = steps.split_last().unwrap();
        assert_eq!(first, reads, "{held:?}");
        assert_eq!(last, "abortTransaction", "{held:?}");
    }
}
