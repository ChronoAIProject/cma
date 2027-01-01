verus! {

pub open spec fn response_read_id_rule(id: Seq<u8>, allowed: bool) -> bool {
    allowed <==> 1 <= id.len() <= 256
}

pub open spec fn observation_command_batch_rule<Request, ReceiveError>(
    queued: usize, limit: usize, observed: &Option<Result<Request, ReceiveError>>,
    step: &ObservationCommandBatch<Request>,
) -> bool {
    match step {
        ObservationCommandBatch::Poll => queued < limit && observed is None,
        ObservationCommandBatch::Append(request) => queued < limit
            && (observed matches Some(Ok(received)) && request == received),
        ObservationCommandBatch::Dispatch => queued >= limit || observed matches Some(Err(_)),
    }
}

pub open spec fn observation_command_reply_rule<Record, Error>(
    found: &Option<Result<Record, Error>>, reply: &ObservationCommandReply<Record, Error>,
) -> bool {
    match reply {
        ObservationCommandReply::Retained(result) => found matches Some(original) && result == original,
        ObservationCommandReply::Missing => found is None,
    }
}

}
