verus! {

pub open spec fn local_runtime_wake_rule(seen: bool, held: usize, plan: LocalWake) -> bool {
    match plan {
        LocalWake::AlreadyQueued => seen,
        LocalWake::Insert => !seen && held < 1024,
        LocalWake::Full => !seen && held >= 1024,
    }
}

pub open spec fn queued_runtime_wake_target_rule(
    open: Option<OpenRuntimeUpdate<'_>>,
    target: Option<&str>,
) -> bool {
    let usable = open matches Some(request) && !request.automatic && !request.started && !request.failed;
    match target {
        Some(version) => usable && (open matches Some(request) && version@ == request.target_version@),
        None => !usable,
    }
}

}
