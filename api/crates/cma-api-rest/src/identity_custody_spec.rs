verus! {

pub open spec fn required_observation_rule<T, E>(
    value: Option<T>, refusal: E, result: Result<T, E>,
) -> bool {
    &&& (result is Err <==> value.is_none())
    &&& (result is Ok ==> value == Some(result->Ok_0))
    &&& (result is Err ==> result->Err_0 == refusal)
}

pub open spec fn middleware_authorization_rule(
    observed: Option<Authorization>, result: Authorization,
) -> bool {
    &&& (observed.is_none() ==> cma_types::authz::granted_set(&result) == Set::empty())
    &&& (observed.is_some() ==> observed == Some(result))
}

pub open spec fn optional_caller_rule<T, E>(observed: Result<T, E>, result: Option<T>) -> bool {
    &&& (result.is_some() <==> observed.is_ok())
    &&& (result.is_some() ==> observed == Ok(result.unwrap()))
}

pub open spec fn optional_resource_rule(context_present: bool, result: ResourceExtraction) -> bool {
    (result is Required) <==> context_present
}

pub open spec fn request_handoff_rule<P, D>(
    permit: Option<P>, drain: Option<D>, result: RequestHandoff<P, D>,
) -> bool {
    &&& (result is Unscoped <==> permit.is_none())
    &&& (result is Scoped <==> permit.is_some() && drain.is_none())
    &&& (result is ScopedWithDrain <==> permit.is_some() && drain.is_some())
    &&& (if let RequestHandoff::Unscoped(unused) = result { unused == drain } else { true })
    &&& (if let RequestHandoff::Scoped(held) = result { permit == Some(held) } else { true })
    &&& (if let RequestHandoff::ScopedWithDrain(held, signal) = result {
        permit == Some(held) && drain == Some(signal)
    } else {
        true
    })
}

pub open spec fn legacy_command_source_rule(
    actor: &ResourceActor, result: Option<LegacyCommandSource>,
) -> bool {
    let direct_api = if let ResourceActor::Api { delegation_id, .. } = actor {
        delegation_id.is_none()
    } else {
        false
    };
    &&& (result == Some(LegacyCommandSource::UserInterface) <==> actor is Human)
    &&& (result == Some(LegacyCommandSource::Api) <==> direct_api)
    &&& (result.is_none() <==> !(actor is Human) && !direct_api)
}

pub open spec fn legacy_command_receipt(receipt: LegacyCommandReceipt) -> (
    Seq<char>, Seq<char>, Option<Seq<char>>, Seq<char>, u64, u64,
) {
    (
        receipt.command_id@,
        receipt.agent_id@,
        match receipt.response_id {
            Some(id) => Some(id@),
            None => None,
        },
        receipt.admitted_at@,
        receipt.agent_order,
        receipt.event_cursor,
    )
}

pub open spec fn legacy_command_binding_rule(
    original: LegacyCommandReceipt,
    observed: LegacyCommandReceipt,
    turn: Option<u64>,
    operation: Option<u64>,
    result: LegacyCommandBinding,
) -> bool {
    let same = legacy_command_receipt(original) == legacy_command_receipt(observed);
    let complete = turn.is_some() && operation.is_some();
    &&& (result is WrongReceipt <==> !same)
    &&& (result is Bound <==> same && complete)
    &&& (result is Unbound <==> same && !complete)
    &&& (if let LegacyCommandBinding::Bound(turn_cursor, operation_cursor) = result {
        turn == Some(turn_cursor) && operation == Some(operation_cursor)
    } else {
        true
    })
}

pub open spec fn legacy_command_key_rule<E>(
    count: usize, first: Option<Result<&str, E>>, result: LegacyCommandKey,
) -> bool {
    let readable = first.is_some() && first.unwrap().is_ok();
    &&& (result is Generate <==> count <= 1 && first.is_none())
    &&& (result is Retain <==> count <= 1 && readable)
    &&& (result is Refuse <==> count > 1 || first.is_some() && !readable)
    &&& (if let LegacyCommandKey::Retain(key) = result {
        first == Some(Ok(key))
    } else {
        true
    })
}

#[verifier::prophetic]
pub open spec fn grant_iterator_items<I: Iterator>(iter: &I) -> Seq<I::Item> {
    vstd::std_specs::iter::IteratorSpec::remaining(iter)
}

pub open spec fn grant_iterator_laws<I: Iterator>(iter: &I) -> bool {
    vstd::std_specs::iter::IteratorSpec::obeys_prophetic_iter_laws(iter)
}

pub open spec fn request_caller_identity_rule(
    request_subject: Seq<char>, request_grants: Seq<cma_types::Capability>,
    context_subject: Seq<char>, context_grants: Seq<cma_types::Capability>, result: bool,
) -> bool {
    result <==> request_subject == context_subject && request_grants == context_grants
}

pub open spec fn command_inputs_rule<C, S>(
    credential: Option<C>, service: Option<S>, result: Result<(C, S), CommandInputRefusal>,
) -> bool {
    &&& (result == Err(CommandInputRefusal::MissingCredential) <==> credential.is_none())
    &&& (result == Err(CommandInputRefusal::MissingService)
        <==> credential.is_some() && service.is_none())
    &&& (result is Ok <==> credential.is_some() && service.is_some())
    &&& (result is Ok ==> credential == Some(result->Ok_0.0) && service == Some(result->Ok_0.1))
}

}
