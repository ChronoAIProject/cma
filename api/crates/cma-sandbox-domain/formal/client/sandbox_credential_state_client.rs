use cma_sandbox_domain::{
    sandbox_credential_state::*,
    sandbox_credential_validation::CredentialSource,
};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_credential_state<'a>(key: &'a str, debts: &'a [u8], delivered: bool) {
    let key_of = |_: &'a u8| -> (found: &'a str)
        ensures found == key
    { key };
    let state = CredentialState::<u8, u8, u8> {
        source: CredentialSource::Managed,
        initial: None,
        grants: &[],
        revision: None,
        reserved_generation: 1,
        current: None,
        pending: None,
        delivered,
        debts,
    };
    proof {
        assert forall |index: int| 0 <= index < debts.len()
            implies #[trigger] sandbox_debt_key_one_answer(key_of, &debts@[index]) by {
            assert(key_of.requires((&debts@[index],)));
            assert(key_of.ensures((&debts@[index],), key));
        }
        assert(sandbox_credential_debt_key_one_answer(debts, key_of));
    }
    let valid = sandbox_credential_state(state, key_of);
    assert(delivered ==> !valid); // checks sandbox_credential_state_result with check_sandbox_credential_state in sandbox_credential_state::credential_state_checks_the_original_selected_connection_and_last_debt
    assert(!delivered && debts@.len() == 0 ==> valid);
}

pub proof fn sandbox_credential_state_has_one_answer<'a, G, S, D, F: Fn(&'a D) -> &'a str>(
    state: &CredentialState<'a, G, S, D>, debt_key: F, one: bool, other: bool,
)
    requires
        sandbox_credential_debt_key_one_answer(state.debts, debt_key),
        sandbox_credential_state_result(state, debt_key, one),
        sandbox_credential_state_result(state, debt_key, other),
    ensures one == other,
{
}

}
