verus! {

pub open spec fn document_expected_status(reason: DocumentRefusal) -> u16 {
    use DocumentRefusal::*;
    match reason {
        AccountDeletionInProgress => 403,
        ShareRecipientUnavailable | Conflict | IdempotencyConflict => 409,
        InvalidShareRecipient | Invalid | SourceTooLarge => 400,
        RecipientDirectoryUnavailable | Unavailable | Corrupt => 503,
        NotFound => 404,
        Capacity | QuotaExceeded { .. } => 429,
    }
}

pub open spec fn document_expected_code(reason: DocumentRefusal) -> &'static str {
    use DocumentRefusal::*;
    match reason {
        AccountDeletionInProgress => "account_deletion_in_progress",
        ShareRecipientUnavailable => "share_recipient_unavailable",
        InvalidShareRecipient => "invalid_share_recipient",
        RecipientDirectoryUnavailable => "recipient_directory_unavailable",
        Invalid | SourceTooLarge => "invalid_document_request",
        NotFound => "document_not_found",
        Conflict => "document_revision_conflict",
        IdempotencyConflict => "idempotency_key_reused",
        Capacity | QuotaExceeded { .. } => "document_capacity",
        Unavailable | Corrupt => "document_unavailable",
    }
}

pub open spec fn document_refusal_rule(reason: DocumentRefusal, result: (u16, &'static str)) -> bool {
    &&& result.0 == document_expected_status(reason)
    &&& result.1 == document_expected_code(reason)
}

pub open spec fn document_limit_reasons_rule(reason: DocumentRefusal, result: [Option<DocumentLimit>;3]) -> bool {
    use DocumentLimit::*;
    &&& (reason is Capacity ==> result@[0] == Some(Other))
    &&& (reason is SourceTooLarge ==> result@[0] == Some(DocumentSourceBytes))
    &&& (match reason {
        DocumentRefusal::QuotaExceeded {document_count,retained_bytes,retained_objects} => {
            &&& (result@[0] == Some(DocumentCount) <==> document_count)
            &&& (result@[0].is_some() <==> document_count)
            &&& (result@[1] == Some(RetainedBytes) <==> retained_bytes)
            &&& (result@[1].is_some() <==> retained_bytes)
            &&& (result@[2] == Some(RetainedObjects) <==> retained_objects)
            &&& (result@[2].is_some() <==> retained_objects)
        },
        _ => true,
    })
    &&& (!(reason is QuotaExceeded) ==> result@[1].is_none() && result@[2].is_none())
    &&& (!(reason is QuotaExceeded) && !(reason is Capacity) && !(reason is SourceTooLarge) ==> result@[0].is_none())
}

pub open spec fn quota_projection_rule(snapshot: QuotaObservation, deletion_available: bool, result: QuotaProjection) -> bool {
    &&& result.deletion_available == deletion_available
    &&& (snapshot is Disabled <==> result.state == QuotaState::Disabled)
    &&& (snapshot is NotReady <==> result.state == QuotaState::NotReady)
    &&& (snapshot is Ready <==> result.state == QuotaState::Ready)
    &&& (result.measures.is_some() <==> snapshot is Ready)
    &&& (match snapshot {
        QuotaObservation::Ready {usage, limits, reclaim} => {
            &&& result.measures.unwrap()@[0] == (usage@[0], limits@[0])
            &&& result.measures.unwrap()@[1] == (usage@[1], limits@[1])
            &&& result.measures.unwrap()@[2] == (usage@[2], limits@[2])
            &&& result.reclaim == reclaim
        },
        _ => true,
    })
    &&& (!(snapshot is Ready) ==> result.reclaim.is_none())
}

pub open spec fn document_observation_rule<T,E>(observed: Result<T,E>, result: Option<T>) -> bool {
    &&& (result.is_some() <==> observed is Ok)
    &&& (result.is_some() ==> result.unwrap() == observed->Ok_0)
}

pub open spec fn document_read_inputs_rule<Q,T,QE,TE>(
    query: Result<Q,QE>, token: Result<T,TE>, result: Result<(Q,T),DocumentReadInputError<QE,TE>>,
) -> bool {
    &&& (query is Err ==> result == Err(DocumentReadInputError::Query(query->Err_0)))
    &&& (query is Ok && token is Err ==> result == Err(DocumentReadInputError::Token(token->Err_0)))
    &&& (result is Ok <==> query is Ok && token is Ok)
    &&& (result is Ok ==> result->Ok_0 == (query->Ok_0,token->Ok_0))
}

pub open spec fn document_revision_cursor_rule<E>(cursor: Option<Result<u64,E>>, result: Option<u64>) -> bool {
    &&& (result.is_none() <==> cursor.is_some() && cursor.unwrap() is Err)
    &&& (cursor.is_none() ==> result == Some(0))
    &&& (cursor.is_some() && cursor.unwrap() is Ok ==> result == Some(cursor.unwrap()->Ok_0))
}

}
