use cma_core_store::retained_provider_readback::permit_readback_rules::{
    WorkspaceStopCommitFilter, decoded_retained_target, require_forward_controller,
    workspace_stop_commit_terms,
};
use vstd::prelude::*;

verus! {

pub fn check_forward_controller(controller: Option<&str>, refusal: u64) {
    let checked = require_forward_controller(controller, refusal);
    let missing = require_forward_controller(None, 13_u64);
    let original = require_forward_controller(Some("original-controller"), 19_u64);
    let ghost exact = match controller {
        Some(uid) => checked matches Ok(actual) && actual == uid,
        None => checked matches Err(error) && error == refusal,
    };
    assert(exact && missing == Err(13_u64) && original == Ok("original-controller")); // checks forward_controller_required with permit_readback_client::check_forward_controller in permit_readback::forward_controller_requires_the_original_authority
}

pub fn check_workspace_stop_filter<H, V>(held: H, field: &str, permit: &V, stop: Option<&V>) {
    let ghost original_held = held;
    let filter = workspace_stop_commit_terms(held, field, permit, stop);
    let ghost filter = filter;
    let ghost original = match stop {
        None => filter matches WorkspaceStopCommitFilter::PermitField {
            held: kept, field: key, permit: saved,
        } && kept == original_held && key == field && saved == permit,
        Some(expected_stop) => filter matches WorkspaceStopCommitFilter::LiteralPair {
            held: kept, permit: saved_permit, stop: saved_stop,
        } && kept == original_held && saved_permit == (field, permit)
            && saved_stop.0@ == "op_workspace_runtime_stop_v1"@
            && saved_stop.1 == expected_stop,
    };
    let pair = workspace_stop_commit_terms(3_u64, "permit", &7_u64, Some(&11_u64));
    let ghost ordered = pair matches WorkspaceStopCommitFilter::LiteralPair {
        held: kept, permit: saved_permit, stop: saved_stop,
    } && kept == 3 && *saved_permit.1 == 7 && *saved_stop.1 == 11;
    assert(original && ordered); // checks workspace_stop_commit_filter_rule with permit_readback_client::check_workspace_stop_filter in permit_readback::workspace_stop_commit_preserves_the_held_filter_and_both_values
}

pub fn check_decoded_retained_target<T, E>(decoded: Option<Result<T, E>>) {
    let ghost original = decoded;
    let target = decoded_retained_target(decoded);
    let ghost target = target;
    let valid = decoded_retained_target(Some(Ok::<u64, u64>(31)));
    let corrupt = decoded_retained_target(Some(Err::<u64, u64>(45)));
    let absent = decoded_retained_target(None::<Result<u64, u64>>);
    let ghost exact = match original {
        Some(Ok(value)) => target matches Some(actual) && actual == value,
        None | Some(Err(_)) => target is None,
    };
    assert(exact && valid == Some(31_u64) && corrupt is None && absent is None); // checks decoded_retained_target_rule with permit_readback_client::check_decoded_retained_target in permit_readback::retained_target_uses_only_a_successful_decode
}

}
