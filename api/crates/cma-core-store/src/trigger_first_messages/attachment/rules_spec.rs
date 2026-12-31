verus! {

pub open spec fn attachment_step_rule(has_message: bool, is_bound: bool, step: AttachmentStep) -> bool {
    match step {
        AttachmentStep::Nothing => !has_message,
        AttachmentStep::Prove => has_message && is_bound,
        AttachmentStep::Bind => has_message && !is_bound,
    }
}

pub open spec fn attachment_startup_rule(stored: Option<u64>, started: Option<u64>, same: bool) -> bool {
    same <==> stored == started
}

pub open spec fn attachment_revision_rule(current: i64, next: Option<i64>) -> bool {
    match next {
        Some(next) => next == current + 1,
        None => current == i64::MAX,
    }
}

} // verus!
