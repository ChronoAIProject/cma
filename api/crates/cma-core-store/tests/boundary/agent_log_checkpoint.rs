use super::{
    agent_log_capture::Scope,
    agent_log_conversation::{
        answer, checkpoint, conversing, done, holding, in_segments, installed, mutation, row,
        turn_completed, with_proof, work, PUBLISHED, TURN, UPDATE,
    },
    agent_log_legacy_proof::{FixtureReads, LentStore},
    retained_decisions::sandbox,
};
use cma_core_store::agent_log_segments::conversation::{
    checkpoint::{apply, prefix_refusal, rules, rules::*, Authority, CheckpointWork},
    conversation_logs,
    rules::Source,
};
use cma_core_store::{
    compared::rules::Compared, conversation_capacity_prefix::PrefixPersistenceError,
};
use layer2_core::sandbox::{
    store::{
        AgentConversationMutation, AgentMessageCheckpoint, AgentReopenGuard, SandboxMutationGuard,
        SandboxStoreError,
    },
    AgentStatus,
};
use mongodb::bson::{deserialize_from_document, doc, Document};

/// The value that was read before, in every comparison of this file.
const READ: u8 = 7;

fn same_as(actual: &u8) -> Compared<'_, u8, u8, fn(&u8, &u8) -> bool> {
    Compared {
        actual,
        expected: &READ,
        equal: u8::eq,
    }
}

const STATUSES: [AgentStatus; 11] = [
    AgentStatus::Starting,
    AgentStatus::Ready,
    AgentStatus::Working,
    AgentStatus::WaitingApproval,
    AgentStatus::Paused,
    AgentStatus::Stopping,
    AgentStatus::Stopped,
    AgentStatus::Restarting,
    AgentStatus::Deleting,
    AgentStatus::Failed,
    AgentStatus::Deleted,
];

const EARLIER: &str = "93111111-1111-4111-8111-111111111111";

const AUTHORITIES: [rules::Authority<u8, u8>; 5] = [
    rules::Authority::Live,
    rules::Authority::StaleTurn,
    rules::Authority::TurnPolicy,
    rules::Authority::Reopen(1),
    rules::Authority::Capacity(1),
];

#[test]
fn each_authority_has_its_own_plan() {
    let plans = AUTHORITIES.map(|authority| {
        let plan = authority_plan(&authority);
        (plan.replays, plan.settles_commands, plan.writes_after)
    });
    let expected = [
        (true, true, false),
        (false, true, false),
        (false, false, false),
        (false, false, true),
        (true, false, true),
    ];
    assert_eq!(plans, expected);
    let settled = AUTHORITIES.map(|authority| settles_turn(&authority, true));
    assert_eq!(settled, [true, true, false, false, false]);
    assert!(AUTHORITIES
        .iter()
        .all(|authority| !settles_turn(authority, false)));
}

#[test]
fn only_the_live_recorder_lends_its_row() {
    let sources = AUTHORITIES.map(|authority| match authority_source(&authority, 7) {
        Source::Live(row) => format!("live {row}"),
        Source::StaleTurn => "stale turn".into(),
        Source::TurnPolicy => "turn policy".into(),
        Source::Checkpoint => "checkpoint".into(),
        Source::Conversation => "conversation".into(),
    });
    let expected = [
        "live 7",
        "stale turn",
        "turn policy",
        "checkpoint",
        "checkpoint",
    ];
    assert_eq!(sources, expected);
}

#[test]
fn a_checkpoint_needs_the_present_runtime() {
    let open = |reopening, stored: u8, status, generations: (Option<u64>, Option<u64>)| {
        checkpoint_open(
            reopening,
            CurrentAgent {
                agent: same_as(&stored),
                status,
                stored_generation: generations.0,
                generation: generations.1,
            },
        )
    };
    // A reopening asks only for the exact Agent.
    for status in STATUSES {
        assert!(open(true, READ, status, (Some(9), None)), "{status:?}");
        assert!(!open(true, 0, status, (None, None)), "{status:?}");
        let current = status != AgentStatus::Restarting;
        assert_eq!(open(false, 0, status, (Some(3), Some(3))), current);
    }
    for (generations, current) in [
        ((None, None), true),
        ((None, Some(3)), true),
        ((Some(3), Some(3)), true),
        ((Some(2), Some(3)), true),
        ((Some(4), Some(3)), false),
        // A stored generation is later than none at all.
        ((Some(0), None), false),
    ] {
        let found = open(false, READ, AgentStatus::Ready, generations);
        assert_eq!(found, current, "{generations:?}");
    }
}

#[test]
fn only_a_quiet_checkpoint_moves_its_anchor() {
    let moves = |mutation, moved: Option<&u8>| reanchors(mutation, moved, &READ, u8::eq);
    assert!(moves(false, Some(&READ)));
    for (mutation, moved) in [
        (false, Some(&0)),
        (false, None),
        (true, Some(&READ)),
        (true, Some(&0)),
        (true, None),
    ] {
        assert!(!moves(mutation, moved), "{mutation} {moved:?}");
    }
}

#[test]
fn a_checkpoint_follows_what_was_read() {
    let unchanged = |agent: u8, checkpoint: u8, status| {
        checkpoint_unchanged(same_as(&agent), same_as(&checkpoint), status)
    };
    for status in STATUSES {
        assert_eq!(unchanged(READ, READ, status), status.is_live());
        assert!(!unchanged(0, READ, status), "{status:?}");
        assert!(!unchanged(READ, 0, status), "{status:?}");
    }
}

#[test]
fn a_checkpoint_of_another_agent_is_refused() {
    assert!(updates_own_agent("agt_1", "agt_1"));
    for other in ["agt_2", "agt_", "agt_11", "AGT_1", ""] {
        assert!(!updates_own_agent(other, "agt_1"), "{other}");
    }
}

#[test]
fn a_quiet_checkpoint_changes_no_log() {
    let work = |mutation, projected: u8, appended, closes_turn| {
        describes_work(CheckpointedWork {
            mutation,
            checkpoint: same_as(&projected),
            appended,
            closes_turn,
        })
    };
    assert!(work(false, READ, 0, false));
    assert!(!work(false, READ, 1, false));
    assert!(!work(false, READ, usize::MAX, false));
    assert!(!work(false, READ, 0, true));
    assert!(work(true, READ, 1, true));
    assert!(work(true, READ, 0, false));
    assert!(!work(true, 0, 1, false));
    assert!(!work(false, 0, 0, false));
}

#[test]
fn a_checkpoint_is_written_once() {
    use CheckpointWrite::{AfterPublication, Installed, OnReadRow};
    assert_eq!(checkpoint_write(false, false), OnReadRow);
    assert_eq!(checkpoint_write(false, true), OnReadRow);
    assert_eq!(checkpoint_write(true, true), AfterPublication);
    assert_eq!(checkpoint_write(true, false), Installed);
}

#[test]
fn a_turn_is_settled_once() {
    let again = AUTHORITIES.map(|authority| {
        assert!(settles_once(&authority, true));
        settles_once(&authority, false)
    });
    assert_eq!(again, [true, false, false, true, true]);
}

/// Every lent work only names itself, in the order in which it is asked for.
pub(super) fn checkpoint_work(store: &LentStore) -> CheckpointWork<'_, LentStore, FixtureReads> {
    CheckpointWork {
        publication: work(store),
        fence_reopened: |store, _, _, _| done(store, "reopened"),
        settle_closed_turn: |store, _, completed, _, _| {
            done(
                store,
                match completed {
                    Some(turn) => {
                        assert_eq!(turn, TURN);
                        "completed turn"
                    }
                    None => "closed turn",
                },
            )
        },
    }
}

/// Store `next` on this row, and return the answer, the lent work and whether a publication was made.
async fn stored(
    authority: &Authority,
    row: Document,
    previous: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
    mutation: Option<&AgentConversationMutation>,
) -> (&'static str, Vec<&'static str>, bool) {
    let (store, server) = LentStore::played(true).await;
    let legacy = !row.contains_key("agent_log_format");
    let row = if legacy {
        with_proof(row, &server)
    } else {
        row
    };
    let (answer, mut effects, published) =
        stored_on(&store, authority, row, previous, next, mutation).await;
    // A publication is named by the checkpoint that it installs.
    if effects.starts_with(&PUBLISHED) {
        effects.splice(..PUBLISHED.len(), [installed(&server)]);
    }
    (answer, effects, published)
}

async fn stored_on(
    store: &LentStore,
    authority: &Authority,
    row: Document,
    previous: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
    mutation: Option<&AgentConversationMutation>,
) -> (&'static str, Vec<&'static str>, bool) {
    let mut scope = Scope::with_row(store, Some(row)).await;
    let current = conversing(4);
    let result = apply(
        &checkpoint_work(store),
        (&current, None),
        previous,
        next,
        mutation,
        authority,
        &mut scope,
    )
    .await;
    let published = matches!(&result, Ok((_, Some(_))));
    if let Ok((outcome, _)) = &result {
        assert_eq!(outcome, &next.outcome);
    }
    (answer(result), store.effects(), published)
}

/// One entry after the fourth, with the checkpoint that describes it.
pub(super) fn publication(
    closes_turn: bool,
) -> (AgentConversationMutation, AgentMessageCheckpoint) {
    let mut agent = conversing(5);
    if closes_turn {
        agent.conversation.active_turn = None;
    }
    let change = mutation(agent, vec![turn_completed()]);
    let mut next = checkpoint(&change.agent, UPDATE);
    next.outcome.appended = conversation_logs(&change).unwrap();
    next.outcome.turn_closed = closes_turn;
    (change, next)
}

#[tokio::test]
async fn a_checkpoint_is_stored_with_its_publication() {
    let (open, open_next) = publication(false);
    let (closed, closed_next) = publication(true);
    for (authority, change, next, effects) in [
        (Authority::Live, &open, &open_next, &["live"][..]),
        (
            Authority::Live,
            &closed,
            &closed_next,
            &["live", "completed turn"],
        ),
        (
            Authority::StaleTurn,
            &closed,
            &closed_next,
            &["settlement", "completed turn"],
        ),
        // The turn policy settles its own command.
        (
            Authority::TurnPolicy,
            &closed,
            &closed_next,
            &["settlement"],
        ),
    ] {
        let expected = ("stored", effects.to_vec(), true);
        assert_eq!(
            stored(&authority, row(4), None, next, Some(change)).await,
            expected
        );
    }
}

#[tokio::test]
async fn a_checkpoint_without_a_publication_is_written_on_the_read_row() {
    let next = checkpoint(&conversing(4), UPDATE);
    let written = ("stored", vec!["source", "checkpoint"], false);
    let answer = stored(&Authority::Live, row(4), None, &next, None).await;
    assert_eq!(answer, written);

    // It may not claim an entry or the end of the turn.
    let (_, claims) = publication(true);
    let mut closes = next.clone();
    closes.outcome.turn_closed = true;
    let mut appends = next.clone();
    appends.outcome.appended = claims.outcome.appended.clone();
    for refused in [&closes, &appends, &claims] {
        let answer = stored(&Authority::Live, row(4), None, refused, None).await;
        assert_eq!(answer, ("conflict", vec![], false));
    }
}

#[tokio::test]
async fn a_stored_update_is_acknowledged_without_a_publication() {
    let (mut change, _) = publication(false);
    let mut next = checkpoint(&conversing(4), UPDATE);
    let held = holding(row(4), &next);
    let fenced = ("stored", vec!["source", "replay fence"], false);
    let live = stored(&Authority::Live, held.clone(), Some(&next), &next, None).await;
    assert_eq!(live, fenced);
    // The settlements have no replay, and their callers refuse the missing publication.
    for authority in [Authority::StaleTurn, Authority::TurnPolicy] {
        let again = stored(&authority, held.clone(), Some(&next), &next, None).await;
        assert_eq!(again, ("stored", vec![], false));
    }
    // A repeated publication is acknowledged while its turn goes on, and for no other turn.
    next.after_seq = 5;
    let again = stored(&Authority::Live, held.clone(), None, &next, Some(&change)).await;
    assert_eq!(again, fenced);
    change.agent.conversation.active_turn = Some(TURN + 1);
    let other = stored(&Authority::Live, held, None, &next, Some(&change)).await;
    assert_eq!(other, ("conflict", vec![], false));
}

#[tokio::test]
async fn a_replayed_publication_on_segments_needs_its_receipt() {
    let (mut change, mut next) = publication(false);
    // The caller repeats the update after the row has already moved to its result.
    change.agent = conversing(4);
    change.expected_last_seq = 3;
    next.after_seq = 4;
    next.outcome.appended = conversation_logs(&change).unwrap();
    let legacy = holding(row(4), &next);
    let fence = vec!["source", "replay fence"];
    let answer = stored(&Authority::Live, legacy.clone(), None, &next, Some(&change)).await;
    assert_eq!(answer, ("stored", fence.clone(), false));
    let segmented = in_segments(legacy);
    // The receipt is asked for, and this server does not answer. That is no missing receipt.
    let store = LentStore::new(true).await;
    let repeated = Some(&change);
    let answer = stored_on(&store, &Authority::Live, segmented, None, &next, repeated).await;
    assert_eq!(answer, ("unavailable", fence, false));
}

#[tokio::test]
async fn a_checkpoint_refuses_an_agent_that_moved_on() {
    let refused = ("conflict", vec![], false);
    let next = checkpoint(&conversing(4), UPDATE);
    let earlier = checkpoint(&conversing(4), EARLIER);
    let mut superseding = earlier.clone();
    superseding.runtime_generation = 5;
    let mut restarting = row(4);
    restarting.insert("restarting", true);
    for (row, previous) in [
        (row(5), None),
        (restarting, None),
        (holding(row(4), &superseding), Some(&superseding)),
        // The caller read another checkpoint than the stored one.
        (holding(row(4), &earlier), None),
        (row(4), Some(&earlier)),
    ] {
        let answer = stored(&Authority::Live, row, previous, &next, None).await;
        assert_eq!(answer, refused);
    }
}

#[tokio::test]
async fn a_held_message_moves_to_the_present_head() {
    let mut held = checkpoint(&conversing(3), UPDATE);
    held.assembly = deserialize_from_document(doc! {
        "message_id": null, "content": "held", "prompt_evidence": false,
        "live_message": null, "live_thought": null,
    })
    .unwrap();
    let next = held.reanchored(&conversing(4)).unwrap();
    let row = holding(row(4), &held);
    let effects = vec!["source", "replay fence", "source", "checkpoint"];
    let answer = stored(&Authority::Live, row, Some(&held), &next, None).await;
    assert_eq!(answer, ("stored", effects, false));
}

#[tokio::test]
async fn a_reopening_fences_exactly_the_agent_that_it_read() {
    let guard = AgentReopenGuard {
        sandbox: SandboxMutationGuard::capture(&sandbox()),
        agent_fence: 1,
        native_conversation_id: "another-conversation".into(),
        runtime_generation: 4,
        owner_restart: None,
    };
    let authority = Authority::Reopen(Box::new(guard));
    let next = checkpoint(&conversing(4), UPDATE);
    let moved = stored(&authority, row(5), None, &next, None).await;
    assert_eq!(moved, ("conflict", vec![], false));
    // The same Agent is fenced first, and then this guard does not fit it.
    let foreign = stored(&authority, row(4), None, &next, None).await;
    assert_eq!(foreign, ("conflict", vec!["reopened"], false));
}

#[test]
fn a_refused_prefix_keeps_its_kind() {
    let driver = || mongodb::error::Error::custom("unreadable");
    assert_eq!(
        answer::<()>(Err(prefix_refusal(
            PrefixPersistenceError::Driver(driver())
        ))),
        "driver"
    );
    let conflict = PrefixPersistenceError::Domain(SandboxStoreError::Conflict);
    assert_eq!(answer::<()>(Err(prefix_refusal(conflict))), "conflict");
}
