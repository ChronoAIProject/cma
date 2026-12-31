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
    &&& ((result == Err(())) <==> repeated)
    &&& ((result == Ok(first)) <==> !repeated)
}

pub open spec fn attachment_declared_length_rule<E>(
    limit: usize, parsed: Result<usize, E>, result: Result<usize, AttachmentLengthRefusal>,
) -> bool {
    &&& ((result == Err(AttachmentLengthRefusal::Invalid)) <==> parsed.is_err())
    &&& ((result == Err(AttachmentLengthRefusal::TooLarge))
        <==> (if let Ok(length) = parsed { length > limit } else { false }))
    &&& (if let Ok(length) = parsed {
        ((result == Ok(length)) <==> length <= limit)
    } else {
        true
    })
}

pub open spec fn attachment_upload_body_rule<B, E, T>(
    observed: Result<Result<B, E>, T>, result: Result<B, AttachmentBodyRefusal<E>>,
) -> bool {
    match result {
        Ok(body) => observed == Ok(Ok(body)),
        Err(AttachmentBodyRefusal::Framing(error)) => observed == Ok(Err(error)),
        Err(AttachmentBodyRefusal::TimedOut) => observed.is_err(),
    }
}

pub open spec fn attachment_request_metadata_rule<K, Q, E, I>(
    key: Result<K, E>, query: Result<Q, I>, result: Result<(K, Q), AttachmentMetadataRefusal<E>>,
) -> bool {
    match result {
        Err(AttachmentMetadataRefusal::Key(error)) => key == Err(error),
        Err(AttachmentMetadataRefusal::Query) => key.is_ok() && query.is_err(),
        Ok((retained_key, retained_query)) => key == Ok(retained_key) && query == Ok(retained_query),
    }
}

pub open spec fn attachment_media_type_rule(media: Option<&str>, encoded: bool, result: Option<&str>) -> bool {
    &&& (result.is_none() <==> encoded)
    &&& (if let Some(original) = media {
        !encoded ==> result == Some(original)
    } else {
        !encoded ==> result == Some("application/octet-stream")
    })
}

pub open spec fn attachment_failure_rule<A, C>(
    failure: AttachmentFailure<A, C>, result: AttachmentReply<A, C>,
) -> bool {
    match result {
        AttachmentReply::Access(error) => failure == AttachmentFailure::Access(error),
        AttachmentReply::Capacity(error) => failure == AttachmentFailure::Capacity(error),
        AttachmentReply::Problem(status, code, detail) => {
            &&& ((status == 400 && code == "invalid_attachment"
                && detail == "Attachment metadata or body is invalid.") <==> (failure is Invalid))
            &&& ((status == 413 && code == "attachment_too_large"
                && detail == "Each attachment may contain at most 20 MiB.") <==> (failure is TooLarge))
            &&& ((status == 409 && code == "attachment_agent_not_ready"
                && detail == "The Agent environment must be active before uploading attachments.") <==> (failure is NotReady))
            &&& ((status == 409 && code == "attachment_runtime_upgrade_required"
                && detail == "This retained runtime does not support persistent attachment uploads. Use an Agent created with a supported runtime.") <==> (failure is Unsupported))
            &&& ((status == 409 && code == "attachment_conflict"
                && detail == "The upload key or Agent environment changed. Retry an uncertain upload using the original key and file.") <==> (failure is Conflict))
            &&& ((status == 503 && code == "attachment_unavailable"
                && detail == "Upload is temporarily unavailable. Retry with the original key and file.") <==> (failure is Unavailable))
            &&& !(failure is Access) && !(failure is Capacity)
        }
    }
}

}
