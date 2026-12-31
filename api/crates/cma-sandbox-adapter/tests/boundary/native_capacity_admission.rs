use cma_runtime_wire::runtime_failure::capacity::{
    RuntimeCapacityKind::*, RuntimeWorkloadClass::*,
};
use cma_sandbox_adapter::capacity::admission::*;
use std::cmp::Ordering;

#[test]
fn native_reserve_allows_attempt_keeps_its_boundary() {
    let at_reserve = reserve_allows_attempt(Ordinary, 2, 2);
    let above = reserve_allows_attempt(Ordinary, 3, 2);
    let priority = reserve_allows_attempt(Continuity, 0, 2);
    assert!(!at_reserve && above && priority);
}

#[test]
fn native_immediate_capacity_attempt_keeps_its_boundary() {
    let blocked = immediate_capacity_attempt(Request, Ordinary, 1, 0);
    let clear = immediate_capacity_attempt(Request, Ordinary, 0, 0);
    let stream = immediate_capacity_attempt(Stream, Ordinary, 1, 1);
    assert!(!blocked && clear && stream);
}

#[test]
fn native_queued_capacity_attempt_keeps_its_boundary() {
    let head = queued_capacity_attempt(Some(5), 5, 0);
    let second = queued_capacity_attempt(Some(4), 5, 0);
    let priority = queued_capacity_attempt(Some(5), 5, 1);
    assert!(head && !second && !priority);
}

#[test]
fn native_queue_has_room_keeps_its_boundary() {
    let bound = queue_has_room(2, 2);
    let room = queue_has_room(1, 2);
    assert!(!bound && room);
}

#[test]
fn native_open_capacity_ready_keeps_its_boundary() {
    let held = open_capacity_ready(Ordinary, 2, 2, 0, 0);
    let ready = open_capacity_ready(Ordinary, 3, 2, 0, 0);
    let priority = open_capacity_ready(Control, 1, 2, 2, 1);
    assert!(!held && ready && priority);
}

#[test]
fn native_capacity_deadline_elapsed_keeps_its_boundary() {
    let before = capacity_deadline_elapsed(Ordering::Less);
    let at = capacity_deadline_elapsed(Ordering::Equal);
    let after = capacity_deadline_elapsed(Ordering::Greater);
    assert!(!before && at && after);
}

#[test]
fn native_next_capacity_ticket_keeps_its_boundary() {
    let ordinary = next_capacity_ticket(7);
    let wrapped = next_capacity_ticket(u64::MAX);
    assert!(ordinary == 8 && wrapped == 0);
}

#[test]
fn native_capacity_ticket_remains_keeps_its_boundary() {
    let same = capacity_ticket_remains(5, 5);
    let neighbor = capacity_ticket_remains(4, 5);
    assert!(!same && neighbor);
}

#[test]
fn native_remaining_capacity_waiters_keeps_its_boundary() {
    let empty = remaining_capacity_waiters(0);
    let remaining = remaining_capacity_waiters(8);
    assert!(empty == 0 && remaining == 7);
}

#[test]
fn native_bounded_capacity_wait_keeps_its_boundary() {
    let below = bounded_capacity_wait(5);
    let above = bounded_capacity_wait(250_000_001);
    assert!(below == 5 && above == 250_000_000);
}

#[test]
fn native_proves_capacity_request_keeps_its_boundary() {
    let matching = proves_capacity_request(Request, true);
    let different = proves_capacity_request(Request, false);
    let stream = proves_capacity_request(Stream, true);
    assert!(matching && !different && !stream);
}

#[test]
fn native_request_capacity_kind_keeps_its_boundary() {
    let request = request_capacity_kind(Request);
    let stream = request_capacity_kind(Stream);
    assert!(request && !stream);
}
