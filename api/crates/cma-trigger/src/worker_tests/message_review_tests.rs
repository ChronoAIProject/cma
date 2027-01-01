use layer2_core::sandbox::{FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord};
use layer2_core::trigger_domain::{
    Launch, LaunchReviewPlace, LaunchState, LaunchStore, LaunchWorkStep,
};
use layer2_core::{AgentId, LaunchId, SubjectId};

use super::fixtures_tests::{stamp, time, Harness};

fn change(harness: &Harness, agent: &AgentId, change: impl FnOnce(&mut FirstMessageRecord)) {
    harness.driver.mutate_agent(agent, |agent| {
        change(agent.conversation.first_message.as_mut().unwrap());
        agent.revision += 1;
    });
}

fn failure(minute: u64) -> FirstMessageFailure {
    FirstMessageFailure::new(
        "delivery_unclear",
        "Delivery is unclear",
        false,
        stamp(minute),
    )
    .unwrap()
}

/// A Launch that waits for the result of a message whose delivery is unclear.
async fn waiting() -> (Harness, AgentId) {
    let harness = Harness::pending();
    for minute in 1..=6 {
        harness.run(minute).await;
    }
    let agent = harness.launch().resolution.agent.id().unwrap().clone();
    change(&harness, &agent, |message| {
        message.fence_dispatch(1, 1, stamp(7)).unwrap();
        message.require_recovery(failure(7)).unwrap();
    });
    harness.run(7).await;
    assert!(harness.launch().awaits_message_result());
    assert!(!harness
        .worker
        .run_one(&harness.launch_id, time(8))
        .await
        .unwrap());
    (harness, agent)
}

async fn review(harness: &Harness, minute: u64) -> Launch {
    let next = harness
        .worker
        .review_first_messages(None, time(minute))
        .await
        .unwrap();
    assert_eq!(next, None);
    harness.launch()
}

#[tokio::test]
async fn an_arrived_message_continues_its_launch() {
    let (harness, agent) = waiting().await;
    let calls = harness.driver.calls().len();
    let before = harness.launch();
    assert_eq!(review(&harness, 9).await, before);

    change(&harness, &agent, |message| {
        message.mark_execution_observed(stamp(10)).unwrap();
    });
    let followed = review(&harness, 10).await;
    assert_eq!(
        followed.first_message,
        FirstMessageDelivery::ExecutionObserved
    );
    assert_eq!(followed.blocked_reason, None);
    assert_eq!(followed.work.step, LaunchWorkStep::Finish);
    // The regular job takes it from here, and another round changes nothing.
    assert_eq!(review(&harness, 11).await, followed);
    harness.run(11).await;
    assert_eq!(harness.launch().state, LaunchState::Ready);
    assert_eq!(harness.driver.calls().len(), calls);
}

#[tokio::test]
async fn a_failed_message_ends_its_launch() {
    let (harness, agent) = waiting().await;
    change(&harness, &agent, |message| {
        message.fail(failure(9)).unwrap();
    });
    let ended = review(&harness, 9).await;
    assert_eq!(ended.state, LaunchState::FailedTerminal);
    assert_eq!(ended.first_message, FirstMessageDelivery::Failed);
}

#[tokio::test]
async fn a_cancelled_launch_and_a_foreign_agent_change_nothing() {
    let (harness, agent) = waiting().await;
    change(&harness, &agent, |message| {
        message.mark_execution_observed(stamp(9)).unwrap();
    });
    let owner = harness.driver.agent_value(&agent).owner;
    harness.driver.mutate_agent(&agent, |agent| {
        agent.owner = SubjectId::new("another-owner");
    });
    let before = harness.launch();
    assert_eq!(review(&harness, 9).await, before);
    harness
        .driver
        .mutate_agent(&agent, |agent| agent.owner = owner);

    let mut cancelled = before;
    cancelled.cancel(stamp(10)).unwrap();
    harness.store.insert(cancelled.clone());
    assert_eq!(review(&harness, 11).await, cancelled);
}

#[tokio::test]
async fn a_cancellation_during_the_round_wins() {
    let (harness, agent) = waiting().await;
    change(&harness, &agent, |message| {
        message.mark_execution_observed(stamp(9)).unwrap();
    });
    harness
        .store
        .change_before_next_commit(|launch| launch.cancel(stamp(9)).unwrap());
    let kept = review(&harness, 9).await;
    assert_eq!(kept.state, LaunchState::Cancelled);
    assert_eq!(kept.first_message, FirstMessageDelivery::RecoveryRequired);
    assert_eq!(review(&harness, 10).await, kept);
}

#[tokio::test]
async fn a_change_that_comes_first_wins() {
    let (harness, agent) = waiting().await;
    change(&harness, &agent, |message| {
        message.mark_execution_observed(stamp(9)).unwrap();
    });
    harness
        .store
        .change_before_next_commit(|launch| launch.revision += 1);
    let kept = review(&harness, 9).await;
    assert!(kept.awaits_message_result());
    // The next round reads the changed Launch and follows then.
    assert_eq!(
        review(&harness, 10).await.first_message,
        FirstMessageDelivery::ExecutionObserved
    );
}

#[tokio::test]
async fn a_walk_passes_the_launches_that_still_wait() {
    let (harness, agent) = waiting().await;
    let last = harness.launch();
    for index in 0..40 {
        let mut other = last.clone();
        other.id = LaunchId(format!("lch_waiting_{index:02}"));
        other.work.ready_at = stamp(1);
        harness.store.insert(other);
    }
    // The other Launches wait for an Agent that cannot be read.
    for index in 0..40 {
        harness
            .store
            .forget_agent(&LaunchId(format!("lch_waiting_{index:02}")));
    }
    change(&harness, &agent, |message| {
        message.mark_execution_observed(stamp(9)).unwrap();
    });
    let mut place = None;
    for last in ["lch_waiting_15", "lch_waiting_31"] {
        place = harness
            .worker
            .review_first_messages(place, time(9))
            .await
            .unwrap();
        assert_eq!(
            place,
            Some(LaunchReviewPlace {
                ready_at: stamp(1),
                id: LaunchId(last.into()),
            })
        );
        assert!(harness.launch().awaits_message_result());
    }
    let end = harness
        .worker
        .review_first_messages(place, time(9))
        .await
        .unwrap();
    assert_eq!(end, None);
    assert!(!harness.launch().awaits_message_result());
    assert_eq!(
        harness
            .store
            .unclear_first_messages(None, 200)
            .await
            .unwrap()
            .len(),
        40
    );
}

/// Another waiting Launch that comes first in the walk. Its Agent never answers.
fn first(harness: &Harness, name: String) -> LaunchId {
    let id = LaunchId(name);
    let mut other = harness.launch();
    other.id = id.clone();
    other.work.ready_at = stamp(1);
    harness.store.insert(other);
    harness.store.forget_agent(&id);
    let agent = harness.store.stored(&id).resolution.agent;
    harness.driver.silence_agent(agent.id().unwrap().clone());
    id
}

#[tokio::test(start_paused = true)]
async fn a_slow_and_an_unusable_launch_hold_up_no_other_one() {
    let (harness, agent) = waiting().await;
    let silent = first(&harness, "lch_slow_1".into());
    let damaged = first(&harness, "lch_slow_2".into());
    harness.store.spoil(damaged.clone());
    let unread = first(&harness, "lch_slow_3".into());
    harness.store.silence(unread.clone());
    change(&harness, &agent, |message| {
        message.mark_execution_observed(stamp(9)).unwrap();
    });
    assert!(!review(&harness, 9).await.awaits_message_result());
    // They stay for the next walk.
    for id in [silent, damaged, unread] {
        assert!(harness.store.stored(&id).awaits_message_result());
    }
}

#[tokio::test(start_paused = true)]
async fn a_full_batch_of_slow_launches_ends_in_time_and_the_next_round_goes_on() {
    let (harness, agent) = waiting().await;
    for index in 0..16 {
        let id = first(&harness, format!("lch_slow_{index:02}"));
        if index % 2 == 0 {
            harness.store.silence(id);
        }
    }
    change(&harness, &agent, |message| {
        message.mark_execution_observed(stamp(9)).unwrap();
    });
    // The list is slow as well. It has its own time and takes none from the batch.
    harness.store.slow_list(std::time::Duration::from_secs(22));
    let started = tokio::time::Instant::now();
    let place = harness
        .worker
        .review_first_messages(None, time(9))
        .await
        .unwrap();
    assert_eq!(started.elapsed(), std::time::Duration::from_secs(22 + 40));
    assert_eq!(
        place,
        Some(LaunchReviewPlace {
            ready_at: stamp(1),
            id: LaunchId("lch_slow_15".into()),
        })
    );
    assert!(harness.launch().awaits_message_result());
    let end = harness
        .worker
        .review_first_messages(place, time(9))
        .await
        .unwrap();
    assert_eq!(end, None);
    assert!(!harness.launch().awaits_message_result());
}

#[tokio::test(start_paused = true)]
async fn a_list_that_never_ends_is_an_error_in_time() {
    let (harness, _) = waiting().await;
    harness
        .store
        .slow_list(std::time::Duration::from_secs(3600));
    let started = tokio::time::Instant::now();
    let round = harness.worker.review_first_messages(None, time(9)).await;
    assert!(matches!(
        round,
        Err(crate::worker::LaunchWorkerError::Store(_))
    ));
    assert_eq!(started.elapsed(), std::time::Duration::from_secs(30));
    assert!(harness.launch().awaits_message_result());
}
