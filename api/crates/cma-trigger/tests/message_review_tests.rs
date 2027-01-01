use cma_trigger::launch_store_due::unclear_message_filter;
use cma_trigger::message_review_rules::{
    follow_message, walk_goes_on, MessageReview, RecordedDelivery,
};
use layer2_core::trigger_domain::LaunchReviewPlace;
use layer2_core::LaunchId;
use mongodb::bson::doc;

fn review(delivery: RecordedDelivery) -> MessageReview<'static> {
    MessageReview {
        launch_owner: "person",
        agent_owner: "person",
        launch_agent: "agent-a",
        agent: "agent-a",
        seen: 1,
        recorded: 1,
        delivery,
    }
}

#[test]
fn a_launch_follows_only_a_recorded_message_result() {
    for (delivery, same, newer) in [
        (RecordedDelivery::Queued, false, true),
        (RecordedDelivery::DispatchFenced, false, true),
        (RecordedDelivery::WriteConfirmed, false, true),
        (RecordedDelivery::ExecutionObserved, true, true),
        (RecordedDelivery::Completed, true, true),
        (RecordedDelivery::Failed, true, true),
        (RecordedDelivery::RecoveryRequired, false, false),
    ] {
        let mut review = review(delivery);
        assert_eq!(follow_message(review), same, "{delivery:?}");
        review.recorded = 2;
        assert_eq!(follow_message(review), newer, "{delivery:?}");
        review.recorded = 0;
        assert!(!follow_message(review), "{delivery:?}");
    }
}

#[test]
fn a_launch_follows_only_its_own_agent_and_owner() {
    let own = review(RecordedDelivery::Completed);
    assert!(follow_message(own));
    assert!(!follow_message(MessageReview {
        agent_owner: "someone",
        ..own
    }));
    assert!(!follow_message(MessageReview {
        agent: "agent-b",
        ..own
    }));
}

#[test]
fn a_walk_goes_on_only_after_a_full_batch() {
    assert!(!walk_goes_on(0, 16));
    assert!(!walk_goes_on(15, 16));
    assert!(walk_goes_on(16, 16));
}

#[test]
fn first_message_delivery_preserves_every_layer_two_state() {
    use layer2_core::sandbox::FirstMessageDelivery as Source;

    for (state, expected) in [
        (Source::Queued, RecordedDelivery::Queued),
        (Source::DispatchFenced, RecordedDelivery::DispatchFenced),
        (Source::WriteConfirmed, RecordedDelivery::WriteConfirmed),
        (
            Source::ExecutionObserved,
            RecordedDelivery::ExecutionObserved,
        ),
        (Source::Completed, RecordedDelivery::Completed),
        (Source::Failed, RecordedDelivery::Failed),
        (Source::RecoveryRequired, RecordedDelivery::RecoveryRequired),
    ] {
        assert_eq!(RecordedDelivery::from(state), expected, "{state:?}");
    }
}

#[test]
fn the_filter_names_only_unclear_messages_and_walks_on() {
    let text = doc! { "$type": "string", "$not": { "$type": "array" } };
    let start = doc! {
        "blocked_reason": { "type": "recovery_required" },
        "blocked_reason.type": "recovery_required",
        "work_step": { "$in": ["deliver_first_message", "wait_for_first_message"] },
        "work_lease_expires_at": { "$eq": mongodb::bson::Bson::Null, "$not": { "$type": "array" } },
        "owner": text.clone(),
        "_id": text.clone(),
    };
    let mut first = start.clone();
    first.insert("work_ready_at", text.clone());
    assert_eq!(unclear_message_filter(None), first);
    let mut next = start;
    next.insert(
        "$or",
        [
            doc! { "work_ready_at": { "$gt": "2026-09-05T00:00:00Z" } },
            doc! { "_id": { "$gt": "lch_7" } },
        ],
    );
    let mut later = text;
    later.insert("$gte", "2026-09-05T00:00:00Z");
    next.insert("work_ready_at", later);
    assert_eq!(
        unclear_message_filter(Some(&LaunchReviewPlace {
            ready_at: "2026-09-05T00:00:00Z".into(),
            id: LaunchId("lch_7".into()),
        })),
        next
    );
}
