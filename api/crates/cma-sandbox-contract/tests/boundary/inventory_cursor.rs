use cma_sandbox_contract::inventory_cursor::{
    timing_policy::{inventory_child_status, ChildObservation}, Child,
};

#[test]
fn inventory_child_labels_and_deadline_are_exact() {
    use ChildObservation::*;
    assert_eq!(Child::RouteList.name(), "route_list");
    assert_eq!(Child::ClaimRead.name(), "claim_read");
    assert_eq!(Child::AttachmentRead.name(), "attachment_read");
    assert_eq!(inventory_child_status(Pending, 4_999_999_999), "cancelled");
    assert_eq!(inventory_child_status(Pending, 5_000_000_000), "deadline");
    assert_eq!(inventory_child_status(TimedOut, 0), "deadline");
    assert_eq!(inventory_child_status(Returned(true), 5_000_000_000), "complete");
    assert_eq!(inventory_child_status(Returned(false), 5_000_000_000), "unavailable");
}
