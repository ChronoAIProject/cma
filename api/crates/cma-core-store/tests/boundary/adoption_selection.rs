//! A publication adopts, restages or replays only what its Agent row and its parents prove.
use super::adoption_store::{leased, refusal, PeerLog};
use super::adoption_witness::{admitted, in_state};
use super::mongo_peer::{found, Peer};
use super::pending_adoption::{gate, opened, publication};
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_capacity_recovery::observations::rules::{Outcome, Stage},
    agent_log_segments::{
        transaction_scope::TransactionScope,
        writer_gate::{GateName, COLLECTION as GATES},
        writer_plan::AppendCapacity,
        TransactionLogError, PUBLICATIONS,
    },
    agent_worker_transaction::{
        adoption_witness::{identity, rules::State, unavailable, Witness, FIELD},
        pending_adoption::selection::{
            capture_error, require_sandbox_event, rules::*, select, Selection,
        },
    },
    sandbox_storage::event_records::{event_document, event_id},
};
use layer2_core::sandbox::{
    store::{AgentWorkMutation, AgentWorkPublicationLineage, AgentWorkPublicationParents},
    Agent, AgentStatus, SandboxEvent, SandboxEventKind,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Document};

const FACTS: [bool; 2] = [true, false];

fn opening(agent: &Agent) -> AgentWorkMutation {
    let logs = opened(AgentStatus::Starting, AgentStatus::Ready);
    let mut mutation = publication(agent, logs);
    let conversation = &mut mutation.agent.conversation;
    conversation.conversation_id = Some("conversation".into());
    conversation.last_seq += 2;
    mutation
}

/// The witness of exactly this publication.
fn witness(agent: &Agent, mutation: &AgentWorkMutation, state: State) -> Witness {
    let lineage = Binary {
        subtype: BinarySubtype::Generic,
        bytes: vec![7; 32],
    };
    let operation = identity(mutation, &lineage).ok().unwrap();
    let witness = Witness::new(agent, mutation, lineage, operation);
    in_state(&witness.ok().unwrap(), state)
}

fn row(witness: &Witness) -> Document {
    doc! {FIELD: witness.document().ok().unwrap()}
}

/// The same Agent under its next revision and operation fence.
fn later(agent: &Agent) -> Agent {
    let mut later = agent.clone();
    later.revision += 1;
    let mut lease = later.operation_lease().unwrap().clone();
    lease.op_fence += 1;
    later.hydrate_operation_lease(Some(lease));
    later
}

const OBSERVED: AgentWorkPublicationParents = AgentWorkPublicationParents {
    sandbox_revision: 1,
    workspace_revision: 2,
    worktree_revision: 3,
    lineage: AgentWorkPublicationLineage::Authorized,
};

/// How the row of one Agent is offered to the selection.
struct Offer<'a> {
    row: Document,
    agent: &'a Agent,
    segmented: bool,
    observed: Option<AgentWorkPublicationParents>,
    enabled: bool,
    gates: Vec<Document>,
}

/// Select the opening of this Agent, and name each read of the peer.
async fn selected(offer: Offer<'_>) -> (&'static str, Vec<String>) {
    let mutation = opening(offer.agent);
    selected_for(offer, &mutation).await
}

async fn selected_for(
    offer: Offer<'_>,
    mutation: &AgentWorkMutation,
) -> (&'static str, Vec<String>) {
    let gates = offer.gates;
    let peer = Peer::start(move |command| {
        let collection = command.get_str("find").ok()?;
        let id = command.get_document("filter").unwrap().get_str("_id").ok();
        let asked = |gate: &&Document| collection == GATES && gate.get_str("_id").ok() == id;
        found(command, gates.iter().filter(asked).cloned().collect())
    })
    .await;
    let log = PeerLog::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    peer.sent();
    let answer = select(
        &log.adoption(offer.enabled),
        &offer.row,
        offer.agent,
        mutation,
        offer.segmented,
        offer.observed,
        &mut scope,
    )
    .await;
    let answer = match answer {
        Ok(Selection::Ordinary) => "ordinary",
        Ok(Selection::Stage(_)) => "staged",
        Ok(Selection::Replayed) => "replayed",
        Err(error) => refusal(error),
    };
    let sent = peer.sent();
    let read = |command: &Document| command.get_str("find").unwrap().to_owned();
    (answer, sent.iter().map(read).collect())
}

#[test]
fn only_a_pending_witness_concerns_another_publication() {
    for pending in FACTS {
        for marked in FACTS {
            assert!(concerns_adoption(true, pending, marked));
            assert_eq!(concerns_adoption(false, pending, marked), pending && marked);
        }
    }
}

#[test]
fn every_stored_witness_has_its_step() {
    use StoredStep::{Continue, Refuse, Replace, Replay, Restage};
    for segmented in FACTS {
        for pending in FACTS {
            let step = |stored, state| stored_step(stored, 7, state, segmented, pending);
            let staged = if segmented { Refuse } else { Restage };
            let earlier = if pending { Replace } else { Continue };
            assert_eq!(step(7, State::Published), Replay);
            assert_eq!(step(7, State::Admitted), staged);
            assert_eq!(step(7, State::Retired), Refuse);
            for other in [6, 8] {
                assert_eq!(step(other, State::Published), Continue);
                assert_eq!(step(other, State::Admitted), earlier);
                assert_eq!(step(other, State::Retired), earlier);
            }
        }
    }
}

#[test]
fn only_a_permitting_witness_is_replaced() {
    for publication in FACTS {
        for enabled in FACTS {
            for permitted in FACTS {
                assert_eq!(
                    replacement_allowed(publication, enabled, permitted),
                    publication && enabled && permitted
                );
            }
        }
    }
}

#[test]
fn a_new_adoption_needs_every_condition() {
    for publication in FACTS {
        for segmented in FACTS {
            for enabled in FACTS {
                for pending in FACTS {
                    let fresh = |observed| {
                        fresh_adoption(publication, observed, segmented, enabled, pending)
                    };
                    let every = publication && !segmented && enabled && pending;
                    assert_eq!(fresh(Some("parents")), every.then_some("parents"));
                    assert_eq!(fresh(None), None);
                }
            }
        }
    }
}

#[test]
fn a_replaced_witness_never_ends_ordinary() {
    assert!(ordinary_continues::<u8>(None));
    assert!(!ordinary_continues(Some("witness")));
}

#[test]
fn only_a_recorded_publication_is_replayed() {
    assert!(replay_recorded(Some("publication")));
    assert!(!replay_recorded::<u8>(None));
}

#[test]
fn both_sides_name_the_event() {
    assert_eq!(recorded_event::<u8>(None, None), EventProof::Absent);
    assert_eq!(
        recorded_event(Some(4), Some("event")),
        EventProof::Stored(4, "event")
    );
    assert_eq!(recorded_event(None, Some("event")), EventProof::Refused);
    assert_eq!(recorded_event::<u8>(Some(4), None), EventProof::Refused);
}

#[test]
fn only_the_ordinary_budget_adopts() {
    assert!(ordinary_capacity(AppendCapacity::Normal));
    assert!(!ordinary_capacity(AppendCapacity::StopOrFailure));
    assert!(!ordinary_capacity(AppendCapacity::Delete));
}

#[test]
fn every_selection_is_counted_once() {
    let eligible = (Stage::Eligible, Outcome::Observed);
    assert_eq!(selection_count(Some(true)), eligible);
    let skipped = (Stage::Skipped, Outcome::Observed);
    assert_eq!(selection_count(Some(false)), skipped);
    assert_eq!(selection_count(None), (Stage::Blocked, Outcome::Refused));
}

#[test]
fn only_a_full_log_is_unresolved() {
    let mut full = 0;
    for (name, error) in super::store_errors::every_store_error() {
        let expected = if name == "AgentLogCapacityExceeded" {
            full += 1;
            unavailable()
        } else {
            error.clone()
        };
        match capture_error(TransactionLogError::Domain(error)) {
            ApplyError::Domain(reported) => assert_eq!(reported, expected, "{name}"),
            _ => panic!("{name} stays a store error"),
        }
    }
    assert_eq!(full, 1);
    let driver = super::store_errors::driver_error("the driver's own text");
    match capture_error(TransactionLogError::Driver(driver)) {
        ApplyError::Driver(error) => assert!(error.to_string().contains("the driver's own text")),
        _ => panic!("a driver error stays one"),
    }
}

#[tokio::test]
async fn a_publication_without_a_witness_adopts_only_behind_both_gates() {
    let agent = leased();
    let segments = gate(GateName::Segments, &agent);
    let recovery = gate(GateName::CapacityRecovery, &agent);
    let offer = |segmented, observed, enabled, gates: &[&Document]| Offer {
        row: doc! {},
        agent: &agent,
        segmented,
        observed,
        enabled,
        gates: gates.iter().map(|gate| (*gate).clone()).collect(),
    };
    let both = [&segments, &recovery];
    // Without a condition nothing is read.
    for offer in [
        offer(true, Some(OBSERVED), true, &both),
        offer(false, None, true, &both),
        offer(false, Some(OBSERVED), false, &both),
    ] {
        assert_eq!(selected(offer).await, ("ordinary", vec![]));
    }
    // A closed gate ends the selection before the log is read.
    let (answer, reads) = selected(offer(false, Some(OBSERVED), true, &[])).await;
    assert_eq!((answer, &reads[..]), ("ordinary", &[GATES.to_owned()][..]));
    let single = [
        selected(offer(false, Some(OBSERVED), true, &[&segments])).await,
        selected(offer(false, Some(OBSERVED), true, &[&recovery])).await,
    ];
    let mut counts = single.map(|(answer, reads)| {
        assert_eq!(answer, "ordinary");
        assert!(reads.iter().all(|read| read == GATES));
        reads.len()
    });
    counts.sort_unstable();
    assert_eq!(counts, [1, 2]);
    // Behind both gates the missing Agent row is a damaged log, not an ordinary publication.
    let (answer, reads) = selected(offer(false, Some(OBSERVED), true, &both)).await;
    assert_eq!(answer, "corrupt");
    assert_eq!(reads, [GATES, GATES, "agents"]);
}

#[tokio::test]
async fn the_witness_of_this_publication_decides_without_a_gate() {
    let agent = leased();
    let mutation = opening(&agent);
    let offer = |row, segmented| Offer {
        row,
        agent: &agent,
        segmented,
        observed: Some(OBSERVED),
        enabled: false,
        gates: vec![],
    };
    let stored = |state| row(&witness(&agent, &mutation, state));
    for (row, segmented, answer) in [
        (stored(State::Admitted), false, "staged"),
        (stored(State::Admitted), true, "unresolved"),
        (stored(State::Retired), false, "unresolved"),
        (doc! {FIELD: "damaged"}, false, "unresolved"),
        // The same revision with another effect is another operation.
        (row(&admitted(&agent)), false, "unresolved"),
    ] {
        assert_eq!(selected(offer(row, segmented)).await, (answer, vec![]));
    }
    // A published witness is replayed only with its stored publication.
    let (answer, reads) = selected(offer(stored(State::Published), true)).await;
    assert_eq!(answer, "unresolved");
    assert_eq!(reads, [PUBLICATIONS]);
}

#[tokio::test]
async fn an_earlier_witness_is_replaced_or_refused_but_never_forgotten() {
    let before = leased();
    let agent = later(&before);
    let earlier = opening(&before);
    let offer = |state, enabled, observed| Offer {
        row: row(&witness(&before, &earlier, state)),
        agent: &agent,
        segmented: false,
        observed,
        enabled,
        gates: vec![],
    };
    let gates = || vec![GATES.to_owned()];
    for (offer, expected) in [
        // A settled witness leaves the choice to the gates.
        (
            offer(State::Published, true, Some(OBSERVED)),
            ("ordinary", gates()),
        ),
        (
            offer(State::Published, false, Some(OBSERVED)),
            ("ordinary", vec![]),
        ),
        // A retired one refuses every end but its replacement.
        (
            offer(State::Retired, true, Some(OBSERVED)),
            ("unresolved", gates()),
        ),
        (offer(State::Retired, true, None), ("unresolved", vec![])),
        (
            offer(State::Retired, false, Some(OBSERVED)),
            ("unresolved", vec![]),
        ),
        (
            offer(State::Admitted, true, Some(OBSERVED)),
            ("unresolved", vec![]),
        ),
    ] {
        assert_eq!(selected(offer).await, expected);
    }
    // Another publication of the pending step is refused as well.
    let mut other = opening(&agent);
    other.agent_logs.clear();
    let retired = offer(State::Retired, true, Some(OBSERVED));
    assert_eq!(selected_for(retired, &other).await, ("unresolved", vec![]));
    let unmarked = Offer {
        row: doc! {},
        ..offer(State::Retired, true, Some(OBSERVED))
    };
    assert_eq!(selected_for(unmarked, &other).await, ("ordinary", vec![]));
}

#[tokio::test]
async fn only_the_recorded_event_proves_a_replay() {
    let agent = leased();
    let mut mutation = opening(&agent);
    let kind = SandboxEventKind::AgentStatusChanged {
        agent_id: agent.id.clone(),
        from: AgentStatus::Starting,
        to: AgentStatus::Ready,
    };
    let event = |seq, kind: &SandboxEventKind, at: &str| {
        let event = SandboxEvent {
            sandbox_id: agent.sandbox_id.clone(),
            seq,
            appended_at: at.into(),
            kind: kind.clone(),
        };
        event_document(&event).unwrap()
    };
    let at = mutation.appended_at.clone();
    let stored = event(4, &kind, &at);
    let mut damaged = stored.clone();
    damaged.insert("seq", 5_i64);
    for (seq, named, row, answer, reads) in [
        (None, false, None, "proved", 0),
        (Some(4), false, Some(&stored), "unresolved", 0),
        (None, true, Some(&stored), "unresolved", 0),
        (Some(4), true, Some(&stored), "proved", 1),
        (Some(4), true, None, "unresolved", 1),
        (Some(4), true, Some(&damaged), "corrupt", 1),
        (
            Some(4),
            true,
            Some(&event(4, &SandboxEventKind::Created, &at)),
            "unresolved",
            1,
        ),
        (
            Some(4),
            true,
            Some(&event(4, &kind, "2026-09-05T00:31:01Z")),
            "unresolved",
            1,
        ),
        (Some(4), true, Some(&event(5, &kind, &at)), "unresolved", 1),
    ] {
        let mut witness = witness(&agent, &mutation, State::Published);
        witness.sandbox_event_seq = seq;
        mutation.sandbox_event = named.then(|| kind.clone());
        let row = row.cloned();
        let peer = Peer::start(move |command| {
            command.get_str("find").ok()?;
            found(command, row.iter().cloned().collect())
        })
        .await;
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        let store = peer.store();
        let proof = require_sandbox_event(&store, &witness, &mutation, &mut scope).await;
        assert_eq!(proof.map_or_else(refusal, |()| "proved"), answer);
        let sent = peer.sent();
        assert_eq!(sent.len(), reads);
        for command in sent {
            assert_eq!(command.get_str("find").unwrap(), "sandbox_events");
            let id = event_id(&agent.sandbox_id, 4);
            assert_eq!(command.get_document("filter").unwrap(), &doc! {"_id": id});
        }
    }
}
