use cma_core_store::agent_commands::pickup::{
    pending_interrupt_index,
    rules::{checked_pair, permits_discovery, plan, writes_cursor},
};
use mongodb::bson::doc;

#[test]
fn scoped_pickup_and_full_page_cursor_keep_literal_boundaries() {
    assert!(!permits_discovery(Some(0)));
    assert!(permits_discovery(None));
    assert!(permits_discovery(Some(1)));
    assert!(!writes_cursor(0, 0));
    assert!(writes_cursor(0, 1));
    assert!(!writes_cursor(48, 50));
    assert!(writes_cursor(49, 50));
    assert!(!writes_cursor(50, 50));
    assert!(writes_cursor(65_534, u16::MAX));
    assert!(!writes_cursor(usize::MAX, u16::MAX));
}

#[test]
fn pickup_query_reuses_the_input_coordinates() {
    let bounded = plan(
        Some(vec!["agent-one", "agent-two"]),
        Some(("2026-01-01T00:00:01Z", "command-one")),
        u16::MAX,
        "2026-01-01T00:00:02Z",
    );
    assert_eq!(bounded.owners, Some(vec!["agent-one", "agent-two"]));
    assert_eq!(bounded.after, Some(("2026-01-01T00:00:01Z", "command-one")));
    assert_eq!(bounded.limit, 65_535);
    assert_eq!(bounded.queue_live_after, "2026-01-01T00:00:02Z");
    assert_eq!(bounded.lease_expired_at, "2026-01-01T00:00:02Z");

    let unscoped = plan::<Vec<&str>, (&str, &str)>(None, None, 0, "2026-01-01T00:00:02Z");
    assert_eq!(unscoped.owners, None);
    assert_eq!(unscoped.after, None);
    assert_eq!(unscoped.limit, 0);
}

#[test]
fn only_the_original_successful_command_and_lane_are_paired() {
    assert_eq!(
        checked_pair(Ok::<_, &str>("command-91"), Some(Ok::<u16, &str>(17))),
        Some(("command-91", 17))
    );
    assert_eq!(
        checked_pair(Err::<&str, _>("invalid command"), Some(Ok::<u16, &str>(17))),
        None
    );
    assert_eq!(
        checked_pair(
            Ok::<_, &str>("command-91"),
            Some(Err::<u16, _>("invalid lane"))
        ),
        None
    );
    assert_eq!(
        checked_pair(Ok::<_, &str>("command-91"), None::<Result<u16, &str>>),
        None
    );
    assert_eq!(
        checked_pair(Err::<&str, _>("invalid command"), None::<Result<u16, &str>>),
        None
    );
}

#[test]
fn pending_index_covers_only_queued_interrupts() {
    let index = pending_interrupt_index();
    assert_eq!(
        index.keys,
        doc! {"queue_deadline": 1, "_id": 1, "agent_id": 1}
    );
    let options = index.options.unwrap();
    assert_eq!(
        options.name.as_deref(),
        Some("agent_command_pending_interrupt")
    );
    assert_eq!(
        options.partial_filter_expression,
        Some(doc! {"status": "queued", "record.receipt.envelope.command.type": "interrupt"})
    );
}
