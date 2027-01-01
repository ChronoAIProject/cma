use cma_runtime_wire::home_volume::volume_identifier_rule;

verus! {

pub open spec fn home_provider_config_rule(
    local: Option<&str>,
    native: Option<&str>,
    result: Result<(), &'static str>,
) -> bool {
    match (local, native) {
        (None, None) => result == Err("no home storage authority is configured"),
        (Some(local), Some(native)) => {
            if local@ == native@ {
                result == Err("home storage authorities are ambiguous")
            } else {
                result == Ok(())
            }
        },
        _ => result == Ok(()),
    }
}

#[verifier::prophetic]
pub open spec fn scoped_home_provider_rule<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    local_recognizes: F,
    native_recognizes: G,
    is_native: Option<bool>,
) -> bool {
    match is_native {
        Some(false) => local_recognizes.ensures((), true),
        Some(true) => local_recognizes.ensures((), false) && native_recognizes.ensures((), true),
        None => local_recognizes.ensures((), false) && native_recognizes.ensures((), false),
    }
}

#[verifier::prophetic]
pub open spec fn home_reservation_rule<E, F: FnOnce() -> Result<bool, E>>(
    scope: Option<&str>,
    requested_native: bool,
    recorded_native: F,
    result: Result<HomeReservation, E>,
) -> bool {
    if scope is None {
        result == Ok(HomeReservation::AssignScope)
    } else {
        match result {
            Ok(HomeReservation::AssignScope) => false,
            Ok(HomeReservation::KeepScope) => recorded_native.ensures((), Ok(requested_native)),
            Ok(HomeReservation::ConflictingProvider) => recorded_native.ensures((), Ok(!requested_native)),
            Err(error) => recorded_native.ensures((), Err(error)),
        }
    }
}

#[verifier::prophetic]
pub open spec fn home_acknowledgement_matches_rule<F: FnOnce() -> bool>(
    recorded_operation: &str,
    expected_operation: &str,
    same_original: F,
    matches: bool,
) -> bool {
    if recorded_operation@ == expected_operation@ {
        same_original.ensures((), matches)
    } else {
        !matches
    }
}

#[verifier::prophetic]
pub open spec fn shared_legacy_home_scope_rule<S, N, F: FnOnce(S, N) -> bool>(
    local: Option<S>,
    native: Option<N>,
    recognize: F,
    shared: bool,
) -> bool {
    match (local, native) {
        (Some(scope), Some(provider)) => recognize.ensures((scope, provider), shared),
        _ => !shared,
    }
}

#[verifier::prophetic]
pub open spec fn original_home_scope_rule<S, F: FnOnce(S) -> bool>(
    scope: S,
    recognizes: F,
    result: Result<(), &'static str>,
) -> bool {
    &&& (result == Ok(()) || result == Err("original home receipt conflicts with its allocation authority"))
    &&& recognizes.ensures((scope,), result.is_ok())
}

#[verifier::prophetic]
pub open spec fn home_finality_acknowledgement_rule<F: FnOnce() -> bool>(
    same_delete: F,
    result: Result<(), &'static str>,
) -> bool {
    &&& (result == Ok(()) || result == Err("home absence acknowledgement belongs to another allocation"))
    &&& same_delete.ensures((), result.is_ok())
}

pub open spec fn home_attachment_sandbox_rule(
    recorded: &str,
    expected: &str,
    result: Result<(), &'static str>,
) -> bool {
    &&& (result == Ok(()) <==> recorded@ == expected@)
    &&& (result == Err("home storage belongs to another sandbox") <==> recorded@ != expected@)
}

#[verifier::prophetic]
pub open spec fn home_receipt_allocation_rule<F: FnOnce() -> bool>(
    recorded_volume: &str,
    expected_volume: &str,
    digest_matches: F,
    reference: &str,
    generation: &str,
    matches: bool,
) -> bool {
    if recorded_volume@ == expected_volume@
        && volume_identifier_rule(reference) && volume_identifier_rule(generation)
    {
        digest_matches.ensures((), matches)
    } else {
        !matches
    }
}

pub open spec fn home_receipt_authority_rule<T>(
    native: bool,
    authority: Option<T>,
    result: Result<Option<T>, &'static str>,
) -> bool {
    if native {
        if authority is None {
            result == Err("native home authority is missing")
        } else {
            result == Ok(authority)
        }
    } else if authority is Some {
        result == Err("legacy home cannot change controller ownership mode")
    } else {
        result == Ok(None)
    }
}

#[verifier::prophetic]
pub open spec fn native_home_receipt_rule<E, F: FnOnce() -> bool, G: FnOnce() -> Result<bool, E>>(
    recorded_uid: &str,
    receipt_uid: &str,
    same_request: F,
    same_reference: G,
    result: Result<bool, E>,
) -> bool {
    if recorded_uid@ != receipt_uid@ {
        result == Ok(false)
    } else {
        (result == Ok(false) && same_request.ensures((), false))
            || (same_request.ensures((), true) && same_reference.ensures((), result))
    }
}


#[verifier::prophetic]
pub open spec fn home_bool_has_one_answer<F: FnOnce() -> bool>(read: F) -> bool {
    &&& read.requires(())
    &&& (read.ensures((), true) || read.ensures((), false))
    &&& !(read.ensures((), true) && read.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn home_result_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(read: F) -> bool {
    &&& read.requires(())
    &&& exists|answer: Result<bool, E>| #[trigger] read.ensures((), answer)
    &&& forall|first: Result<bool, E>, second: Result<bool, E>|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn scoped_home_has_one_answer<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    local: F, native: G,
) -> bool {
    home_bool_has_one_answer(local)
        && (local.ensures((), false) ==> home_bool_has_one_answer(native))
}

#[verifier::prophetic]
pub open spec fn home_reservation_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
    scope: Option<&str>, read: F,
) -> bool {
    scope is Some ==> home_result_has_one_answer(read)
}

#[verifier::prophetic]
pub open spec fn shared_legacy_has_one_answer<S, N, F: FnOnce(S, N) -> bool>(
    local: Option<S>, native: Option<N>, recognize: F,
) -> bool {
    match (local, native) {
        (Some(scope), Some(provider)) => {
            let question = (scope, provider);
            &&& recognize.requires(question)
            &&& (recognize.ensures(question, true) || recognize.ensures(question, false))
            &&& !(recognize.ensures(question, true) && recognize.ensures(question, false))
        },
        _ => true,
    }
}

#[verifier::prophetic]
pub open spec fn original_home_scope_has_one_answer<S, F: FnOnce(S) -> bool>(
    scope: S, recognize: F,
) -> bool {
    &&& recognize.requires((scope,))
    &&& (recognize.ensures((scope,), true) || recognize.ensures((scope,), false))
    &&& !(recognize.ensures((scope,), true) && recognize.ensures((scope,), false))
}

#[verifier::prophetic]
pub open spec fn native_receipt_has_one_answer<E, F: FnOnce() -> bool, G: FnOnce() -> Result<bool, E>>(
    recorded_uid: &str, receipt_uid: &str, same_request: F, same_reference: G,
) -> bool {
    home_bool_has_one_answer(same_request)
        && (same_request.ensures((), true) && recorded_uid@ == receipt_uid@
            ==> home_result_has_one_answer(same_reference))
}

}
