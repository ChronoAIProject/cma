use cma_core_store::agent_log_segments::active_proof::successor::{
    concatenate_leaves, emitted_rows, successor_leaves, LeafSource,
};
use vstd::prelude::*;

verus! {

fn rollover_uses_only_the_addressed_original_row() {
    let source = LeafSource { agent: "agt_one", incarnation: "inc_one", last: 17 };
    let prior = [8u8, 9u8];
    let single = [51u8];
    let rows: &[u8] = &single;
    let emit = |_agent: &str, _incarnation: &str, sequence: i64, row: &u8|
        -> (part: Vec<u8>)
        ensures part@.len() == 1 && part@[0] == if sequence == 18 { *row } else { 0u8 },
    { vec![if sequence == 18 { *row } else { 0u8 }] };
    let ghost observer = emit;
    let result = successor_leaves(source, &prior, true, rows, emit);
    assert(result matches Some(leaves) && leaves@ == seq![51u8]) by { // checks active_certificate_successor_rule with rollover_uses_only_the_addressed_original_row in active_certificate_successor::certificate_successor_uses_original_rows_and_the_exact_seed
        assert forall|parts: Seq<Vec<u8>>| parts.len() == 1
            && emitted_rows(source, rows, observer, parts)
            implies #[trigger] concatenate_leaves(parts) == seq![51u8] by {
                let index = 0int;
                let sequence = (source.last as int + index + 1) as i64;
                assert(observer.ensures((source.agent, source.incarnation, sequence, &rows[index]), parts[index]));
                assert(parts[0]@ =~= seq![51u8]);
                reveal_with_fuel(concatenate_leaves, 2);
                assert(parts.drop_last().len() == 0);
                assert(parts.last() == parts[0]);
                assert(concatenate_leaves(parts.drop_last()) =~= Seq::<u8>::empty());
                assert(concatenate_leaves(parts) =~= seq![51u8]);
            }
    }
}

fn successor_refuses_the_first_unrepresentable_position() {
    let source = LeafSource { agent: "agt_one", incarnation: "inc_one", last: i64::MAX };
    let rows = [51u8];
    let result = successor_leaves(source, &[], false, &rows,
        |_agent: &str, _incarnation: &str, _sequence: i64, _row: &u8| -> (part: Vec<u8>)
            ensures part@.len() == 0,
        { Vec::new() });
    assert(result.is_none());
}

}
