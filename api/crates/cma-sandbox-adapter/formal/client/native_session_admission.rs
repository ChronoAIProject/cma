use cma_sandbox_adapter::hosted_native_session_admission_policy::*;
use cma_sandbox_adapter::receiver_renewal::{renewal_pod_rule, RenewalPod, RenewalPodIp};
use vstd::prelude::*;

verus! {

pub fn ordinary(total: usize, live: usize, ordinary: usize, limit: usize) {
    let result = ordinary_session_reserve(total, live, ordinary, limit);
    let last = ordinary_session_reserve(11, 11, 11, 12);
    let full = ordinary_session_reserve(12, 12, 12, 12);
    let exiting_ordinary = ordinary_session_reserve(12, 11, 11, 12);
    let exiting_privileged = ordinary_session_reserve(13, 12, 11, 12);
    let saturated = ordinary_session_reserve(13, 12, 12, 12);
    assert((match result { // checks ordinary_session_reserve_rule with native_session_admission::ordinary in native_session_admission::ordinary_reserve_preserves_refusal_and_teardown_wait
        ReserveAdmission::Available => total < limit && live < limit,
        ReserveAdmission::WaitExiting => (live >= limit ==> total > live && ordinary < limit) && (live < limit ==> total >= limit),
        ReserveAdmission::Refused => live >= limit && (total <= live || ordinary >= limit),
    }) && last is Available && full is Refused && exiting_ordinary is WaitExiting && exiting_privileged is WaitExiting && saturated is Refused);
}

pub fn ephemeral(busy: usize, allocated: usize, class_limit: usize, physical_limit: usize) {
    let result = ephemeral_session_admission(busy, allocated, class_limit, physical_limit);
    let last = ephemeral_session_admission(11, 15, 12, 16);
    let idle_full = ephemeral_session_admission(11, 16, 12, 16);
    let both_full = ephemeral_session_admission(12, 16, 12, 16);
    assert((match result { // checks ephemeral_session_admission_rule with native_session_admission::ephemeral in native_session_admission::ephemeral_wait_precedes_eviction_at_the_class_limit
        EphemeralAdmission::Acquire => busy < class_limit && allocated < physical_limit,
        EphemeralAdmission::NeedEvict => busy < class_limit && allocated >= physical_limit,
        EphemeralAdmission::Wait => busy >= class_limit,
    }) && last is Acquire && idle_full is NeedEvict && both_full is Wait);
}

pub fn mark_closing(previous: ClosingState) {
    let result = pooled_mark_closing(previous);
    let active = pooled_mark_closing(ClosingState::Active);
    let closing = pooled_mark_closing(ClosingState::Closing);
    let finished = pooled_mark_closing(ClosingState::Finished);
    assert((match result { // checks pooled_mark_closing_rule with native_session_admission::mark_closing in native_session_admission::pooled_teardown_consumes_only_a_closing_charge
        Some(next) => previous is Active && next is Closing,
        None => !(previous is Active),
    }) && active == Some(ClosingState::Closing) && closing is None && finished is None);
}

pub fn finish(previous: ClosingState) {
    let actual = pooled_finish_teardown(previous);
    let active = pooled_finish_teardown(ClosingState::Active);
    let closing = pooled_finish_teardown(ClosingState::Closing);
    let finished = pooled_finish_teardown(ClosingState::Finished);
    assert(actual.0 is Finished && actual.1 == (previous is Closing) && !active.1 && closing.1 && !finished.1); // checks pooled_finish_teardown_rule with native_session_admission::finish in native_session_admission::pooled_teardown_consumes_only_a_closing_charge
}


pub fn busy_counts(observations: &[SessionObservation], exclude: Option<u64>) {
    let actual = session_busy_counts(observations, exclude);
    let rows = [
        SessionObservation { id: 1, busy: true, exiting: false, ordinary: true },
        SessionObservation { id: 2, busy: true, exiting: true, ordinary: true },
        SessionObservation { id: 3, busy: true, exiting: false, ordinary: false },
        SessionObservation { id: 4, busy: false, exiting: false, ordinary: true },
    ];
    let all = session_busy_counts(&rows, None);
    let excluded = session_busy_counts(&rows, Some(1));
    proof { reveal_with_fuel(busy_prefix, 6); }
    assert((actual.0 as int, actual.1 as int, actual.2 as int) == busy_prefix(observations@, exclude, observations@.len() as int) && all == (3usize,2usize,1usize) && excluded == (2usize,1usize,0usize)); // checks session_busy_counts_rule with native_session_admission::busy_counts in native_session_admission::all_observed_busy_rows_count_once_and_exact_exclusion
}


pub fn replacement(rows: &[RenewalPod<'_>], expected: RenewalPod<'_>) {
    let actual = native_session_replaces(rows, expected);
    let valid = RenewalPod { handle:"runtime", transport_epoch:1, transport_sandbox_id:None, request_digest:None,
        sandbox_name:"sandbox", sandbox_uid:"sandbox-uid", pod_name:"pod", pod_uid:"pod-uid", ip:RenewalPodIp::V4(7), generation:Some(1), container_id:Some("container"), restart_count:Some(0) };
    let changed = RenewalPod { restart_count: Some(1), ..valid };
    let mixed_rows = [valid, changed];
    let same_rows = [valid, valid];
    let mixed = native_session_replaces(&mixed_rows, valid);
    let same = native_session_replaces(&same_rows, valid);
    assert(actual == (exists |i: int| 0 <= i < rows@.len() && (#[trigger] rows@[i]).handle@ == expected.handle@ && !renewal_pod_rule(rows@[i], expected)) && mixed && !same); // checks native_session_replaces_rule with native_session_admission::replacement in native_session_admission::incarnation_checks_scan_later_same_runtime_slots
}

pub fn contains(rows: &[RenewalPod<'_>], expected: RenewalPod<'_>) {
    let actual = native_session_contains(rows, expected);
    let valid = RenewalPod { handle:"runtime", transport_epoch:1, transport_sandbox_id:None, request_digest:None,
        sandbox_name:"sandbox", sandbox_uid:"sandbox-uid", pod_name:"pod", pod_uid:"pod-uid", ip:RenewalPodIp::V4(7), generation:Some(1), container_id:Some("container"), restart_count:Some(0) };
    let changed = RenewalPod { restart_count: Some(1), ..valid };
    let mixed_rows = [changed, valid];
    let changed_rows = [changed, changed];
    let mixed = native_session_contains(&mixed_rows, valid);
    let wrong = native_session_contains(&changed_rows, valid);
    assert(actual == (exists |i: int| 0 <= i < rows@.len() && renewal_pod_rule(#[trigger] rows@[i], expected)) && mixed && !wrong); // checks native_session_contains_rule with native_session_admission::contains in native_session_admission::incarnation_checks_scan_later_same_runtime_slots
}

pub fn compatible(rows: &[RenewalPod<'_>], captured: &[RenewalPod<'_>], expected: RenewalPod<'_>) {
    let actual = native_session_compatible(rows, captured, expected);
    let valid = RenewalPod { handle:"runtime", transport_epoch:1, transport_sandbox_id:None, request_digest:None,
        sandbox_name:"sandbox", sandbox_uid:"sandbox-uid", pod_name:"pod", pod_uid:"pod-uid", ip:RenewalPodIp::V4(7), generation:Some(1), container_id:Some("container"), restart_count:Some(0) };
    let changed = RenewalPod { restart_count: Some(1), ..valid };
    let mixed_rows = [valid, changed];
    let captured_rows = [changed];
    let missing = native_session_compatible(&mixed_rows, &[], valid);
    let held = native_session_compatible(&mixed_rows, &captured_rows, valid);
    assert(actual == (forall |i: int| 0 <= i < rows@.len() ==> session_compatible(#[trigger] rows@[i], captured@, expected)) && !missing && held); // checks native_session_compatible_rule with native_session_admission::compatible in native_session_admission::incarnation_checks_scan_later_same_runtime_slots
}


pub fn idle_sibling(row: IdleSiblingObservation) {
    let actual = idle_sibling_admitted(row);
    let eligible = IdleSiblingObservation {
        same_runtime: true, can_borrow: Some(true), same_identity: Some(true),
        same_binding: Some(true), reusable: Some(true), idle: Some(true),
        live_connection: Some(true),
    };
    let accepted = idle_sibling_admitted(eligible);
    let occupied = idle_sibling_admitted(IdleSiblingObservation { idle: Some(false), ..eligible });
    let closed = idle_sibling_admitted(IdleSiblingObservation { live_connection: None, ..eligible });
    let foreign = idle_sibling_admitted(IdleSiblingObservation { same_identity: Some(false), ..eligible });
    assert(actual == (row.same_runtime && row.can_borrow == Some(true) && row.same_identity == Some(true) && row.same_binding == Some(true) && row.reusable == Some(true) && row.idle == Some(true) && row.live_connection == Some(true)) && accepted && !occupied && !closed && !foreign); // checks idle_sibling_admission_rule with native_session_admission::idle_sibling in native_session_admission::idle_sibling_requires_all_observed_fields
}

}
