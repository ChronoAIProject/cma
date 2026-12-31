verus! {

pub open spec fn canonical_answer_event(answer: Seq<u8>) -> bool {
    let digits = answer.skip(6);
    &&& answer.len() > 6
    &&& answer.take(6) == seq![b'e', b'v', b'e', b'n', b't', b':']
    &&& b'1' <= digits[0] <= b'9'
    &&& crate::entry_timestamp_text(digits)
    &&& crate::creation_key::decimal_day_value(digits) > 0
}

pub open spec fn answer_event_sequence_rule(answer: Seq<u8>, sequence: Option<u64>) -> bool {
    &&& (sequence.is_some() <==> canonical_answer_event(answer))
    &&& (sequence.is_some() ==> sequence.unwrap() as int == crate::creation_key::decimal_day_value(answer.skip(6)))
}

pub open spec fn delivery_task_id_rule(task: Seq<u8>, allowed: bool) -> bool {
    &&& (allowed ==> 1 <= task.len() <= 80)
    &&& (1 <= task.len() <= 80 ==> allowed)
}

}
