verus! {

pub open spec fn rollback_reads_mint_rule(revive: RolledBackRevive<'_>, reads: bool) -> bool {
    let eligible = revive.kind is ReviveSandbox && revive.phase is FencingRollback
        && revive.generations.1 as int == revive.generations.0 as int + 1
        && (revive.source is Managed || revive.source is ManagedConnection);
    reads == (eligible && revive.sandboxes.0@ == revive.sandboxes.1@)
}

pub open spec fn issued_row_rule<T, E>(observed: Option<T>, missing: E, result: Result<T, E>) -> bool {
    match observed {
        Some(row) => result == Ok(row),
        None => result == Err(missing),
    }
}

pub open spec fn after_revive_issuance_rule(
    observed: Option<StoredReviveMint<'_>>, counter_present: bool, counter: Option<i64>,
    action: ReviveIssuanceAction<'_>,
) -> bool {
    match observed {
        None => {
            let no_reservation = !counter_present || counter == Some(0i64);
            if no_reservation { action is NoDispatch } else { action is Conflict }
        },
        Some(mint) => {
            let lineage = mint.sandboxes.0@ == mint.sandboxes.1@ && mint.owners.0@ == mint.owners.1@;
            let older = lineage && mint.generations.0 < mint.generations.1;
            let own = lineage && mint.generations.0 == mint.generations.1
                && mint.operations.0@ == mint.operations.1@ && mint.fences.0 == mint.fences.1
                && mint.request is Some;
            &&& action is NoDispatch <==> older
            &&& action is Unknown <==> own && !mint.accepted
            &&& action is ReadCredential <==> own && mint.accepted
            &&& action matches ReviveIssuanceAction::Unknown {
                operation, provider_identity: provider, request_digest: request,
            } ==> operation@ == mint.operations.0@ && mint.request == Some((provider, request))
            &&& action matches ReviveIssuanceAction::ReadCredential { provider_identity: provider }
                ==> mint.request matches Some((issuer, _)) && provider == issuer
        },
    }
}

pub open spec fn issued_credential_sources_match(
    recorded: IssuedCredentialSource<'_>, expected: IssuedCredentialSource<'_>,
) -> bool {
    match recorded {
        IssuedCredentialSource::Managed => expected is Managed,
        IssuedCredentialSource::ManagedConnection { service, connection, access, repository } =>
            expected matches IssuedCredentialSource::ManagedConnection {
                service: expected_service, connection: expected_connection,
                access: expected_access, repository: expected_repository,
            } && service@ == expected_service@ && connection@ == expected_connection@
                && access == expected_access && repository@ == expected_repository@,
        IssuedCredentialSource::Provided(key) =>
            expected matches IssuedCredentialSource::Provided(expected_key) && key@ == expected_key@,
        IssuedCredentialSource::Binding { id, tool_endpoint } =>
            expected matches IssuedCredentialSource::Binding {
                id: expected_id, tool_endpoint: expected_endpoint,
            } && id@ == expected_id@
                && (tool_endpoint is None <==> expected_endpoint is None)
                && (tool_endpoint matches Some(endpoint) ==> expected_endpoint matches Some(target) && endpoint@ == target@),
    }
}

pub open spec fn sealed_mint_custody_rule(
    sandboxes: (&str, &str), owners: (&str, &str), generations: (i64, u64),
    sources: (IssuedCredentialSource<'_>, IssuedCredentialSource<'_>), key_valid: bool, named: bool,
) -> bool {
    named == (sandboxes.0@ == sandboxes.1@ && owners.0@ == owners.1@
        && generations.0 as int == generations.1 as int
        && issued_credential_sources_match(sources.0, sources.1) && key_valid)
}

}
