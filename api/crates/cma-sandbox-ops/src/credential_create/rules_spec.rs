verus! {
pub open spec fn credential_create_route_rule(
    source: CredentialSourceIdentity,
    pending: Option<u64>,
    committed: u64,
    result: CreateCredentialRoute,
) -> bool {
    let supplied = source is Provided || source is Binding;
    &&& (result == CreateCredentialRoute::Read(committed) <==> supplied)
    &&& (result == CreateCredentialRoute::Mint(1) <==> !supplied && pending.is_none() && committed == 0)
    &&& (result == CreateCredentialRoute::Refuse <==> !supplied && (pending.is_some() || committed > 0))
}
}
