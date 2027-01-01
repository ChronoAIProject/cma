//! Provider precedence for a Home with a recorded allocation scope.

use cma_runtime_wire::home_volume::identifier;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_routing_spec.rs");

// Rule — Require a configured Home provider and reject two providers with the same validated scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures home_provider_config_rule(local, native, result),
))]
pub fn check_home_provider_scopes(
    local: Option<&str>,
    native: Option<&str>,
) -> Result<(), &'static str> {
    match (local, native) {
        (None, None) => Err("no home storage authority is configured"),
        (Some(local), Some(native)) => {
            if local == native {
                Err("home storage authorities are ambiguous")
            } else {
                Ok(())
            }
        }
        _ => Ok(()),
    }
}

// Rule — Prefer a local match for the recorded scope and ask the native provider only after a local miss.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires scoped_home_has_one_answer(local_recognizes, native_recognizes),
    ensures scoped_home_provider_rule(local_recognizes, native_recognizes, result),
))]
pub fn scoped_home_is_native<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    local_recognizes: F,
    native_recognizes: G,
) -> Option<bool> {
    if local_recognizes() {
        Some(false)
    } else if native_recognizes() {
        Some(true)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeReservation {
    AssignScope,
    KeepScope,
    ConflictingProvider,
}

// Rule — Assign defaults only to an unscoped Home and retain a scoped Home only on its recorded provider.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires home_reservation_has_one_answer(scope, recorded_native),
    ensures home_reservation_rule(scope, requested_native, recorded_native, result),
))]
pub fn classify_home_reservation<E, F: FnOnce() -> Result<bool, E>>(
    scope: Option<&str>,
    requested_native: bool,
    recorded_native: F,
) -> Result<HomeReservation, E> {
    if scope.is_none() {
        return Ok(HomeReservation::AssignScope);
    }
    match recorded_native() {
        Ok(recorded) => {
            if recorded == requested_native {
                Ok(HomeReservation::KeepScope)
            } else {
                Ok(HomeReservation::ConflictingProvider)
            }
        }
        Err(error) => Err(error),
    }
}

// Rule — Match the complete original Home request or receipt and the exact acknowledgement operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires home_bool_has_one_answer(same_original),
    ensures home_acknowledgement_matches_rule(recorded_operation, expected_operation, same_original, result),
))]
pub fn home_acknowledgement_matches<F: FnOnce() -> bool>(
    recorded_operation: &str,
    expected_operation: &str,
    same_original: F,
) -> bool {
    same_original() && recorded_operation == expected_operation
}

// Rule — Permit legacy sharing only when both routes are configured and native recognizes the local scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires shared_legacy_has_one_answer(local, native, recognize),
    ensures shared_legacy_home_scope_rule(local, native, recognize, result),
))]
pub fn shared_legacy_home_scope<S, N, F: FnOnce(S, N) -> bool>(
    local: Option<S>,
    native: Option<N>,
    recognize: F,
) -> bool {
    match (local, native) {
        (Some(scope), Some(provider)) => recognize(scope, provider),
        _ => false,
    }
}

// Rule — Reject an original Home acknowledgement when the routed store does not recognize its recorded scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires original_home_scope_has_one_answer(scope, recognizes),
    ensures original_home_scope_rule(scope, recognizes, result),
))]
pub fn check_original_home_scope<S, F: FnOnce(S) -> bool>(
    scope: S,
    recognizes: F,
) -> Result<(), &'static str> {
    if recognizes(scope) {
        Ok(())
    } else {
        Err("original home receipt conflicts with its allocation authority")
    }
}

// Rule — Accept an absence reply only for the complete Delete acknowledgement supplied by the caller.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires home_bool_has_one_answer(same_delete),
    ensures home_finality_acknowledgement_rule(same_delete, result),
))]
pub fn check_home_finality_acknowledgement<F: FnOnce() -> bool>(
    same_delete: F,
) -> Result<(), &'static str> {
    if same_delete() {
        Ok(())
    } else {
        Err("home absence acknowledgement belongs to another allocation")
    }
}

// Rule — Require the Home request to identify the exact Sandbox being checked.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures home_attachment_sandbox_rule(recorded, expected, result),
))]
pub fn check_home_attachment_sandbox(recorded: &str, expected: &str) -> Result<(), &'static str> {
    if recorded == expected {
        Ok(())
    } else {
        Err("home storage belongs to another sandbox")
    }
}

// Rule — Match the original volume and request digest before checking the retained storage reference and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires recorded_volume@ == expected_volume@ ==> home_bool_has_one_answer(digest_matches),
    ensures home_receipt_allocation_rule(recorded_volume, expected_volume, digest_matches, reference, generation, result),
))]
pub fn home_receipt_matches_allocation<F: FnOnce() -> bool>(
    recorded_volume: &str,
    expected_volume: &str,
    digest_matches: F,
    reference: &str,
    generation: &str,
) -> bool {
    recorded_volume == expected_volume
        && digest_matches()
        && identifier(reference)
        && identifier(generation)
}

// Rule — Require the original controller authority for native Home receipts and refuse it on legacy receipts.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures home_receipt_authority_rule(native, authority, result),
))]
pub fn home_receipt_authority<T>(
    native: bool,
    authority: Option<T>,
) -> Result<Option<T>, &'static str> {
    match (native, authority) {
        (true, Some(origin)) => Ok(Some(origin)),
        (true, None) => Err("native home authority is missing"),
        (false, Some(_)) => Err("legacy home cannot change controller ownership mode"),
        (false, None) => Ok(None),
    }
}

// Rule — Match the complete native request and PVC UID before looking up the provider storage reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires native_receipt_has_one_answer(recorded_uid, receipt_uid, same_request, same_reference),
    ensures native_home_receipt_rule(recorded_uid, receipt_uid, same_request, same_reference, result),
))]
pub fn native_home_receipt_matches<E, F: FnOnce() -> bool, G: FnOnce() -> Result<bool, E>>(
    recorded_uid: &str,
    receipt_uid: &str,
    same_request: F,
    same_reference: G,
) -> Result<bool, E> {
    if !same_request() || recorded_uid != receipt_uid {
        return Ok(false);
    }
    same_reference()
}
