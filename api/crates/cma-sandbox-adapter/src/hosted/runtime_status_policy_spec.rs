verus! {

pub open spec fn runtime_status_home_rule<T>(home: Option<T>, result: Result<T, ()>) -> bool {
    match result {
        Ok(selected) => home == Some(selected),
        Err(()) => home is None,
    }
}

pub open spec fn runtime_status_recheck_rule<T>(exact: bool, state: T, result: Option<T>) -> bool {
    match result {
        Some(selected) => exact && state == selected,
        None => !exact,
    }
}

pub open spec fn prepared_status_scope_rule(
    requested: (&str, u64), retained: (&str, u64),
) -> bool {
    requested.0@ == retained.0@ && requested.1 == retained.1
}

pub open spec fn adopted_runtime_fields_match_rule(
    expected: AdoptedRuntimeFields, observed: AdoptedRuntimeFields,
) -> bool {
    &&& expected.own_credential == observed.own_credential
    &&& expected.home_directory@ == observed.home_directory@
    &&& expected.sandbox@ == observed.sandbox@
    &&& expected.generation == observed.generation
    &&& expected.image@ == observed.image@
    &&& expected.spec@ == observed.spec@
    &&& expected.contract@ == observed.contract@
}

pub open spec fn adopted_runtime_matches_rule(
    expected: (AdoptedRuntimeFields, &[ClaimField]),
    observed: Option<(AdoptedRuntimeFields, &[ClaimField])>,
) -> bool {
    match observed {
        None => false,
        Some(observed) => adopted_runtime_fields_match_rule(expected.0, observed.0)
            && cma_sandbox_contract::native_authority::same_native_claim_fields(expected.1, observed.1),
    }
}

}
