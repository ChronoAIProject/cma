//! The captured rows and the fence of a capacity recovery.
use super::adoption_store::PeerLog;
use super::agent_log_events::every_event;
use super::agent_log_legacy_proof::{agent_at, FixtureReads};
use super::agent_output_generation::{complete, legacy, peer};
use super::mongo_peer::{found, Peer};
use super::pending_adoption::{sandbox, workspace, worktree};
use super::recovery_carrier_fixture;
use cma_core_store::{
    agent_capacity_recovery::{
        agent_fence::agent_envelope_filter,
        source::{rules::*, *},
    },
    agent_log_segments::{
        capture::CapturedFormat, transaction_scope::TransactionScope, TransactionLogError,
    },
};
use layer2_core::{
    ids::SandboxId,
    sandbox::{
        agent_capacity_recovery::CapacityRecoveryContext, store::SandboxStoreError, AgentLogKind,
    },
};
use mongodb::bson::{doc, Document};

fn conflict<T>(answer: &Result<T, TransactionLogError>) -> bool {
    matches!(
        answer,
        Err(TransactionLogError::Domain(SandboxStoreError::Conflict))
    )
}

#[test]
fn one_position_has_one_row() {
    assert_eq!(single_anchor(&[7]), Some(&7));
    assert_eq!(single_anchor::<u64>(&[]), None);
    assert_eq!(single_anchor(&[7, 8]), None);
}

#[test]
fn a_receipt_ends_with_two_rows() {
    let rows: Vec<_> = (0..4).map(terminal_rows).collect();
    assert_eq!(rows, [None, None, Some((0, 1)), Some((1, 2))]);
}

#[test]
fn only_a_status_change_has_a_new_status() {
    for (name, event) in every_event() {
        let expected = match &event {
            AgentLogKind::StatusChanged { from, to } => {
                assert_ne!(from, to, "the fixture tells both statuses apart");
                Some(*to)
            }
            _ => None,
        };
        assert_eq!(status_change(&event), expected, "{name}");
        assert_eq!(expected.is_some(), name == "StatusChanged");
    }
}

#[test]
fn only_a_failed_turn_names_its_turn() {
    for (name, event) in every_event() {
        let expected = match &event {
            AgentLogKind::TurnFailed { turn_sequence, .. } => Some(*turn_sequence),
            _ => None,
        };
        assert_eq!(failed_turn(&event), expected, "{name}");
        assert_eq!(expected.is_some(), name == "TurnFailed");
    }
}

#[tokio::test]
async fn a_sandbox_with_one_segmented_agent_uses_segments() {
    let legacy = doc! {"_id": "agt_fixture", "sandbox_id": "sbx_lifecycle", "document_schema_version": 1_i64};
    let mut segmented = legacy.clone();
    segmented.insert("agent_log_format", "segmented");
    let mut newer = legacy.clone();
    newer.insert("document_schema_version", 2_i64);
    let mut foreign = segmented.clone();
    foreign.insert("sandbox_id", "sbx_foreign");
    for (rows, uses) in [
        (vec![], Some(false)),
        (vec![segmented], Some(true)),
        (vec![newer], Some(true)),
        (vec![legacy], None),
        (vec![foreign], None),
    ] {
        let peer = Peer::start(move |command| found(command, rows.clone())).await;
        let store = PeerLog::new(&peer);
        let answer = sandbox_uses_segments(store.logs(), &SandboxId("sbx_lifecycle".into())).await;
        match uses {
            Some(uses) => assert_eq!(answer.unwrap(), uses),
            None => assert!(matches!(
                answer,
                Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
            )),
        }
        let sent = peer.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].get_str("find").ok(), Some("agents"));
        assert_eq!(
            sent[0].get_document("filter").ok(),
            Some(&doc! {
                "sandbox_id": "sbx_lifecycle",
                "$or": [
                    {"agent_log_format": {"$exists": true}},
                    {"document_schema_version": {"$ne": 1_i64}},
                ],
            })
        );
    }
}

#[tokio::test]
async fn a_segmented_log_needs_an_exclusive_scope() {
    let peer = peer(complete()).await;
    let store = PeerLog::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let refused = capture_segmented(store.logs(), &agent_at(1), &mut session).await;
    assert!(
        matches!(refused, Err(TransactionLogError::Domain(SandboxStoreError::Unavailable(text)))
            if text.contains("exclusive transaction scope"))
    );

    let peer = super::agent_output_generation::peer(vec![("agents", legacy(4))]).await;
    let store = PeerLog::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let none = capture_segmented(store.logs(), &agent_at(4), &mut session).await;
    assert!(none.unwrap().is_none());
    let changed = capture_segmented(store.logs(), &agent_at(5), &mut session).await;
    assert!(conflict(&changed));
}

#[tokio::test]
async fn a_scope_captures_only_a_segmented_log() {
    let segmented = peer(complete()).await;
    let store = PeerLog::new(&segmented);
    let mut session = segmented.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let captured = capture_segmented_scoped(store.logs(), &agent_at(1), &mut scope).await;
    let captured = captured.unwrap().unwrap();
    assert_eq!(captured.format(), CapturedFormat::Segmented);
    assert_eq!(captured.through(), 1);

    let legacy = peer(vec![("agents", legacy(4))]).await;
    let store = PeerLog::new(&legacy);
    let mut session = legacy.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let none = capture_segmented_scoped(store.logs(), &agent_at(4), &mut scope).await;
    assert!(none.unwrap().is_none());
    let changed = capture_segmented_scoped(store.logs(), &agent_at(5), &mut scope).await;
    assert!(conflict(&changed));
}

/// Every reader names an Agent that has no row, before it is compared.
#[tokio::test]
async fn a_missing_agent_is_not_found() {
    fn missing<T>(answer: Result<T, TransactionLogError>) -> bool {
        matches!(
            answer,
            Err(TransactionLogError::Domain(SandboxStoreError::NotFound))
        )
    }
    let peer = Peer::start(|command: &Document| {
        command.get_str("find").ok()?;
        found(command, vec![])
    })
    .await;
    let (store, agent) = (PeerLog::new(&peer), agent_at(4));
    let mut session = peer.client.start_session().await.unwrap();
    assert!(missing(
        capture_segmented(store.logs(), &agent, &mut session).await
    ));
    assert!(missing(
        fence_filter(store.logs(), &agent, &mut session).await
    ));
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    assert!(missing(
        capture_segmented_scoped(store.logs(), &agent, &mut scope).await
    ));
    assert!(missing(
        fence_filter_scoped(store.logs(), &agent, &mut scope).await
    ));
}

/// The creation row is the only captured row. It is no failure, and no other position has a row.
#[tokio::test]
async fn a_recovery_starts_only_from_one_captured_failure() {
    let agent = agent_at(1);
    let (sandbox, workspace, worktree) = (sandbox(), workspace(), worktree(&agent));
    let peer = peer(complete()).await;
    let store = PeerLog::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let captured = capture_segmented_scoped(store.logs(), &agent, &mut scope).await;
    let captured = captured.unwrap().unwrap();
    let context = CapacityRecoveryContext {
        agent: &agent,
        sandbox: &sandbox,
        workspace: &workspace,
        worktree: &worktree,
    };
    let mut request = recovery_carrier_fixture::work().request;
    request.failure_seq = 1;
    let creation = recovery_plan(store.logs(), &context, &captured, &request, &mut scope).await;
    assert!(conflict(&creation), "the creation row is no failure");
}

#[tokio::test]
async fn only_the_unchanged_agent_is_fenced() {
    let row = legacy(4);
    let expected = agent_envelope_filter(&agent_at(4), &row).unwrap();
    let filter = envelope_filter::<FixtureReads>(&agent_at(4), &row);
    assert_eq!(filter, Ok(expected.clone()));
    assert_eq!(
        envelope_filter::<FixtureReads>(&agent_at(5), &row),
        Err(SandboxStoreError::Conflict)
    );

    let peer = peer(vec![("agents", row)]).await;
    let store = PeerLog::new(&peer);
    let mut session = peer.client.start_session().await.unwrap();
    let read = fence_filter(store.logs(), &agent_at(4), &mut session).await;
    assert_eq!(read.unwrap(), expected);
    assert!(conflict(
        &fence_filter(store.logs(), &agent_at(5), &mut session).await
    ));
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let read = fence_filter_scoped(store.logs(), &agent_at(4), &mut scope).await;
    assert_eq!(read.unwrap(), expected);
    assert!(conflict(
        &fence_filter_scoped(store.logs(), &agent_at(5), &mut scope).await
    ));
}

#[tokio::test]
async fn a_fence_moves_exactly_one_agent() {
    for (matched, moved) in [(1_i32, true), (0, false), (2, false)] {
        let peer = Peer::start(move |command: &Document| {
            if command.contains_key("update") {
                return Some(doc! {"ok": 1, "n": matched, "nModified": matched});
            }
            found(command, vec![legacy(4)])
        })
        .await;
        let store = PeerLog::new(&peer);
        let mut session = peer.client.start_session().await.unwrap();
        let fenced = fence_agent(store.logs(), &agent_at(4), "one_fence", &mut session).await;
        assert_eq!((fenced.is_ok(), conflict(&fenced)), (moved, !moved));
        let sent = peer.sent();
        assert_eq!(sent.len(), 2);
        let update = sent[1].get_array("updates").unwrap()[0]
            .as_document()
            .unwrap();
        let filter = agent_envelope_filter(&agent_at(4), &legacy(4)).unwrap();
        assert_eq!(update.get_document("q").ok(), Some(&filter));
        assert_eq!(
            update.get_document("u").ok(),
            Some(&doc! {"$inc": {"one_fence": 1_i64}})
        );
    }
}
