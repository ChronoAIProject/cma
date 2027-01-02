use cma_conversation_service::{scheduler_pickup, ReconcileSchedule};
use layer2_core::{ids::AgentCommandId, sandbox::agent_io::ScheduledAgentCommand};
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    time::Duration,
};
use tokio::time::Instant;

fn command(id: &str) -> ScheduledAgentCommand {
    ScheduledAgentCommand {
        id: AgentCommandId(id.into()),
        interrupt: false,
        pending_interrupt: None,
        turn_wait_agent: None,
        dispatched: false,
        reconcile_current: false,
        streaming_progress: false,
    }
}

#[test]
fn control_capacity_preserves_ordinary_room_and_half_limit() {
    assert!(scheduler_pickup::control_capacity(4, 5, None));
    assert!(!scheduler_pickup::control_capacity(5, 5, None));
    assert!(scheduler_pickup::control_capacity(5, 5, Some(1)));
    assert!(!scheduler_pickup::control_capacity(5, 5, Some(2)));
    assert!(scheduler_pickup::control_capacity(8, 8, Some(3)));
    assert!(!scheduler_pickup::control_capacity(8, 8, Some(4)));
    assert!(!scheduler_pickup::control_capacity(0, 0, Some(0)));
}

#[test]
fn dedicated_pickup_only_uses_an_idle_control_lane() {
    let empty = VecDeque::new();
    assert!(!scheduler_pickup::can_poll_controls(false, &empty, || {
        panic!("capacity refusal must not inspect pickup tasks")
    }));
    let mut interrupt = command("interrupt");
    interrupt.interrupt = true;
    let queued = VecDeque::from([command("ordinary"), interrupt]);
    assert!(!scheduler_pickup::can_poll_controls(true, &queued, || {
        panic!("an already queued interrupt makes another pickup unnecessary")
    }));
    assert!(!scheduler_pickup::can_poll_controls(true, &empty, || true));
    assert!(scheduler_pickup::can_poll_controls(true, &empty, || false));
}

#[test]
fn coordinated_pickup_requires_and_keeps_the_current_owners() {
    use scheduler_pickup::PickupOwnerScope;

    assert_eq!(
        scheduler_pickup::pickup_owner_scope::<u64>(None),
        PickupOwnerScope::Unscoped
    );
    assert_eq!(
        scheduler_pickup::pickup_owner_scope(Some(Ok(vec![17, 31]))),
        PickupOwnerScope::Current(vec![17, 31])
    );
    assert_eq!(
        scheduler_pickup::pickup_owner_scope::<u64>(Some(Err(()))),
        PickupOwnerScope::Unavailable
    );
    assert_eq!(
        scheduler_pickup::pickup_owner_scope::<u64>(Some(Ok(Vec::new()))),
        PickupOwnerScope::Unavailable
    );
}

#[tokio::test(start_paused = true)]
async fn enqueue_preserves_page_order_and_the_original_queue_snapshot() {
    let now = Instant::now();
    let mut queued = VecDeque::from([command("queued")]);
    let in_flight = BTreeSet::from([AgentCommandId("active".into())]);
    let not_before = HashMap::from([
        (
            AgentCommandId("held".into()),
            (now + Duration::from_nanos(1), None),
        ),
        (AgentCommandId("equal".into()), (now, None)),
        (
            AgentCommandId("past".into()),
            (now - Duration::from_nanos(1), None),
        ),
    ]);
    let mut reconciliation = ReconcileSchedule::new(true);
    let mut folded = command("folded");
    folded.dispatched = true;
    folded.reconcile_current = true;
    reconciliation.succeeded(&folded.id, now);
    let mut no_lookup = command("undispatched");
    no_lookup.reconcile_current = true;
    reconciliation.succeeded(&no_lookup.id, now);
    let mut no_hint = command("no-hint");
    no_hint.dispatched = true;
    reconciliation.succeeded(&no_hint.id, now);
    let mut streaming = command("streaming");
    streaming.dispatched = true;
    streaming.streaming_progress = true;
    reconciliation.succeeded(&streaming.id, now);

    let mut skipped = 0;
    scheduler_pickup::enqueue(
        &mut queued,
        vec![
            command("queued"),
            command("active"),
            command("held"),
            command("equal"),
            command("past"),
            command("page-duplicate"),
            folded,
            no_lookup,
            no_hint,
            streaming,
            command("page-duplicate"),
        ],
        &in_flight,
        &not_before,
        &reconciliation,
        || skipped += 1,
    );
    let ids: Vec<_> = queued.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "queued",
            "equal",
            "past",
            "page-duplicate",
            "undispatched",
            "no-hint",
            "page-duplicate"
        ]
    );
    assert_eq!(skipped, 2);
}

#[test]
fn pickup_does_not_drop_a_later_current_owner() {
    use cma_conversation_service::scheduler_pickup::{PickupOwnerScope, pickup_current_authorities};

    let observed = vec![Some("first"), None, Some("last")];
    assert_eq!(
        pickup_current_authorities(Some(Ok(observed))),
        PickupOwnerScope::Current(vec!["first", "last"]),
    );
    assert_eq!(pickup_current_authorities(Some(Ok(vec![None::<&str>]))), PickupOwnerScope::Unavailable);
    assert_eq!(pickup_current_authorities::<&str>(Some(Err(()))), PickupOwnerScope::Unavailable);
    assert_eq!(pickup_current_authorities::<&str>(None), PickupOwnerScope::Unscoped);
}
