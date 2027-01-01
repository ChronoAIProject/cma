use cma_sandbox_contract::owner_protocol::{admit_owned_receiver, admitted_receiver, borrow_recorded_receiver, capture_receiver, ownership_receiver_fields, OwnershipReceiver};
use vstd::utf8::encode_utf8;
use cma_sandbox_contract::owner_protocol::decision_rules::{
    confirmation_entry, confirmation_update, native_receiver_key, confirmed_history, failure_history, failure_history_from_lookup, may_record_first, retain_overlap, retained_confirmation, track_receiver, receiver_incarnation,
};
use vstd::string::StringSliceAdditionalSpecFns;

use vstd::prelude::*;

verus! {

pub fn check_receiver_incarnation(runtime: &str, pod: &str, container: Option<&str>, count: Option<i32>) {
    let receiver = receiver_incarnation(runtime, pod, container, count);
    match (container, count) {
        (Some(id), Some(n)) => {
            let ghost allowed = 0 <= n
                && 0 < runtime.spec_bytes().len() <= 512
                && 0 < pod.spec_bytes().len() <= 512
                && 0 < id.spec_bytes().len() <= 512;
            assert((receiver is Some) <==> allowed); // checks receiver_incarnation_rule as receiver_incarnation with authority_evidence_client::check_receiver_incarnation in boundary::authority::observed_receiver_evidence_pins_capacity_overlap_and_bytes
            match receiver {
                Some((actual, restarts)) => assert(actual@ == id@ && restarts == n),
                None => assert(!allowed),
            }
        },
        _ => assert(receiver is None),
    }
}

pub fn check_overlapping_negotiations(uncertain: bool, active: usize) {
    let marked = retain_overlap(uncertain, active);
    assert(marked <==> uncertain || active > 0); // checks overlapping_negotiations with authority_evidence_client::check_overlapping_negotiations in boundary::authority::observed_receiver_evidence_pins_capacity_overlap_and_bytes
    let first = retain_overlap(false, 0);
    let second = retain_overlap(false, 1);
    let finished = retain_overlap(true, 0);
    assert(!first && second && finished);
}

pub fn check_confirmation_evidence(previous: bool, observed: bool, uncertain: bool) {
    let retained = retained_confirmation(previous, observed, uncertain);
    assert(retained <==> previous || observed || uncertain); // checks confirmation_evidence with authority_evidence_client::check_confirmation_evidence in boundary::authority::observed_receiver_evidence_pins_capacity_overlap_and_bytes
    let missed = retained_confirmation(false, false, false);
    let committed = retained_confirmation(true, false, false);
    let possible = retained_confirmation(false, false, true);
    assert(!missed && committed && possible);
}

pub fn check_receiver_history_capacity(count: usize, same_receiver: bool) {
    let admitted = track_receiver(count, same_receiver);
    assert(admitted <==> same_receiver || count < 64); // checks receiver_history_capacity with authority_evidence_client::check_receiver_history_capacity in boundary::authority::observed_receiver_evidence_pins_capacity_overlap_and_bytes
    let full = track_receiver(64, false);
    let seen_before = track_receiver(64, true);
    assert(!full && seen_before);
}

pub fn check_initial_failure_slot<T>(current: Option<&T>) {
    let may_write = may_record_first(current);
    match current {
        None => {
            assert(may_write); // checks initial_failure_slot with authority_evidence_client::check_initial_failure_slot in boundary::authority::observed_receiver_evidence_pins_capacity_overlap_and_bytes
        },
        Some(_) => assert(!may_write),
    }
    let empty = may_record_first::<u8>(None);
    let occupied = may_record_first(Some(&7u8));
    assert(empty && !occupied);
}

pub fn check_receiver_confirmation(previous: (bool, bool), succeeded: bool) {
    let updated = confirmed_history(previous, succeeded);
    assert(updated.0 && (updated.1 <==> succeeded || previous.1)); // checks receiver_confirmation with authority_evidence_client::check_receiver_confirmation in boundary::authority::receiver_history_preserves_sent_and_success_separately
    let retry = confirmed_history((true, false), false);
    let prior = confirmed_history((true, true), false);
    assert(retry == (true, false) && prior == (true, true));
}

pub fn check_receiver_snapshot(first: (bool, bool), history: (bool, bool), uncertain: bool) {
    let observed = failure_history(first, history, uncertain);
    assert(observed.0 <==> first.0 || history.0 || uncertain);
    assert(observed.1 <==> first.1 || history.1 || uncertain); // checks receiver_snapshot with authority_evidence_client::check_receiver_snapshot in boundary::authority::receiver_history_preserves_sent_and_success_separately
    let pending = failure_history((false, false), (true, false), false);
    let overlap = failure_history((false, false), (false, false), true);
    assert(pending == (true, false) && overlap == (true, true));
}

pub fn check_receiver_key(runtime: &str, pod: &str, container: Option<&str>, count: Option<i32>) {
    let key = native_receiver_key(runtime, pod, container, count);
    let validated = receiver_incarnation(runtime, pod, container, count);
    assert((key is Some) <==> (validated is Some));
    match key {
        Some((handle, uid, id, restarts)) => {
            assert(handle@ == runtime@ && uid@ == pod@); // checks receiver_key with authority_evidence_client::check_receiver_key in boundary::authority::receiver_key_retains_each_identity_dimension
            match container {
                Some(value) => assert(id@ == value@ && count == Some(restarts)),
                None => assert(false),
            }
        },
        None => assert(validated is None),
    }
    let accepted = native_receiver_key(runtime, pod, container, Some(0));
    let refused = native_receiver_key(runtime, pod, container, Some(-1));
    assert(refused is None);
    match container {
        Some(id) => {
            let ghost bounded = 1 <= runtime.spec_bytes().len() <= 512
                && 1 <= pod.spec_bytes().len() <= 512
                && 1 <= id.spec_bytes().len() <= 512;
            assert((accepted is Some) <==> bounded);
        },
        None => assert(accepted is None),
    }
}

pub fn check_receiver_history_update(count: usize, history: Option<(bool, bool)>, succeeded: bool) {
    let next = confirmation_update(count, history, succeeded);
    assert((next is Some) <==> count < 64 || history is Some); // checks receiver_history_update with authority_evidence_client::check_receiver_history_update in boundary::authority::confirmation_capacity_distinguishes_insert_and_refresh
    match next {
        Some((sent, confirmed)) => {
            assert(sent);
            match history {
                Some(previous) => assert(confirmed <==> succeeded || previous.1),
                None => assert(confirmed == succeeded),
            }
        },
        None => assert(count >= 64 && history is None),
    }
    let last = confirmation_update(63, None, false);
    let overflow = confirmation_update(65, None, true);
    let repeated = confirmation_update(64, Some((true, true)), false);
    assert(last == Some((true, false)) && overflow is None && repeated == Some((true, true)));
}

pub fn check_ownership_receiver_admission(candidate: Option<&OwnershipReceiver>) {
    let selected = admitted_receiver(candidate);
    let ghost expected = match candidate {
        None => None,
        Some(key) => {
            let (runtime, pod, container, restarts) = ownership_receiver_fields(key);
            let missing = runtime.len() == 0 || pod.len() == 0 || container.len() == 0;
            let oversized = encode_utf8(runtime).len() > 512
                || encode_utf8(pod).len() > 512 || encode_utf8(container).len() > 512;
            if missing || oversized || restarts < 0 { None } else { Some(key) }
        },
    };
    assert(selected == expected); // checks ownership_receiver_admission with authority_evidence_client::check_ownership_receiver_admission in boundary::authority::ownership_evidence_uses_only_the_exact_bounded_incarnation
    let absent = admitted_receiver(None);
    assert(absent is None);
}


pub fn check_ownership_receiver_capture(
    runtime: &str, pod: &str, container: Option<&str>, restarts: Option<i32>,
) {
    let captured = capture_receiver(runtime, pod, container, restarts);
    let ghost observed = match captured {
        Some(ref value) => Some(ownership_receiver_fields(value)),
        None => None,
    };
    let ghost expected = match (container, restarts) {
        (Some(id), Some(count)) => {
            let sizes = (encode_utf8(runtime@).len(), encode_utf8(pod@).len(), encode_utf8(id@).len());
            if sizes.0 == 0 || sizes.1 == 0 || sizes.2 == 0
                || sizes.0 > 512 || sizes.1 > 512 || sizes.2 > 512 || count < 0 {
                None
            } else {
                Some((runtime@, pod@, id@, count))
            }
        },
        _ => None,
    };
    assert(observed == expected); // checks ownership_receiver_capture with authority_evidence_client::check_ownership_receiver_capture in boundary::authority::ownership_evidence_uses_only_the_exact_bounded_incarnation

    let accepted = capture_receiver("r", "p", Some("c"), Some(0));
    proof {
        reveal_strlit("r");
        reveal_strlit("p");
        reveal_strlit("c");
        assert("r"@ =~= seq!['r']);
        assert(encode_utf8(seq!['r']).len() == 1) by (compute);
        assert("p"@ =~= seq!['p']);
        assert(encode_utf8(seq!['p']).len() == 1) by (compute);
        assert("c"@ =~= seq!['c']);
        assert(encode_utf8(seq!['c']).len() == 1) by (compute);
    }
    assert(accepted is Some && ownership_receiver_fields(&accepted->Some_0)
        == ("r"@, "p"@, "c"@, 0));
    if let Some(receiver) = accepted.as_ref() {
        let identifier = receiver.runtime_id();
        assert(identifier@ == "r"@);
    }
    let refused = capture_receiver("r", "p", Some("c"), Some(-1));
    assert(refused is None);
}

pub fn check_ownership_owned_receiver_admission(candidate: Option<OwnershipReceiver>) {
    let ghost original = candidate;
    let selected = admit_owned_receiver(candidate);
    let ghost expected = match original {
        None => None,
        Some(ref key) => {
            let (runtime, pod, container, restarts) = ownership_receiver_fields(key);
            let complete = 0 < runtime.len() && 0 < pod.len() && 0 < container.len();
            let bounded = encode_utf8(runtime).len() <= 512
                && encode_utf8(pod).len() <= 512 && encode_utf8(container).len() <= 512;
            if complete && bounded && restarts >= 0 { original } else { None }
        },
    };
    assert(selected == expected); // checks ownership_owned_receiver_admission with authority_evidence_client::check_ownership_owned_receiver_admission in boundary::authority::ownership_evidence_uses_only_the_exact_bounded_incarnation
    let absent = admit_owned_receiver(None);
    assert(absent is None);
}

pub fn check_borrowed_receiver(candidate: OwnershipReceiver) {
    let saved = Some(candidate);
    let actual = borrow_recorded_receiver(&saved);
    let absent = borrow_recorded_receiver(&None);
    assert(actual == Some(&saved->Some_0) && absent is None); // checks ownership_borrowed_receiver_rule with authority_evidence_client::check_borrowed_receiver in boundary::authority::ownership_evidence_uses_only_the_exact_bounded_incarnation
}

pub fn check_ownership_receiver_runtime_id(receiver: &OwnershipReceiver) {
    let actual = receiver.runtime_id();
    assert(actual@ == ownership_receiver_fields(receiver).0); // checks ownership_receiver_runtime_id_rule with authority_evidence_client::check_ownership_receiver_runtime_id in boundary::authority::ownership_evidence_uses_only_the_exact_bounded_incarnation
}

pub fn check_failure_history_lookup(
    first: (bool, bool), lookup: Option<(bool, bool)>, uncertain: bool,
) {
    let result = failure_history_from_lookup(first, lookup, uncertain);
    let ghost expected = if uncertain {
        (true, true)
    } else {
        match lookup {
            None => first,
            Some((sent, confirmed)) => (first.0 || sent, first.1 || confirmed),
        }
    };
    assert(result == expected); // checks failure_history_lookup with authority_evidence_client::check_failure_history_lookup in boundary::authority::receiver_history_preserves_sent_and_success_separately

    let empty = failure_history_from_lookup((false, true), None, false);
    let sent = failure_history_from_lookup((false, false), Some((true, false)), false);
    assert(empty == (false, true));
    assert(sent == (true, false));
}

pub fn check_confirmation_entry<T>(
    receiver: Option<&T>, count: usize, history: Option<(bool, bool)>, succeeded: bool,
) {
    let actual = confirmation_entry(receiver, count, history, succeeded);
    let ghost expected = match (receiver, history) {
        (Some(key), Some((_, previous_success))) => Some((key, (true, succeeded || previous_success))),
        (Some(key), None) if count < 64 => Some((key, (true, succeeded))),
        _ => None,
    };
    assert(actual == expected); // checks confirmation_entry_rule as confirmation_entry with authority_evidence_client::check_confirmation_entry in boundary::authority::confirmation_capacity_distinguishes_insert_and_refresh

    let receiver = 7u32;
    let refreshed = confirmation_entry(Some(&receiver), 64, Some((true, true)), false);
    assert(refreshed == Some((&receiver, (true, true))));
    let missing = confirmation_entry::<u32>(None, 0, Some((true, true)), true);
    assert(missing is None);
}

}
