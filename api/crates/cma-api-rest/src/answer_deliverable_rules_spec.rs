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

pub open spec fn deliverable_access_fields_rule<C, R, K, T, E>(
    caller: C, resource: Option<(R, Option<K>)>, token: Result<T, E>,
    result: Result<DeliverableAccessFields<C, R, K, T>, E>,
) -> bool {
    &&& (token is Err ==> result == Err(token->Err_0))
    &&& (token is Ok ==> result is Ok)
    &&& (result is Ok ==> {
        let access = result->Ok_0;
        &&& access.caller == caller
        &&& access.document_token == token->Ok_0
        &&& (resource.is_none() ==> access.context.is_none() && access.credential.is_none())
        &&& (resource.is_some() ==> access.context == Some(resource.unwrap().0)
            && access.credential == resource.unwrap().1)
    })
}

pub open spec fn deliverable_privacy_headers_rule(headers: Seq<(&str, &str)>) -> bool {
    &&& headers.len() == 3
    &&& headers[0].0@ == "cache-control"@
    &&& headers[0].1@ == "private, no-store"@
    &&& headers[1].0@ == "x-content-type-options"@
    &&& headers[1].1@ == "nosniff"@
    &&& headers[2].0@ == "referrer-policy"@
    &&& headers[2].1@ == "no-referrer"@
}

pub open spec fn deliverable_response_rule<R, E>(observed: Result<R, E>, response: Option<R>) -> bool {
    &&& ((response.is_none()) <==> (observed is Err))
    &&& (observed is Ok ==> response == Some(observed->Ok_0))
}

pub open spec fn delivery_task_identifier_rule(task: String, result: Option<String>) -> bool {
    let bytes = vstd::utf8::encode_utf8(task@);
    &&& (result.is_some() <==> 1 <= bytes.len() <= 80)
    &&& (result.is_some() ==> result == Some(task))
}

}
