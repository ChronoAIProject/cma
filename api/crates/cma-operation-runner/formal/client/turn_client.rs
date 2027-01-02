use cma_operation_runner::fenced_timeout::turn_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_turn_claim_window(now: Option<u64>, lease: Option<u64>, deadline: Option<u64>) {
    let window = turn_claim_window(now, lease, deadline);
    let fresh = turn_claim_window(Some(100), Some(110), Some(105));
    let earlier = turn_claim_window(Some(100), Some(110), Some(103));
    let longer = turn_claim_window(Some(100), Some(110), Some(140));
    let equal = turn_claim_window(Some(105), Some(115), Some(105));
    let tie = turn_claim_window(Some(100), Some(105), Some(105));
    let ghost exact = (window is Expired <==> now is Some && deadline is Some
        && now.unwrap() >= deadline.unwrap())
        && (window is QueueDeadline <==> deadline is Some && lease is Some
            && lease.unwrap() >= deadline.unwrap() && (now is None || now.unwrap() < deadline.unwrap()))
        && fresh is QueueDeadline && earlier is QueueDeadline && longer is LeaseDeadline
        && equal is Expired && tie is QueueDeadline;
    assert(exact); // checks turn_claim_window_result with turn_client::check_turn_claim_window in fenced_timeout::turn::claim_preserves_stored_deadlines_and_refuses_equality
}

pub fn check_turn_binding(
    binding: ControlBinding<'_>, control: ControlRecord<'_>, source: SourceRecord<'_>,
) {
    let valid = turn_binding_matches(binding, control, source);
    proof {
        reveal_strlit("i");
        reveal_strlit("m");
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let b = ControlBinding { command: "i", response_command: "m", response: "r", turn: 5 };
    let c = ControlRecord {
        command: "i", agent: "a", response: None, target: Some(5), dispatched_turn: None,
    };
    let s = SourceRecord {
        command: "m", agent: "a", response: Some("r"), message: true, dispatched_turn: Some(5),
    };
    let accepted = turn_binding_matches(b, c, s);
    let foreign = turn_binding_matches(b, c, SourceRecord { agent: "b", ..s });
    let wrong = turn_binding_matches(b, c, SourceRecord { dispatched_turn: Some(6), ..s });
    let ghost exact = (valid ==> source.agent@ == control.agent@ && source.message
        && source.dispatched_turn == Some(binding.turn)
        && control.target == source.dispatched_turn && control.response is None
        && source.command@ != control.command@
        && (source.response matches Some(id) && id@ == binding.response@))
        && accepted && !foreign && !wrong;
    assert(exact); // checks turn_binding_result with turn_client::check_turn_binding in fenced_timeout::turn::retained_control_binds_one_message_and_turn
}

}
