verus! {

pub open spec fn binding_admission_action_rule<F>(fence: Option<F>, result: &BindingAdmission<F>) -> bool {
    match result {
        BindingAdmission::Fence(authority) => fence == Some(*authority),
        BindingAdmission::Unbound => fence.is_none(),
    }
}

pub open spec fn binding_read_address_rule(id: &str, result: (&str, &str)) -> bool {
    result.0@ == "_id"@ && result.1@ == id@
}

pub open spec fn binding_document_address_rule(id: &str, schema: i64, result: ((&str, &str), (&str, i64))) -> bool {
    result.0.0@ == "_id"@ && result.0.1@ == id@
        && result.1.0@ == "document_schema_version"@ && result.1.1 == schema
}

pub open spec fn binding_admission_child_rule(
    binding: &str, generation: u64, conversation: Option<&str>, result: Option<(&str, &str, u64, &str)>,
) -> bool {
    match result {
        Some((field, parent, version, child)) => field@ == "_id"@ && parent@ == binding@
            && version == generation && (conversation matches Some(id) && child@ == id@),
        None => conversation.is_none(),
    }
}

pub open spec fn binding_admission_read_rule<T, E>(
    observation: &Option<Result<T, E>>, result: &Result<T, BindingReadError<E>>,
) -> bool {
    match result {
        Ok(row) => *observation == Some(Ok(*row)),
        Err(BindingReadError::Decode(error)) => *observation == Some(Err(*error)),
        Err(BindingReadError::Missing) => observation.is_none(),
    }
}

#[verifier::prophetic]
pub open spec fn binding_abort_rule<T, D, F: FnOnce(Result<T, D>) -> T>(
    aborted: &Result<T, D>, convert: F, result: &T,
) -> bool {
    match aborted {
        Ok(domain) => result == domain,
        Err(_) => convert.ensures((*aborted,), *result),
    }
}

pub open spec fn binding_envelope_rule(revision: i64, generation: i64, pending: bool, result: &BindingEnvelope) -> bool {
    result.revision.0@ == "revision"@ && result.revision.1 == revision
        && result.generation.0@ == "generation"@ && result.generation.1 == generation
        && result.pending.0@ == "pending"@ && result.pending.1 == pending && result.record@ == "record"@
}

pub open spec fn binding_reset_decode_rule<T, E>(observation: &Option<Result<T, E>>, result: &Result<Option<T>, &str>) -> bool {
    match result {
        Ok(None) => observation.is_none(),
        Ok(Some(state)) => *observation == Some(Ok(*state)),
        Err(reason) => reason@ == "invalid conversation reset state"@
            && (*observation matches Some(Err(_))),
    }
}

}
