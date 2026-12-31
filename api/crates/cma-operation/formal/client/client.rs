use cma_operation::claim::*;
use vstd::prelude::*;

verus! {

pub fn check_probe() {
    let bound = probe(Presence {
        operation_present: true, first_claim: true, binding_matches: Some(false),
    });
    assert(bound is Decline); // checks probe_result with check_probe in probe_partitions_presence

    let missing = probe(Presence {
        operation_present: false, first_claim: true, binding_matches: None,
    });
    assert(missing is Start);

    let present = probe(Presence {
        operation_present: true, first_claim: false, binding_matches: Some(true),
    });
    assert(present is Decode);
}

pub fn check_select() {
    let incumbent = Incumbent { expected_kind: true, lease_until_ms: 5000, same_holder: true };
    let tied = select(incumbent, 5000, LivePolicy::Decline);
    assert(tied is Reacquire); // checks select_result with check_select in select_partitions_incumbent_custody

    let live = select(incumbent, 4999, LivePolicy::ResumeSame);
    assert(live is Resume);
    let refused = select(incumbent, 4999, LivePolicy::Decline);
    assert(refused is Decline);
    let other = select(Incumbent { same_holder: false, ..incumbent }, 5001, LivePolicy::ResumeSame);
    assert(other is Transfer);
    let wrong_kind = select(Incumbent { expected_kind: false, ..incumbent }, 5001, LivePolicy::Decline);
    assert(wrong_kind is Decline);
}

}

include!("outcome_client.rs");

include!("attempt_client.rs");
