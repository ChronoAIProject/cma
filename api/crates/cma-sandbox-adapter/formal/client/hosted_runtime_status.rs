use cma_sandbox_contract::native_authority::{ClaimField, claim_field_eq};
use cma_sandbox_adapter::runtime_status_policy::{
    adopted_runtime_fields_match, adopted_runtime_matches, prepared_status_scope, runtime_status_home, runtime_status_recheck,
    AdoptedRuntimeFields,
};
use vstd::prelude::*;

verus! {

pub fn check_runtime_status_home(home: Option<u8>) {
    let result = runtime_status_home(home);
    assert((result is Ok) == (home is Some) && (result is Ok ==> result->Ok_0 == home->Some_0)); // checks runtime_status_home_rule with check_runtime_status_home in hosted_runtime_status::ordinary_status_checks_only_its_home_and_reply
    let retained = runtime_status_home(Some(9u8));
    let absent = runtime_status_home(None::<u8>);
    assert(retained is Ok && retained->Ok_0 == 9u8 && absent is Err);
}

pub fn check_runtime_status_recheck(exact: bool, state: u8) {
    let result = runtime_status_recheck(exact, state);
    assert(result == if exact { Some(state) } else { None }); // checks runtime_status_recheck_rule with check_runtime_status_recheck in hosted_runtime_status::ordinary_status_checks_only_its_home_and_reply
    let checked = runtime_status_recheck(true, 7u8);
    let ordinary = runtime_status_recheck(false, 7u8);
    assert(checked == Some(7) && ordinary is None);
}

pub fn check_prepared_status_scope(requested: (&str, u64), retained: (&str, u64)) {
    let result = prepared_status_scope(requested, retained);
    assert(!result == (requested.0@ != retained.0@ || requested.1 != retained.1)); // checks prepared_status_scope_rule with check_prepared_status_scope in hosted_runtime_status::prepared_status_retains_request_scope_and_effect_order
    let same = prepared_status_scope(("sandbox", 1), ("sandbox", 1));
    let changed = prepared_status_scope(("sandbox", 1), ("sandbox", 2));
    assert(same && !changed);
}

pub fn check_adopted_runtime_fields_match(
    expected: AdoptedRuntimeFields, observed: AdoptedRuntimeFields,
) {
    let ghost original = (expected, observed);
    let result = adopted_runtime_fields_match(expected, observed);
    let ghost expected = original.0;
    let ghost observed = original.1;
    assert({ // checks adopted_runtime_fields_match_rule with check_adopted_runtime_fields_match in hosted_runtime_status::adopted_state_admits_only_exact_runtime_and_home
        !result == (expected.own_credential != observed.own_credential
            || expected.home_directory@ != observed.home_directory@
            || expected.sandbox@ != observed.sandbox@
            || expected.generation != observed.generation
            || expected.image@ != observed.image@
            || expected.spec@ != observed.spec@
            || expected.contract@ != observed.contract@)
    });
}

pub fn check_adopted_runtime_matches(
    expected: (AdoptedRuntimeFields<'_>, &[ClaimField<'_>]),
    observed: Option<(AdoptedRuntimeFields<'_>, &[ClaimField<'_>])>,
) {
    let result = adopted_runtime_matches(expected, observed);
    let ghost equal = observed is Some && {
        let (seen, home) = observed->Some_0;
        &&& seen.own_credential == expected.0.own_credential
        &&& seen.home_directory@ == expected.0.home_directory@
        &&& seen.sandbox@ == expected.0.sandbox@
        &&& seen.generation == expected.0.generation
        &&& seen.image@ == expected.0.image@
        &&& seen.spec@ == expected.0.spec@
        &&& seen.contract@ == expected.0.contract@
        &&& home@.len() == expected.1@.len()
        &&& forall|i: int| 0 <= i < home@.len() ==> claim_field_eq(#[trigger] expected.1@[i], home@[i])
    };
    assert(result == equal); // checks adopted_runtime_matches_rule with check_adopted_runtime_matches in hosted_runtime_status::adopted_state_admits_only_exact_runtime_and_home
}

}
