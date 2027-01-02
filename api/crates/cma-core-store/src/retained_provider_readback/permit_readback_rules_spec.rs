verus! {

pub open spec fn forward_controller_required<E>(
    controller: Option<&str>,
    conflict: E,
    result: Result<&str, E>,
) -> bool {
    match controller {
        Some(uid) => result matches Ok(actual) && actual == uid,
        None => result matches Err(error) && error == conflict,
    }
}

pub open spec fn workspace_stop_commit_filter_rule<H, V>(
    held: H,
    field: &str,
    permit: &V,
    stop: Option<&V>,
    filter: WorkspaceStopCommitFilter<'_, H, V>,
) -> bool {
    match stop {
        None => filter matches WorkspaceStopCommitFilter::PermitField {
            held: original, field: stored_field, permit: stored_permit,
        } && original == held && stored_field == field && stored_permit == permit,
        Some(expected_stop) => filter matches WorkspaceStopCommitFilter::LiteralPair {
            held: original, permit: stored_permit, stop: stored_stop,
        } && original == held && stored_permit == (field, permit)
            && stored_stop.0@ == "op_workspace_runtime_stop_v1"@
            && stored_stop.1 == expected_stop,
    }
}

pub open spec fn decoded_retained_target_rule<T, E>(
    decoded: Option<Result<T, E>>,
    target: Option<T>,
) -> bool {
    match decoded {
        Some(Ok(original)) => target matches Some(actual) && actual == original,
        None | Some(Err(_)) => target is None,
    }
}

}
