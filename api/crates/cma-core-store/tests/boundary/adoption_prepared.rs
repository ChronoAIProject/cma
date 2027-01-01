//! A staged log is published only with its unchanged witness, and the witness names the event.
use super::adoption_store::{leased, refusal, PeerLog};
use super::adoption_witness::{admitted, in_state};
use super::mongo_peer::{found, Peer};
use super::pending_adoption::{opened, publication};
use cma_core_store::{
    agent_log_segments::transaction_scope::TransactionScope,
    agent_worker_transaction::{
        adoption_witness::{State, Witness, FIELD},
        pending_adoption::prepared::{bind_event, capture_source, event_agent, hold_witness},
    },
};
use layer2_core::sandbox::{AgentStatus, SandboxEvent, SandboxEventKind};
use mongodb::bson::{doc, Document};

#[test]
fn a_publication_holds_its_witness_and_marks_it() {
    let witness = admitted(&leased());
    let (mut filter, mut fields) = (doc! {"revision": 7}, doc! {"last_seq": 9});
    hold_witness(&witness, &mut filter, &mut fields)
        .ok()
        .unwrap();
    let stored = witness.document().ok().unwrap();
    let held = doc! {
        "revision": 7, FIELD: stored.clone(), "$expr": witness.lease_server_expression(),
    };
    assert_eq!(filter, held);
    let mut published = stored;
    published.insert("state", "published");
    assert_eq!(fields, doc! {"last_seq": 9, FIELD: published});
    for state in [State::Published, State::Retired] {
        let wrong = in_state(&witness, state);
        let (mut filter, mut fields) = (doc! {}, doc! {});
        assert_eq!(
            refusal(hold_witness(&wrong, &mut filter, &mut fields).unwrap_err()),
            "unresolved"
        );
        assert!(filter.is_empty() && fields.is_empty());
    }
}

#[test]
fn only_a_status_change_names_its_agent() {
    let mut named = 0;
    for (name, kind) in super::sandbox_events::every_event() {
        let agent = event_agent(&kind).map(|agent| agent.as_str().to_owned());
        let expected = match &kind {
            SandboxEventKind::AgentStatusChanged { agent_id, .. } => {
                named += 1;
                Some(agent_id.as_str().to_owned())
            }
            _ => None,
        };
        assert_eq!(agent, expected, "{name}");
    }
    assert_eq!(named, 1);
}

async fn bound(kind: SandboxEventKind, matched: i32) -> (&'static str, Vec<Document>) {
    let agent = leased();
    let peer = Peer::start(move |command| {
        command.get_str("update").ok()?;
        Some(doc! {"ok": 1, "n": matched, "nModified": matched})
    })
    .await;
    let mut session = peer.client.start_session().await.unwrap();
    let event = SandboxEvent {
        sandbox_id: agent.sandbox_id.clone(),
        seq: 4,
        appended_at: "2026-09-05T00:31:00Z".into(),
        kind,
    };
    let answer = bind_event(&admitted(&agent), &peer.store(), &event, &mut session).await;
    (answer.map_or_else(refusal, |()| "bound"), peer.sent())
}

#[tokio::test]
async fn the_event_is_bound_to_the_one_published_witness() {
    let agent = leased();
    let change = SandboxEventKind::AgentStatusChanged {
        agent_id: agent.id.clone(),
        from: AgentStatus::Starting,
        to: AgentStatus::Ready,
    };
    let published = in_state(&admitted(&agent), State::Published);
    let mut recorded = published.clone();
    recorded.sandbox_event_seq = Some(4);
    let stored = |witness: &Witness| witness.document().ok().unwrap();
    for (matched, expected) in [(1, "bound"), (0, "unresolved")] {
        let (answer, sent) = bound(change.clone(), matched).await;
        assert_eq!(answer, expected);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].get_str("update").unwrap(), "agents");
        assert!(sent[0].contains_key("lsid"));
        let written = sent[0].get_array("updates").unwrap()[0].as_document();
        let written = written.unwrap();
        assert_eq!(
            written.get_document("q").unwrap(),
            &doc! {"_id": agent.id.as_str(), FIELD: stored(&published)}
        );
        assert_eq!(
            written.get_document("u").unwrap(),
            &doc! {"$set": {FIELD: stored(&recorded)}}
        );
    }
    let (answer, sent) = bound(SandboxEventKind::Created, 1).await;
    assert_eq!(answer, "unresolved");
    assert!(sent.is_empty());
}

#[tokio::test]
async fn a_changed_witness_or_source_captures_nothing() {
    let agent = leased();
    let mutation = publication(&agent, opened(AgentStatus::Starting, AgentStatus::Ready));
    // The fixture witness belongs to another operation of the same Agent.
    let witness = admitted(&agent);
    let row = |state| doc! {FIELD: in_state(&witness, state).document().ok().unwrap()};
    for (row, answer) in [
        (doc! {}, "unresolved"),
        (doc! {FIELD: "damaged"}, "unresolved"),
        (row(State::Retired), "unresolved"),
        (row(State::Published), "unresolved"),
        (row(State::Admitted), "unresolved"),
    ] {
        let peer = Peer::start(|command| found(command, vec![])).await;
        let log = PeerLog::new(&peer);
        let mut session = peer.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        peer.sent();
        let store = log.adoption(true);
        let captured = capture_source(&witness, &store, &row, &agent, &mutation, &mut scope).await;
        assert_eq!(captured.map_or_else(refusal, |_| "captured"), answer);
        assert!(peer.sent().is_empty());
    }
}
