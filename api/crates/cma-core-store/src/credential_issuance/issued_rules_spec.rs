verus! {

pub open spec fn rollback_reads_mint_rule(revive: RolledBackRevive, reads: bool) -> bool {
    reads == (revive.kind is ReviveSandbox && revive.phase is FencingRollback && revive.same_sandbox
        && revive.generations.1 == Some(revive.generations.0) && revive.managed)
}

pub open spec fn stored_mint_same_place(mint: StoredMint<'_>) -> bool {
    mint.sandboxes.0@ == mint.sandboxes.1@ && mint.owners.0@ == mint.owners.1@
}

pub open spec fn stored_mint_same_request(mint: StoredMint<'_>) -> bool {
    &&& stored_mint_same_place(mint)
    &&& mint.generations.0 == mint.generations.1
    &&& mint.operations.0@ == mint.operations.1@
    &&& mint.fences.0 == mint.fences.1
}

pub open spec fn revived_mint_rule(mint: StoredMint<'_>, result: RevivedMint<'_>) -> bool {
    let older = stored_mint_same_place(mint) && mint.generations.0 < mint.generations.1;
    let own = stored_mint_same_request(mint) && mint.identity is Prepared;
    &&& result is NoDispatch <==> older
    &&& result is Unknown <==> own && mint.state is Unknown
    &&& result is Accepted <==> own && mint.state is Accepted
    &&& result matches RevivedMint::Unknown { provider_identity: provider, request_digest: request }
        ==> *mint.identity matches IssuanceIdentity::Prepared { provider_identity, request_digest }
            && *provider == provider_identity && *request == request_digest
    &&& result matches RevivedMint::Accepted { provider_identity: provider }
        ==> *mint.identity matches IssuanceIdentity::Prepared { provider_identity, .. }
            && *provider == provider_identity
}

pub open spec fn sealed_mint_named_rule(credential: SealedMint<'_>, named: bool) -> bool {
    named == (credential.sandboxes.0@ == credential.sandboxes.1@
        && credential.owners.0@ == credential.owners.1@
        && credential.generations.0 as int == credential.generations.1 as int
        && credential.same_source && credential.key_valid)
}

pub open spec fn create_reads_mint_rule(
    operation: IssuingOperation, generation: u64, managed: bool, reads: bool,
) -> bool {
    &&& reads ==> managed
    &&& managed ==> super::admission_rules::operation_issues_rule(operation, generation, reads)
}

pub open spec fn created_mint_rule(mint: StoredMint<'_>, request: Option<(&String, &String)>) -> bool {
    &&& request is Some <==> stored_mint_same_request(mint) && mint.state is Accepted
        && mint.identity is Prepared
    &&& request matches Some((provider, digest))
        ==> *mint.identity matches IssuanceIdentity::Prepared { provider_identity, request_digest }
            && *provider == provider_identity && *digest == request_digest
}

pub open spec fn opened_mint_published_rule(credential: OpenedMint<'_>, publishes: bool) -> bool {
    publishes == (credential.sandboxes.0@ == credential.sandboxes.1@
        && credential.owners.0@ == credential.owners.1@
        && credential.same_source && credential.same_authority && credential.fits_connection)
}

}
