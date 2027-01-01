use cma_sandbox_adapter::permanent_custody::upload_policy::{
    custody_generation_conflict, custody_http_success, custody_upload_authorized,
    custody_upload_disposition, CustodyUploadDisposition,
};
use vstd::prelude::*;

verus! {

pub fn check_custody_generation_conflict(status: u16) {
    let conflict = custody_generation_conflict(status);
    assert(!conflict == (status < 412 || status > 412)); // checks custody_generation_conflict_rule with check_custody_generation_conflict in upload_precondition_response_reconciles_only_qualified_statuses
    let before = custody_generation_conflict(411);
    let exact = custody_generation_conflict(412);
    let after = custody_generation_conflict(413);
    assert(!before && exact && !after);
}

pub fn check_custody_upload_authority(operation: &str, expected: &str, writer: bool) {
    let allowed = custody_upload_authorized(operation, expected, writer);
    assert(!allowed == (!writer || operation@ != expected@)); // checks custody_upload_authority_rule with check_custody_upload_authority in upload_precondition_response_reconciles_only_qualified_statuses
    let accepted = custody_upload_authorized("expected", "expected", true);
    let foreign = custody_upload_authorized("foreign", "expected", true);
    let read_only = custody_upload_authorized("expected", "expected", false);
    proof {
        reveal_strlit("expected");
        reveal_strlit("foreign");
    }
    assert(accepted && !foreign && !read_only);
}

pub fn check_custody_http_success(status: u16) {
    let success = custody_http_success(status);
    let below = custody_http_success(199);
    let first = custody_http_success(200);
    let last = custody_http_success(299);
    let above = custody_http_success(300);
    assert(!success == (status < 200 || status > 299) && !below && first && last && !above); // checks custody_http_success_rule with check_custody_http_success in permanent_custody::custody_http_success_uses_the_complete_2xx_range
}

pub fn check_custody_upload_disposition(reply: Option<(u16, u64)>) {
    let result = custody_upload_disposition(reply);
    let ghost successful = reply is Some && (reply->Some_0.0 == 412
        || !(reply->Some_0.0 < 200 || reply->Some_0.0 > 299));
    assert((result is Reconcile) == (reply is None) // checks custody_upload_disposition_rule with check_custody_upload_disposition in permanent_custody::custody_upload_reply_selects_exact_reconciliation
        && ((result is Refuse) == (reply is Some && !successful))
        && match result {
            CustodyUploadDisposition::BoundThenReconcile(actual) =>
                successful && actual == reply->Some_0.1,
            _ => !successful,
        });
    let lost = custody_upload_disposition::<u64>(None);
    let lower = custody_upload_disposition(Some((200, 11u64)));
    let upper = custody_upload_disposition(Some((299, 22u64)));
    let precondition = custody_upload_disposition(Some((412, 33u64)));
    let unrelated = custody_upload_disposition(Some((413, 44u64)));
    assert(lost is Reconcile && lower is BoundThenReconcile && upper is BoundThenReconcile
        && precondition is BoundThenReconcile && unrelated is Refuse);
}

}
