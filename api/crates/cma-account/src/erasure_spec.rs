verus! {

pub open spec fn protection_rule(organization_sandbox: bool, protected_link: bool, result: bool) -> bool {
    !result <==> !organization_sandbox && !protected_link
}

pub open spec fn billing_rule(pending: bool, windows: usize, result: bool) -> bool {
    !result <==> !pending && windows == 0
}

pub open spec fn grace_rule(purge_after_ms: Option<i64>, observed_ms: Option<i64>, result: bool) -> bool {
    !result <==> purge_after_ms.is_none() || observed_ms.is_none() || observed_ms->Some_0 < purge_after_ms->Some_0
}

pub open spec fn purge_snapshot_rule(revision: u64, expected: u64, retired: bool, revocations_clear: bool, grace_elapsed: bool, result: bool) -> bool {
    let invalid = revision != expected || !retired || !revocations_clear || !grace_elapsed;
    !result <==> invalid
}

pub open spec fn retirement_custody_rule(retired: bool, runtime_retained: bool, home_retained: bool, archive_holds: bool, result: bool) -> bool {
    !result <==> !retired || runtime_retained || home_retained || archive_holds
}

pub open spec fn parent_fence_rule<T>(observed: Option<T>, result: ParentFence<T>) -> bool {
    match result {
        ParentFence::Absent => observed.is_none(),
        ParentFence::Equals(value) => observed == Some(value),
    }
}

pub open spec fn parent_fields_rule(claim_field: &str, result: Seq<&str>) -> bool {
    result =~= seq!["retirement_seal", "retirement_expected_debt_groups", "purge_after", claim_field, "credential_issuance_fence"]
}

pub open spec fn parent_match_rule(matched: u64, result: bool) -> bool {
    !result <==> matched == 0 || matched > 1
}

pub open spec fn comment_receipt_rule(author: String, body: String, removed_subject: bool, deleted_author: &str, result: (String, String)) -> bool {
    &&& (removed_subject ==> result.0@ == deleted_author@ && result.1@.len() == 0)
    &&& (!removed_subject ==> result == (author, body))
}


pub open spec fn work_due_rule(running: bool, ready: bool, lease_expired: Option<bool>, result: bool) -> bool {
    !result == (!running || !ready || lease_expired == Some(false))
}

pub open spec fn live_fence_rule(running: bool, lease: Option<(u64, bool)>, requested: u64, result: bool) -> bool {
    result == (running && lease == Some((requested, true)))
}

pub open spec fn completion_rule(last_step: bool, clean_scan: Option<bool>, retention: bool, result: bool) -> bool {
    !result == (!last_step || !retention || clean_scan.is_none() || !clean_scan->Some_0)
}

}
