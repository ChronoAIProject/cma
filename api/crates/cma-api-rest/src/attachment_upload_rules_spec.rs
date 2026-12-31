verus! {

pub open spec fn attachment_chunk_rule(
    limit: usize, declared: Option<usize>, received: usize, incoming: usize,
    result: AttachmentChunk,
) -> bool {
    let total = received as int + incoming as int;
    let positive = incoming != 0;
    let hard_refusal = positive && total > limit;
    let declared_refusal = positive && declared.is_some() && total > declared.unwrap();
    &&& ((result is TooLarge) <==> hard_refusal)
    &&& ((result is WrongLength) <==> (!hard_refusal && declared_refusal))
    &&& ((result is Accept) <==> (!hard_refusal && !declared_refusal))
}

pub open spec fn attachment_body_complete_rule(
    declared: Option<usize>, received: usize, result: bool,
) -> bool {
    result <==> (declared.is_none() || declared == Some(received))
}

pub open spec fn attachment_header_rule<T>(
    first: Option<T>, repeated: bool, result: Result<Option<T>, ()>,
) -> bool {
    &&& (result.is_err() <==> repeated)
    &&& (result.is_ok() ==> result == Ok(first))
}

pub open spec fn attachment_declared_length_rule<E>(
    limit: usize, parsed: Result<usize, E>, result: Result<usize, AttachmentLengthRefusal>,
) -> bool {
    &&& ((result == Err(AttachmentLengthRefusal::Invalid)) <==> parsed.is_err())
    &&& ((result == Err(AttachmentLengthRefusal::TooLarge))
        <==> (if let Ok(length) = parsed { length > limit } else { false }))
    &&& match result {
        Ok(length) => parsed == Ok(length) && length <= limit,
        Err(_) => true,
    }
}

}
