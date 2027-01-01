use cma_sandbox_contract::inventory_cursor::{
    timing_policy::{inventory_child_status, ChildObservation}, Child,
};
use vstd::prelude::*;

verus! {

pub fn check_inventory_child_name(child: Child) {
    let actual = child.name();
    let route = Child::RouteList.name();
    let claim = Child::ClaimRead.name();
    let attachment = Child::AttachmentRead.name();
    assert(actual@ == (match child { Child::RouteList => "route_list"@, Child::ClaimRead => "claim_read"@, Child::AttachmentRead => "attachment_read"@ }) && route@ == "route_list"@ && claim@ == "claim_read"@ && attachment@ == "attachment_read"@); // checks inventory_child_name_rule with inventory_cursor_client::check_inventory_child_name in boundary::inventory_cursor::inventory_child_labels_and_deadline_are_exact
}

pub fn check_inventory_child_status(observation: ChildObservation, elapsed: u128) {
    use ChildObservation::*;
    let actual = inventory_child_status(observation, elapsed);
    let early = inventory_child_status(Pending, 4_999_999_999);
    let deadline = inventory_child_status(Pending, 5_000_000_000);
    let timeout = inventory_child_status(TimedOut, 0);
    let success = inventory_child_status(Returned(true), 5_000_000_000);
    let failure = inventory_child_status(Returned(false), 5_000_000_000);
    assert(actual@ == (match observation { Pending => if elapsed < 5_000_000_000 { "cancelled"@ } else { "deadline"@ }, TimedOut => "deadline"@, Returned(true) => "complete"@, Returned(false) => "unavailable"@ }) && early@ == "cancelled"@ && deadline@ == "deadline"@ && timeout@ == "deadline"@ && success@ == "complete"@ && failure@ == "unavailable"@); // checks inventory_child_status_rule with inventory_cursor_client::check_inventory_child_status in boundary::inventory_cursor::inventory_child_labels_and_deadline_are_exact
}

}
