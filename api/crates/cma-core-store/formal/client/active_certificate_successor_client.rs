use cma_core_store::agent_log_segments::active_proof::successor::{
    active_certificate_successor_rule, concatenate_leaves, emitted_leaf_answers_once, emitted_rows, leaf_prefix,
    successor_leaves, LeafSource,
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

proof fn equal_parts_make_equal_leaves(one: Seq<Vec<u8>>, other: Seq<Vec<u8>>)
    requires
        one.len() == other.len(),
        forall|index: int| 0 <= index < one.len() ==> (#[trigger] one[index])@ == other[index]@,
    ensures
        concatenate_leaves(one) == concatenate_leaves(other),
    decreases one.len(),
{
    if one.len() > 0 {
        assert forall|index: int| 0 <= index < one.drop_last().len()
            implies (#[trigger] one.drop_last()[index])@ == other.drop_last()[index]@ by {
            assert(one[index]@ == other[index]@);
        }
        equal_parts_make_equal_leaves(one.drop_last(), other.drop_last());
        assert(one[one.len() - 1]@ == other[one.len() - 1]@);
    }
}

/// The same rows at the same positions have one sequence of leaves, or both have none.
proof fn a_certificate_has_one_successor<'a, Row, Emit: Fn(&str, &str, i64, &'a Row) -> Vec<u8>>(
    source: LeafSource<'_>, prior: Seq<u8>, rollover: bool, rows: &'a [Row], emit: Emit,
    one: Option<Vec<u8>>, other: Option<Vec<u8>>,
)
    requires
        emitted_leaf_answers_once(source, rows, emit),
        active_certificate_successor_rule(source, prior, rollover, rows, emit, one),
        active_certificate_successor_rule(source, prior, rollover, rows, emit, other),
    ensures
        one is Some == other is Some,
        one matches Some(leaves) ==> other matches Some(also) && leaves@ == also@,
{
    if let (Some(leaves), Some(also)) = (one, other) {
        let first = choose|parts: Seq<Vec<u8>>| parts.len() == rows@.len() && emitted_rows(source, rows, emit, parts)
            && leaves@ == leaf_prefix(prior, rollover) + #[trigger] concatenate_leaves(parts);
        let second = choose|parts: Seq<Vec<u8>>| parts.len() == rows@.len() && emitted_rows(source, rows, emit, parts)
            && also@ == leaf_prefix(prior, rollover) + #[trigger] concatenate_leaves(parts);
        assert forall|index: int| 0 <= index < first.len() implies (#[trigger] first[index])@ == second[index]@ by {
            let place = (source.agent, source.incarnation, (source.last as int + index + 1) as i64, &rows[index]);
            assert(emit.ensures(place, first[index]));
            assert(emit.ensures(place, second[index]));
        }
        equal_parts_make_equal_leaves(first, second);
    }
}

}
