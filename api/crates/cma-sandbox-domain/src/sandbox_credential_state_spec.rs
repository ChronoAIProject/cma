use crate::connection_scope::connection_scope_rule;
use crate::sandbox_credential_validation::{
    sandbox_credential_access_result, sandbox_credential_authority_result, sandbox_credential_debt_result,
    sandbox_credential_source_result,
};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn credential_provider_key<'a>(authority: Option<RecordedCredential<'a>>) -> Option<&'a str> {
    match authority {
        Some(authority) => Some(authority.provider_key),
        None => None,
    }
}

pub open spec fn credential_pending_generation(authority: Option<RecordedCredential<'_>>) -> Option<u64> {
    match authority {
        Some(authority) => Some(authority.generation),
        None => None,
    }
}

pub open spec fn sandbox_credential_state_prefix<G, S, D>(state: &CredentialState<'_, G, S, D>) -> bool {
    &&& sandbox_credential_source_result(state.source, true)
    &&& (state.initial is None || (state.initial matches Some(initial)
        && connection_scope_rule(initial.service, initial.connection.spec_bytes(), initial.reaches@, true)))
    &&& sandbox_credential_access_result(state.source, state.grants, state.revision, true)
    &&& (state.current is None || (state.current matches Some(current)
        && sandbox_credential_authority_result(state.source, &current, state.reserved_generation, true)))
    &&& (state.pending is None || (state.pending matches Some(pending)
        && sandbox_credential_authority_result(state.source, &pending, state.reserved_generation, true)))
    &&& (state.delivered == (state.current is Some))
    &&& (state.pending is None || credential_pending_generation(state.pending) == Some(state.reserved_generation))
}

#[verifier::prophetic]
pub open spec fn sandbox_debt_key_one_answer<'a, D, F: Fn(&'a D) -> &'a str>(debt_key: F, debt: &'a D) -> bool {
    &&& debt_key.requires((debt,))
    &&& exists |key: &'a str| #[trigger] debt_key.ensures((debt,), key)
    &&& forall |one: &'a str, other: &'a str|
        #[trigger] debt_key.ensures((debt,), one) && #[trigger] debt_key.ensures((debt,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn sandbox_credential_debt_key_one_answer<'a, D, F: Fn(&'a D) -> &'a str>(
    debts: &'a [D], debt_key: F,
) -> bool {
    forall |i: int| 0 <= i < debts.len() ==> #[trigger] sandbox_debt_key_one_answer(debt_key, &debts@[i])
}

#[verifier::prophetic]
pub open spec fn sandbox_credential_row_debt_valid<'a, G, S, D, F: Fn(&'a D) -> &'a str>(
    state: &CredentialState<'a, G, S, D>, debt_key: F, index: int,
) -> bool {
    exists |key: &'a str| #[trigger] debt_key.ensures((&state.debts@[index],), key)
        && sandbox_credential_debt_result(
            key, credential_provider_key(state.current), credential_provider_key(state.pending), true,
        )
}

#[verifier::prophetic]
pub open spec fn sandbox_credential_state_result<'a, G, S, D, F: Fn(&'a D) -> &'a str>(
    state: &CredentialState<'a, G, S, D>, debt_key: F, valid: bool,
) -> bool {
    valid <==> sandbox_credential_state_prefix(state) && (
        forall |i: int| 0 <= i < state.debts.len() ==> #[trigger] sandbox_credential_row_debt_valid(state, debt_key, i)
    )
}

}
