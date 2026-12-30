verus! {
pub open spec fn lifecycle_takeover_retry_rule(attempt: u8, temporary: bool, result: Option<u64>) -> bool {
    match result {
        Some(delay) => temporary && ((attempt == 0 && delay == 100) || (attempt == 1 && delay == 250)),
        None => !temporary || attempt >= 2,
    }
}
pub open spec fn lifecycle_readiness_delay_rule(seconds: u64, result: u64) -> bool {
    (seconds < 3 ==> result == 25) && (3 <= seconds < 10 ==> result == 100) && (seconds >= 10 ==> result == 500)
}
pub open spec fn lifecycle_public_allocation_rule(writer: bool, managed: bool, image: bool, result: bool) -> bool {
    result <==> (writer && managed && image)
}
pub open spec fn lifecycle_public_initial_rule(message: bool, allocated: bool, enabled: bool, result: bool) -> bool {
    result <==> (message && enabled && !allocated)
}
pub open spec fn lifecycle_parent_readiness_rule(active: bool, workspace: Option<bool>, result: ParentReadiness) -> bool {
    match result {
        ParentReadiness::Pending => !active || workspace == Some(false),
        ParentReadiness::Ready => active && workspace == Some(true),
        ParentReadiness::List => active && workspace.is_none(),
    }
}
pub open spec fn commit_hex(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 70 || 97 <= byte <= 102
}
pub open spec fn lifecycle_commit_rule(commit: &[u8], result: bool) -> bool {
    result <==> ((commit@.len() == 40 || commit@.len() == 64) && (forall|j: int| 0 <= j < commit@.len() ==> commit_hex(commit@[j])))
}
}
