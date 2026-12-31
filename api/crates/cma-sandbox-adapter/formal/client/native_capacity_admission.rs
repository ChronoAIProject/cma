use cma_runtime_wire::runtime_failure::capacity::{RuntimeCapacityKind::*, RuntimeWorkloadClass::*};
use cma_sandbox_adapter::capacity::admission::*;
use std::cmp::Ordering;

use vstd::prelude::*;

verus! {

pub fn check_reserve_allows_attempt() {
    let at_reserve = reserve_allows_attempt(Ordinary, 2, 2);
    let above = reserve_allows_attempt(Ordinary, 3, 2);
    let priority = reserve_allows_attempt(Continuity, 0, 2);
    assert(!at_reserve && above && priority); // checks reserve_allows_attempt_rule with native_capacity_admission::check_reserve_allows_attempt in native_reserve_allows_attempt_keeps_its_boundary
}

pub fn check_immediate_capacity_attempt() {
    let blocked = immediate_capacity_attempt(Request, Ordinary, 1, 0);
    let clear = immediate_capacity_attempt(Request, Ordinary, 0, 0);
    let stream = immediate_capacity_attempt(Stream, Ordinary, 1, 1);
    assert(!blocked && clear && stream); // checks immediate_capacity_attempt_rule with native_capacity_admission::check_immediate_capacity_attempt in native_immediate_capacity_attempt_keeps_its_boundary
}

pub fn check_queued_capacity_attempt() {
    let head = queued_capacity_attempt(Some(5), 5, 0);
    let second = queued_capacity_attempt(Some(4), 5, 0);
    let priority = queued_capacity_attempt(Some(5), 5, 1);
    assert(head && !second && !priority); // checks queued_capacity_attempt_rule with native_capacity_admission::check_queued_capacity_attempt in native_queued_capacity_attempt_keeps_its_boundary
}

pub fn check_queue_has_room() {
    let bound = queue_has_room(2, 2);
    let room = queue_has_room(1, 2);
    assert(!bound && room); // checks queue_has_room_rule with native_capacity_admission::check_queue_has_room in native_queue_has_room_keeps_its_boundary
}

pub fn check_open_capacity_ready() {
    let held = open_capacity_ready(Ordinary, 2, 2, 0, 0);
    let ready = open_capacity_ready(Ordinary, 3, 2, 0, 0);
    let priority = open_capacity_ready(Control, 1, 2, 2, 1);
    assert(!held && ready && priority); // checks open_capacity_ready_rule with native_capacity_admission::check_open_capacity_ready in native_open_capacity_ready_keeps_its_boundary
}

pub fn check_capacity_deadline_elapsed() {
    let before = capacity_deadline_elapsed(Ordering::Less);
    let at = capacity_deadline_elapsed(Ordering::Equal);
    let after = capacity_deadline_elapsed(Ordering::Greater);
    assert(!before && at && after); // checks capacity_deadline_elapsed_rule with native_capacity_admission::check_capacity_deadline_elapsed in native_capacity_deadline_elapsed_keeps_its_boundary
}

pub fn check_next_capacity_ticket() {
    let ordinary = next_capacity_ticket(7);
    let wrapped = next_capacity_ticket(u64::MAX);
    assert(ordinary == 8 && wrapped == 0); // checks next_capacity_ticket_rule with native_capacity_admission::check_next_capacity_ticket in native_next_capacity_ticket_keeps_its_boundary
}

pub fn check_capacity_ticket_remains() {
    let same = capacity_ticket_remains(5, 5);
    let neighbor = capacity_ticket_remains(4, 5);
    assert(!same && neighbor); // checks capacity_ticket_remains_rule with native_capacity_admission::check_capacity_ticket_remains in native_capacity_ticket_remains_keeps_its_boundary
}

pub fn check_remaining_capacity_waiters() {
    let empty = remaining_capacity_waiters(0);
    let remaining = remaining_capacity_waiters(8);
    assert(empty == 0 && remaining == 7); // checks remaining_capacity_waiters_rule with native_capacity_admission::check_remaining_capacity_waiters in native_remaining_capacity_waiters_keeps_its_boundary
}

pub fn check_bounded_capacity_wait() {
    let below = bounded_capacity_wait(5);
    let above = bounded_capacity_wait(250_000_001);
    assert(below == 5 && above == 250_000_000); // checks bounded_capacity_wait_rule with native_capacity_admission::check_bounded_capacity_wait in native_bounded_capacity_wait_keeps_its_boundary
}

pub fn check_proves_capacity_request() {
    let matching = proves_capacity_request(Request, true);
    let different = proves_capacity_request(Request, false);
    let stream = proves_capacity_request(Stream, true);
    assert(matching && !different && !stream); // checks proves_capacity_request_rule with native_capacity_admission::check_proves_capacity_request in native_proves_capacity_request_keeps_its_boundary
}

pub fn check_request_capacity_kind() {
    let request = request_capacity_kind(Request);
    let stream = request_capacity_kind(Stream);
    assert(request && !stream); // checks request_capacity_kind_rule with native_capacity_admission::check_request_capacity_kind in native_request_capacity_kind_keeps_its_boundary
}

}
