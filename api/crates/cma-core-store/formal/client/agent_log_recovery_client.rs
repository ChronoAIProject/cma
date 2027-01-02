use cma_core_store::agent_log_storage::recovery::rules::{
    confirms_head, first_read, recovery_tail_read, successor_bound, FirstRead, Tail,
};
use vstd::prelude::*;

verus! {

pub fn only_nonquarantined_positive_heads_load_a_tail(head: u64) {
    let observed = first_read(head, false);
    let refused = first_read(7, true);
    let empty = first_read(0, false);
    let retained = first_read(u64::MAX, false);
    let ghost expected = refused is Refuse && empty is LookForSuccessor
        && (retained matches FirstRead::ReadTail(sequence) && sequence == u64::MAX)
        && (head > 0 ==> (observed matches FirstRead::ReadTail(sequence) && sequence == head));
    assert(expected); // checks recovery_head_first_read with agent_log_recovery_client::only_nonquarantined_positive_heads_load_a_tail in agent_log_strand_c::agent_log_recovery::terminal_recovery_preserves_the_read_order_and_filters
}

pub fn exact_tail_sets_the_successor_bound() {
    let accepted = successor_bound("agt_a", 7, Tail { agent: "agt_a", sequence: 7, quarantined: false });
    let foreign = successor_bound("agt_a", 7, Tail { agent: "agt_b", sequence: 7, quarantined: false });
    let wrong = successor_bound("agt_a", 7, Tail { agent: "agt_a", sequence: 6, quarantined: false });
    let quarantined = successor_bound("agt_a", 7, Tail { agent: "agt_a", sequence: 7, quarantined: true });
    let large = (i64::MAX as u64) + 1;
    let out_of_range = successor_bound("agt_a", large, Tail { agent: "agt_a", sequence: large, quarantined: false });
    let ghost expected = accepted == Some(7) && foreign == None && wrong == None
        && quarantined == None && out_of_range == None;
    assert(expected); // checks recovery_head_successor_bound with agent_log_recovery_client::exact_tail_sets_the_successor_bound in agent_log_strand_c::agent_log_recovery::terminal_recovery_preserves_the_read_order_and_filters
}

pub fn a_present_successor_refuses_confirmation() {
    let empty = confirms_head(None::<&u64>);
    let present = confirms_head(Some(&8u64));
    assert(empty && !present); // checks recovery_head_confirmation with agent_log_recovery_client::a_present_successor_refuses_confirmation in agent_log_strand_c::agent_log_recovery::terminal_recovery_preserves_the_read_order_and_filters
}

pub fn missing_tail_and_a_decode_error_are_distinct() {
    let missing = recovery_tail_read::<u8, u8>(None);
    let decoded = recovery_tail_read(Some(Ok::<u8, u8>(11)));
    let corrupt = recovery_tail_read::<u8, u8>(Some(Err(13)));
    let ghost exact = missing == Ok(None) && decoded == Ok(Some(11)) && corrupt == Err(13);
    assert(exact); // checks recovery_tail_read_result with agent_log_recovery_client::missing_tail_and_a_decode_error_are_distinct in agent_log_strand_c::agent_log_recovery::terminal_recovery_preserves_the_read_order_and_filters
}

}
