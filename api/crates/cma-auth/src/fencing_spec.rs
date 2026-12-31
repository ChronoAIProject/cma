verus! {

pub open spec fn subject_fencing_projection_rule(
    incarnation: &str, revision: u64, generation: u64,
    lease: Option<(&str, Option<(u64, u32)>)>, has_tokens: bool, facts: SubjectFencing,
) -> bool {
    &&& facts.incarnation_has_text == cma_types::resource_access::has_non_whitespace(incarnation@)
    &&& facts.revision == revision
    &&& facts.token_generation == generation
    &&& (match facts.refresh_lease {
        None => lease is None,
        Some(selected) => lease matches Some((holder, since_epoch)) &&
            selected.holder_has_text == cma_types::resource_access::has_non_whitespace(holder@) &&
            selected.after_epoch == (since_epoch is Some && since_epoch->Some_0 != (0u64, 0u32)) &&
            selected.has_tokens == has_tokens,
    })
}

pub open spec fn malformed_record_error(error: StoreError, detail: &str) -> bool {
    match error {
        StoreError::Malformed(message) => message@ =~= detail@,
        _ => false,
    }
}

pub open spec fn counter_exhaustion_rule(value: u64, result: Result<u64, StoreError>) -> bool {
    match result {
        Ok(next) => crate::rules::auth_counter_rule(value, Some(next)),
        Err(error) => crate::rules::auth_counter_rule(value, None)
            && malformed_record_error(error, "subject auth counter exhausted"),
    }
}

pub open spec fn subject_fencing_valid(state: &SubjectFencing) -> bool {
    let lease_valid = match state.refresh_lease {
        None => true,
        Some(lease) => lease.has_tokens && lease.after_epoch && lease.holder_has_text,
    };
    state.incarnation_has_text && lease_valid
        && 1 <= state.token_generation <= state.revision <= 9_223_372_036_854_775_807
}

pub open spec fn subject_fencing_rule(
    state: &SubjectFencing,
    result: Result<(), StoreError>,
) -> bool {
    match result {
        Ok(()) => subject_fencing_valid(state),
        Err(error) => !subject_fencing_valid(state)
            && malformed_record_error(error, "subject auth fencing is invalid"),
    }
}

pub open spec fn subject_replacement_rule(
    state: &SubjectFencing,
    expected: u64,
    result: Result<(), StoreError>,
) -> bool {
    let revised = state.revision as int == expected as int + 1;
    let exhausted = 9_223_372_036_854_775_807 <= expected;
    match result {
        Ok(()) => subject_fencing_valid(state) && !exhausted && revised,
        Err(error) => if !subject_fencing_valid(state) {
            malformed_record_error(error, "subject auth fencing is invalid")
        } else if exhausted {
            malformed_record_error(error, "subject auth counter exhausted")
        } else {
            !revised && malformed_record_error(error, "subject auth revision must advance once")
        },
    }
}

}
