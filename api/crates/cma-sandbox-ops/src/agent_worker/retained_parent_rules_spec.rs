verus! {

pub open spec fn retained_parent_deferral_rule(pacing: bool, parent_ready: bool, defer: bool) -> bool {
    (!pacing || parent_ready ==> !defer) && (pacing && !parent_ready ==> defer)
}

pub open spec fn retained_retry_due_rule<R>(read: RetainedRetryRead<R>, selected: Option<R>) -> bool {
    match read {
        RetainedRetryRead::Due(retry) => selected == Some(retry),
        _ => selected is None,
    }
}

}
