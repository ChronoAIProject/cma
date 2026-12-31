verus! {

pub open spec fn outbox_row_class_rule(
    kind: CompensationDebtKind, native_mint: bool, class: OutboxRowClass,
) -> bool {
    match class {
        OutboxRowClass::MintGuard => kind is CredentialRevoke && native_mint,
        OutboxRowClass::CredentialRevoke => kind is CredentialRevoke && !native_mint,
        OutboxRowClass::PoolClaimCleanup => kind is PoolClaimCleanup,
        OutboxRowClass::Other => kind is ChannelUnbind || kind is HomeStorageRelease,
    }
}

pub open spec fn native_debt_payload_route_rule(
    kind: CompensationDebtKind, fields: usize, mint: bool, reservation: bool,
    targets: bool, route: NativeDebtPayloadRoute,
) -> bool {
    let reservation_only = fields == 1 && reservation;
    match route {
        NativeDebtPayloadRoute::MintGuard => kind is CredentialRevoke && mint,
        NativeDebtPayloadRoute::CredentialTargets => kind is CredentialRevoke && !mint,
        NativeDebtPayloadRoute::ChannelTargets => kind is ChannelUnbind,
        NativeDebtPayloadRoute::HomeReservation => kind is HomeStorageRelease && reservation_only,
        NativeDebtPayloadRoute::HomeGroup => kind is HomeStorageRelease && !reservation_only && targets,
        NativeDebtPayloadRoute::ConfirmedHome => kind is HomeStorageRelease && !reservation_only && !targets,
        NativeDebtPayloadRoute::PoolClaim => kind is PoolClaimCleanup,
    }
}

pub open spec fn historical_debt_payload_route_rule(
    kind: CompensationDebtKind, route: HistoricalDebtPayloadRoute,
) -> bool {
    kind == match route {
        HistoricalDebtPayloadRoute::Credential => CompensationDebtKind::CredentialRevoke,
        HistoricalDebtPayloadRoute::Home => CompensationDebtKind::HomeStorageRelease,
        HistoricalDebtPayloadRoute::InvalidChannel => CompensationDebtKind::ChannelUnbind,
        HistoricalDebtPayloadRoute::InvalidPoolClaim => CompensationDebtKind::PoolClaimCleanup,
    }
}

pub open spec fn debt_targets_envelope_rule(fields: usize, targets: bool, valid: bool) -> bool {
    !valid <==> fields != 1 || !targets
}

pub open spec fn historical_mint_present_rule(operation: bool, provider: bool, digest: bool, present: bool) -> bool {
    !present <==> !operation && !provider && !digest
}

pub open spec fn debt_resource_kind_rule(kind: CompensationDebtKind, sandbox: bool, admitted: bool) -> bool {
    !admitted <==> !sandbox && !(kind is ChannelUnbind)
}

pub open spec fn debt_target_collision_rule(existing: Option<bool>, action: DebtTargetCollision) -> bool {
    existing == match action {
        DebtTargetCollision::Insert => None,
        DebtTargetCollision::Duplicate => Some(true),
        DebtTargetCollision::Conflict => Some(false),
    }
}

pub open spec fn historical_issuance_flag_rule(observed: Result<Option<bool>, ()>, result: Result<bool, ()>) -> bool {
    match result {
        Err(()) => observed is Err,
        Ok(false) => observed == Ok(None) || observed == Ok(Some(false)),
        Ok(true) => observed == Ok(Some(true)),
    }
}

pub open spec fn historical_key_array_rule(observed: Option<bool>, route: HistoricalKeyArray) -> bool {
    observed == match route {
        HistoricalKeyArray::Empty => None,
        HistoricalKeyArray::Decode => Some(true),
        HistoricalKeyArray::Invalid => Some(false),
    }
}

pub open spec fn positive_channel_binding_version_rule(version: u64, valid: bool) -> bool {
    !valid <==> version == 0
}

pub open spec fn stored_source_key_matches_rule(recorded: Option<&str>, expected: &str, linked: bool) -> bool {
    linked <==> recorded is Some && recorded.unwrap()@ == expected@
}

pub open spec fn row_link_identity_rule(
    key: Option<&str>, recorded: Option<RetirementPlanLink<'_>>,
    expected_key: &str, expected: RetirementPlanLink<'_>, linked: bool,
) -> bool {
    linked <==> (key is Some && key.unwrap()@ == expected_key@
        && recorded is Some && recorded.unwrap().operation@ == expected.operation@
        && recorded.unwrap().fence == expected.fence)
}

pub open spec fn row_link_admission_rule(linked: bool, included: bool, admitted: bool) -> bool {
    admitted <==> linked && included
}

pub open spec fn row_target_is_original(mint: RetirementMintTarget<'_>, target: Option<RetirementMintTarget<'_>>) -> bool {
    target is Some && target.unwrap().operation@ == mint.operation@
        && target.unwrap().provider@ == mint.provider@ && target.unwrap().digest@ == mint.digest@
}

pub open spec fn row_mint_included_rule(mint: RetirementMintTarget<'_>, targets: &[Option<RetirementMintTarget<'_>>], included: bool) -> bool {
    included <==> (exists|i: int| 0 <= i < targets@.len() && row_target_is_original(mint, targets@[i]))
}

pub open spec fn debt_has_payable_targets_rule(count: usize, payable: bool) -> bool {
    payable <==> count > 0
}

}
