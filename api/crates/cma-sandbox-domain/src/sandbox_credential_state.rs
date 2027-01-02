//! Check retained credential authority, original service scope and every revocation debt.

use crate::connection_scope::connection_matches_scope;
use crate::sandbox_credential_validation::{
    sandbox_credential_access, sandbox_credential_authority, sandbox_credential_debt,
    sandbox_credential_delivery, sandbox_credential_source, CredentialSource, RecordedCredential,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_credential_state_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InitialCredentialScope<'a> {
    pub service: &'a str,
    pub connection: &'a str,
    pub reaches: &'a [&'a str],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CredentialState<'a, G, S, D> {
    pub source: CredentialSource<'a>,
    pub initial: Option<InitialCredentialScope<'a>>,
    pub grants: &'a [G],
    pub revision: Option<&'a S>,
    pub reserved_generation: u64,
    pub current: Option<RecordedCredential<'a>>,
    pub pending: Option<RecordedCredential<'a>>,
    pub delivered: bool,
    pub debts: &'a [D],
}

// Rule — Validate source and scope, both original receipts, delivery and all debts in their original order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires sandbox_credential_debt_key_one_answer(state.debts, debt_key),
    ensures sandbox_credential_state_result(&state, debt_key, valid),
))]
pub fn sandbox_credential_state<'a, G, S, D>(
    state: CredentialState<'a, G, S, D>,
    debt_key: impl Fn(&'a D) -> &'a str,
) -> bool {
    if !sandbox_credential_source(state.source) {
        return false;
    }
    if let Some(initial) = state.initial {
        if !connection_matches_scope(
            initial.service,
            initial.connection.as_bytes(),
            initial.reaches,
        ) {
            return false;
        }
    }
    if !sandbox_credential_access(state.source, state.grants, state.revision) {
        return false;
    }
    let current_key = match state.current {
        Some(current) => {
            if !sandbox_credential_authority(state.source, current, state.reserved_generation) {
                return false;
            }
            Some(current.provider_key)
        }
        None => None,
    };
    let (pending_key, pending_generation) = match state.pending {
        Some(pending) => {
            if !sandbox_credential_authority(state.source, pending, state.reserved_generation) {
                return false;
            }
            (Some(pending.provider_key), Some(pending.generation))
        }
        None => (None, None),
    };
    if !sandbox_credential_delivery(
        state.delivered,
        state.current.as_ref(),
        pending_generation,
        state.reserved_generation,
    ) {
        return false;
    }
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(sandbox_credential_state_prefix(&state));
        assert(current_key == credential_provider_key(state.current));
        assert(pending_key == credential_provider_key(state.pending));
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= state.debts.len(),
            sandbox_credential_debt_key_one_answer(state.debts, debt_key),
            sandbox_credential_state_prefix(&state),
            current_key == credential_provider_key(state.current),
            pending_key == credential_provider_key(state.pending),
            forall |i: int| 0 <= i < index ==>
                #[trigger] sandbox_credential_row_debt_valid(&state, debt_key, i),
        decreases state.debts.len() - index,
    ))]
    while index < state.debts.len() {
        let debt = &state.debts[index];
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(sandbox_debt_key_one_answer(debt_key, debt)); }
        let key = debt_key(debt);
        let valid = sandbox_credential_debt(key, current_key, pending_key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |other: &'a str| #[trigger] debt_key.ensures((debt,), other)
                implies other == key by {}
            if valid {
                assert(debt_key.ensures((debt,), key));
                assert(sandbox_credential_row_debt_valid(&state, debt_key, index as int));
            } else {
                assert(!sandbox_credential_row_debt_valid(&state, debt_key, index as int));
            }
        }
        if !valid {
            return false;
        }
        index += 1;
    }
    true
}
