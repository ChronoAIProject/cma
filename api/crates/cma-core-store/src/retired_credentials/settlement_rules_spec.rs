verus! {

pub open spec fn retired_parent_rule(parent: RetiredParent<'_>, settles: bool) -> bool {
    settles == (parent.sandboxes.0@ == parent.sandboxes.1@
        && parent.owners.0@ == parent.owners.1@
        && (parent.status is Retiring || parent.status is Retired)
        && parent.managed && parent.named)
}

pub open spec fn retired_issuance_rule(sandboxes: (&str, &str), owners: (&str, &str), belongs: bool) -> bool {
    belongs == (sandboxes.0@ == sandboxes.1@ && owners.0@ == owners.1@)
}

pub open spec fn accepted_generation_rule(issuer: &str, recorded: Option<RecordedMint<'_>>, generation: Option<u64>) -> bool {
    let named = recorded matches Some(issuance) && issuance.state is Accepted
        && (*issuance.identity matches IssuanceIdentity::Prepared { provider_identity, .. }
            && provider_identity@ == issuer@);
    generation == (if named { Some((recorded->0).generation) } else { None })
}

pub open spec fn names_recorded_rule(
    mint: Option<(&str, &str)>, sealed: Option<SealedMint<'_>>, recorded: RecordedMint<'_>, named: bool,
) -> bool {
    named == {
        ||| sealed is Some && (sealed->0).generation == recorded.generation
        ||| sealed is Some && (sealed->0).operation@ == recorded.operation@
        ||| mint is Some && (mint->0).0@ == recorded.operation@
    }
}

pub open spec fn agrees_with_recorded_rule(
    issuer: &str, mint: Option<(&str, &str)>, sealed: Option<SealedMint<'_>>, recorded: RecordedMint<'_>, agrees: bool,
) -> bool {
    agrees == (*recorded.identity matches IssuanceIdentity::Prepared { provider_identity, request_digest }
        && issuer@ == provider_identity@
        && (mint is Some ==> (mint->0).0@ == recorded.operation@)
        && (mint is Some ==> (mint->0).1@ == request_digest@)
        && (sealed is Some ==> (sealed->0).generation == recorded.generation
            && (sealed->0).operation@ == recorded.operation@
            && (sealed->0).digest@ == request_digest@)
        && recorded.same_grant)
}

pub open spec fn retired_issuer<'a>(target: RetiredTarget<'a>) -> &'a str {
    match target {
        RetiredTarget::Mint { issuer, .. } => issuer,
        RetiredTarget::Key { issuer, .. } => issuer,
    }
}

pub open spec fn retired_mint<'a>(target: RetiredTarget<'a>) -> Option<(&'a str, &'a str)> {
    match target {
        RetiredTarget::Mint { operation, digest, .. } => Some((operation, digest)),
        RetiredTarget::Key { .. } => None,
    }
}

pub open spec fn retired_generation_rule(
    target: RetiredTarget<'_>, sealed: Option<SealedMint<'_>>, recorded: Option<RecordedMint<'_>>, generation: RetiredGeneration,
) -> bool {
    let (issuer, mint) = (retired_issuer(target), retired_mint(target));
    let malformed = target matches RetiredTarget::Key { valid, .. } && !valid;
    let disagrees = recorded is Some
        && names_recorded_rule(mint, sealed, recorded->0, true)
        && agrees_with_recorded_rule(issuer, mint, sealed, recorded->0, false);
    if malformed {
        generation is Refused
    } else if target is Key && sealed is None {
        generation matches RetiredGeneration::Known(known) && accepted_generation_rule(issuer, recorded, known)
    } else if disagrees {
        generation is Refused
    } else {
        generation == RetiredGeneration::Known(if sealed is Some { Some((sealed->0).generation) } else { None })
    }
}

pub open spec fn supplied_removal_rule(managed: bool, revocation: Option<bool>, step: SuppliedRemoval) -> bool {
    &&& step is Remove <==> !managed && revocation == Some(false)
    &&& step is ReadRevocations <==> !managed && revocation is None
}

pub open spec fn supplied_row_rule(row: SuppliedRow<'_>, matches: bool) -> bool {
    matches == (row.schema == 1
        && row.ids.0@ == row.ids.1@
        && row.sandboxes.0@ == row.sandboxes.1@
        && row.owners.0@ == row.owners.1@
        && row.same_source && row.accepted)
}

pub open spec fn debt_names_rule(
    kind: CompensationDebtKind, payload: DebtPayloadShape, recorded: Option<bool>, names: DebtNames,
) -> bool {
    let revokes = kind is CredentialRevoke;
    let names_credentials = payload is Listed
        || (payload matches DebtPayloadShape::Migrated { request: true, keys: 0, unobserved: false });
    &&& names is Refused <==> !revokes
    &&& names is Named <==> revokes && names_credentials && recorded != Some(false)
}

pub open spec fn retirement_target_matches(retained: &CredentialTarget, requested: &CredentialTarget) -> bool {
    match (retained, requested) {
        (
            CredentialTarget::Mint { mint_op_id, provider_identity, request_digest },
            CredentialTarget::Mint { mint_op_id: operation, provider_identity: provider, request_digest: digest },
        ) => (mint_op_id@, provider_identity@, request_digest@) == (operation@, provider@, digest@),
        (
            CredentialTarget::Key { provider_identity, provider_key_id },
            CredentialTarget::Key { provider_identity: provider, provider_key_id: key },
        ) => (provider_identity@, provider_key_id@) == (provider@, key@),
        _ => false,
    }
}

pub open spec fn retirement_target_equal_rule(retained: &CredentialTarget, requested: &CredentialTarget, equal: bool) -> bool {
    equal <==> retirement_target_matches(retained, requested)
}

pub open spec fn sealed_target_position_rule<Grant>(
    entries: Seq<SealedCredentialTargetAuthority<Grant>>, requested: &CredentialTarget, chosen: Option<usize>,
) -> bool {
    match chosen {
        Some(index) => index < entries.len() && retirement_target_matches(&entries[index as int].target, requested)
            && (forall|i: int| 0 <= i < index ==> !retirement_target_matches(&(#[trigger] entries[i]).target, requested)),
        None => forall|i: int| 0 <= i < entries.len() ==> !retirement_target_matches(&(#[trigger] entries[i]).target, requested),
    }
}

}
