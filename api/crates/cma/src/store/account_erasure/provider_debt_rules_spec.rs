verus! {

pub open spec fn provider_debt_route_rule(
    kind: &str, resource_kind: bool, resource_id: bool, operation: bool, route: DebtRoute,
) -> bool {
    let credential = kind@ == "credential_revoke"@;
    let native = resource_kind || resource_id || operation;
    match route {
        DebtRoute::MigratedCredential => !native && credential,
        DebtRoute::VerifyMigratedIdentity => !native && !credential,
        DebtRoute::NativeCredential => native && credential,
        DebtRoute::WalkNative => native && !credential,
    }
}

pub open spec fn provider_debt_payload_rule(fields: usize, has_mint: bool, plan: NativePayload) -> bool {
    (plan is MintGuard) <==> (fields == 1 && has_mint)
}

pub open spec fn provider_debt_field_rule<'a>(field: &str, string: Option<&'a str>, action: DebtField<'a>) -> bool {
    let mint = field@ == "mint_op_id"@;
    let key = field@ == "provider_key_id"@;
    match action {
        DebtField::Target(DebtTarget::Mint(value)) => mint && string == Some(value),
        DebtField::Target(DebtTarget::Key(value)) => key && string == Some(value),
        DebtField::Invalid => (mint || key) && string.is_none(),
        DebtField::Descend => !mint && !key,
    }
}

pub open spec fn provider_debt_identity_rule<'a>(
    value: &'a str, nonblank: bool, control: bool, id: Option<&'a str>,
) -> bool {
    id == if nonblank && !control { Some(value) } else { None }
}

pub open spec fn provider_debt_native_targets_rule<'a>(
    observed: Seq<Option<DebtTarget<'a>>>, selected: NativeTargets<'a>,
) -> bool {
    let end = selected.prefix@.len();
    &&& end <= observed.len()
    &&& forall |i: int| 0 <= i < end ==> #[trigger] observed[i] == Some(selected.prefix@[i])
    &&& selected.complete == (observed.len() > 0 && end == observed.len())
    &&& end < observed.len() ==> observed[end as int].is_none()
}

pub open spec fn provider_debt_migrated_rule<'a>(
    mint: Option<DebtTarget<'a>>, prior_missing: bool, unobserved: bool, plan: MigratedCredential<'a>,
) -> bool {
    match plan {
        MigratedCredential::Invalid => mint matches Some(DebtTarget::Key(_)),
        MigratedCredential::Continue { mint: result, missing_proof } => {
            &&& missing_proof == (prior_missing || unobserved)
            &&& match mint {
                Some(DebtTarget::Mint(id)) => result == Some(id),
                Some(DebtTarget::Key(_)) => false,
                None => result.is_none(),
            }
        },
    }
}

}
