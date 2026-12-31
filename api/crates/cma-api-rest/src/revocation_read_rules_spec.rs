verus! {

pub open spec fn revocation_reference_rule<I,O,S>(
    resource: RevocationResource<I>, operation: O, share: S, revision: u64, result: RevocationReference<I,O,S>,
) -> bool {
    &&& result.operation == operation
    &&& result.share == share
    &&& result.revision == revision
    &&& (match resource {
        RevocationResource::Agent(id) => result.kind == "agent" && result.identity == id,
        RevocationResource::Sandbox(id) => result.kind == "sandbox" && result.identity == id,
    })
}

pub open spec fn revocation_read_query_rule<Q,E>(query: Result<Q,E>, result: Option<Q>) -> bool {
    &&& (result.is_some() <==> query is Ok)
    &&& (result.is_some() ==> result.unwrap() == query->Ok_0)
}

pub open spec fn revocation_read_service_rule<R,S,E>(
    selector: Result<R,E>, service: Option<S>, result: Result<(R,S),RevocationReadError<E>>,
) -> bool {
    &&& (selector is Err ==> result == Err(RevocationReadError::Selector(selector->Err_0)))
    &&& (result == Err(RevocationReadError::Disabled) <==> selector is Ok && service.is_none())
    &&& (result is Ok <==> selector is Ok && service.is_some())
    &&& (result is Ok ==> result->Ok_0 == (selector->Ok_0,service.unwrap()))
}

}
