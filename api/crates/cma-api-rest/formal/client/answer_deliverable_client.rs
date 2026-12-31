use cma_api_rest::answer_deliverable_rules::{answer_event_sequence, delivery_task_id_allowed};
use vstd::prelude::*;

verus! {

pub fn check_answer_event_sequence(answer: &[u8]) {
    let result = answer_event_sequence(answer);
    let exact: &[u8] = &[b'e', b'v', b'e', b'n', b't', b':', b'1'];
    let padded: &[u8] = &[b'e', b'v', b'e', b'n', b't', b':', b'0', b'1'];
    let first = answer_event_sequence(exact);
    let leading_zero = answer_event_sequence(padded);
    proof {
        let one = seq![b'1'];
        assert(exact@ =~= seq![b'e', b'v', b'e', b'n', b't', b':', b'1']);
        assert(padded@ =~= seq![b'e', b'v', b'e', b'n', b't', b':', b'0', b'1']);
        assert(exact@.take(6) =~= seq![b'e', b'v', b'e', b'n', b't', b':']);
        assert(exact@.skip(6) =~= one);
        assert(padded@.skip(6) =~= seq![b'0', b'1']);
        assert forall|i: int| 0 <= i < one.len() implies b'0' <= #[trigger] one[i] <= b'9' by {
            assert(i == 0);
        }
        assert(cma_api_rest::entry_timestamp_digits(one) == one);
        assert(one.drop_last() =~= Seq::<u8>::empty());
        assert(one.last() == b'1');
        reveal_with_fuel(cma_api_rest::creation_key::decimal_day_value, 2);
        assert(cma_api_rest::creation_key::decimal_day_value(one) == 1);
        assert(cma_api_rest::entry_timestamp_text(one));
    }
    assert(first == Some(1u64) && (result.is_some() ==> result.unwrap() as int == cma_api_rest::creation_key::decimal_day_value(answer@.skip(6)))); // checks answer_event_sequence_rule with answer_deliverable_client::check_answer_event_sequence in answer_event_ids_use_canonical_positive_u64
    assert(leading_zero.is_none());
}

pub fn check_delivery_task_id(task: &[u8]) {
    let actual = delivery_task_id_allowed(task);
    let max = delivery_task_id_allowed(&[b'x'; 80]);
    let oversized = delivery_task_id_allowed(&[b'x'; 81]);
    assert(actual == (1 <= task@.len() <= 80) && max && !oversized); // checks delivery_task_id_rule with answer_deliverable_client::check_delivery_task_id in delivery_task_id_limits_the_original_utf8_bytes
}

}
