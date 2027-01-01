verus! {

pub open spec fn erasure_late_mint_sandbox_rule(
    row: LateMintSandbox, issuance_sandbox: &str, issuance_owner: &str, allowed: bool,
) -> bool {
    let owns = row.sandbox@ == issuance_sandbox@ && row.owner@ == issuance_owner@;
    let fenced = row.issuance_fence matches Some(fence) && fence >= 1;
    let may_retire = row.status@ == "retiring"@ || row.status@ == "retired"@;
    allowed <==> (owns && fenced && row.managed && may_retire)
}

pub open spec fn erasure_late_mint_connection_rule(
    sealed: Option<&str>, supplied: Option<&str>, chosen: MintConnection,
) -> bool {
    let mismatch = sealed matches Some(fixed) && supplied matches Some(hint) && fixed@ != hint@;
    let selected = match sealed {
        Some(fixed) => Some(fixed@),
        None => match supplied {
            Some(hint) => Some(hint@),
            None => None,
        },
    };
    &&& (chosen is Refuse) == mismatch
    &&& match chosen {
        MintConnection::Continue(value) => match value {
            Some(value) => selected == Some(value@),
            None => selected is None,
        },
        MintConnection::Refuse => true,
    }
}

}

verus! {

pub open spec fn erasure_late_mint_issuance_rule(
    state: LateMintIssuanceState,
    prepared: Option<(&str, &str)>,
    chosen: Option<(&str, &str)>,
) -> bool {
    let admitted = state is Unknown && prepared is Some;
    &&& (chosen is Some) == admitted
    &&& match (prepared, chosen) {
        (Some((provider, request)), Some((actual_provider, actual_request))) =>
            provider@ == actual_provider@ && request@ == actual_request@,
        _ => true,
    }
}

pub open spec fn erasure_late_mint_reference_rule(
    credential: bool, fence: u64, next: MintReference,
) -> bool {
    match next {
        MintReference::WrongKind => !credential,
        MintReference::FenceOutOfRange => credential && fence > i64::MAX as u64,
        MintReference::ReadDebt(exact) => credential && exact as int == fence as int,
    }
}

pub open spec fn erasure_late_mint_target_rule(
    stored: Option<MintTarget>, expected: &MintTarget, matches: bool,
) -> bool {
    matches <==> (stored matches Some(identity)
        && identity.operation@ == expected.operation@
        && identity.provider@ == expected.provider@
        && identity.request@ == expected.request@)
}

pub open spec fn erasure_payable_mint_next_rule<C>(
    payable: bool, authority: Option<PayableMintAuthority<C>>, next: PayableMintNext<C>,
) -> bool {
    &&& (next is NextReference) == !payable
    &&& (next is ReadAuthority) == (payable && authority is None)
    &&& (next is MissingTarget) == (payable && authority matches Some(PayableMintAuthority::MissingTarget))
    &&& match next {
        PayableMintNext::Use(connection) => match authority {
            Some(PayableMintAuthority::Legacy) => connection is None,
            Some(PayableMintAuthority::Bound(bound)) => connection == bound,
            _ => false,
        },
        _ => true,
    }
}

}
