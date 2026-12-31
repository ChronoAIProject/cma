use vstd::string::StringSliceAdditionalSpecFns;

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

pub open spec fn runtime_wake_control(ch: char) -> bool {
    (ch as u32) < 32 || 127 <= (ch as u32) < 160
}

pub open spec fn runtime_wake_hint_valid_rule(sandbox: &str, request: &str, valid: bool) -> bool {
    valid <==> (sandbox@.len() > 0 && request@.len() > 0 && request.spec_bytes().len() <= 128
        && forall|i: int| 0 <= i < request@.len() ==> !runtime_wake_control(#[trigger] request@[i]))
}

pub open spec fn outbound_runtime_wake_rule(pending: bool, count: usize, limit: usize, plan: LocalWake) -> bool {
    match plan {
        LocalWake::AlreadyQueued => pending,
        LocalWake::Insert => !pending && count < limit,
        LocalWake::Full => !pending && limit <= count,
    }
}

pub open spec fn runtime_wake_reply_rule(status: u16, outcome: RuntimeWakeReply) -> bool {
    match outcome {
        RuntimeWakeReply::Delivered => status == 204,
        RuntimeWakeReply::Reconcile => status == 404,
        RuntimeWakeReply::Refused => status != 204 && status != 404,
    }
}

}
