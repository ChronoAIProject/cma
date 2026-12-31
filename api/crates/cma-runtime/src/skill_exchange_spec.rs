use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn journal_conflict_rule(retryable: Option<bool>, evidence: Option<Result<(), ()>>, result: bool) -> bool {
    result <==> (retryable is Some && !retryable->Some_0 && evidence is Some && evidence->Some_0 is Ok)
}

pub open spec fn failed_stage_cleanup_rule(failed: Option<bool>, evidence: Option<FileFault>, result: bool) -> bool {
    result <==> (failed is Some && evidence is Some && evidence->Some_0 is Absent)
}

pub open spec fn retry_exhausted_rule(before: bool, retry: Option<bool>, journal: Option<(u32, u32)>, result: bool) -> bool {
    result <==> (before && retry is Some && retry->Some_0 && journal is Some && journal->Some_0.0 >= journal->Some_0.1)
}

pub open spec fn exchange_identity_rule(saved: Option<(u64,u64)>, current: Option<(u64,u64)>, result: bool) -> bool {
    result <==> (saved is None || (current is Some && saved->Some_0.1 == current->Some_0.1))
}

pub open spec fn allow_comparison_cleanup_rule(directory: Option<(u64,u64)>, tree: Option<&str>, result: bool) -> bool {
    result <==> (directory is Some && tree is Some)
}

pub open spec fn sync_evidence_parent_rule(created: Option<FileFault>, result: bool) -> bool {
    result <==> (created is None)
}

pub open spec fn resume_unrecorded_rule(proof: Option<()>, isolation: Option<bool>, attempts: u32, source: Option<bool>, result: bool) -> bool {
    result <==> (proof is Some || (isolation is Some && isolation->Some_0) || (attempts > 0 && source is Some && source->Some_0))
}

pub open spec fn sealed_attempt_rule(record: Option<()>, isolation: Option<bool>, attempts: u32, source: Option<bool>, partial: Option<()>, result: bool) -> bool {
    result <==> ((record is Some || (isolation is Some && isolation->Some_0) || (attempts > 0 && source is Some && source->Some_0)) && attempts > 0 && partial is None)
}

pub open spec fn reclaim_recorded_rule(policy: Option<bool>, result: bool) -> bool {
    result <==> (policy is Some && !policy->Some_0)
}

pub open spec fn isolation_candidate_rule(code: Option<&str>, result: bool) -> bool {
    result <==> (code is Some && code->Some_0@ == "file_not_found"@)
}

pub open spec fn skip_current_rule(entry: &[PathPart<'_>], current: &[PathPart<'_>], result: bool) -> bool {
    result <==> (entry@.len() == current@.len() && crate::filesystem_rules::path_window(entry@, 0, current@, 0, entry@.len() as int))
}

pub open spec fn private_allocation_rule(source: u64, destination: u64, entries: usize, result: bool) -> bool {
    result <==> (source == destination && entries < 1)
}

pub open spec fn attempt_gap_rule(missing: bool, interrupted: Option<()>, result: bool) -> bool {
    result <==> (missing || interrupted is Some)
}

pub open spec fn first_free_attempt_rule(count: u32, index: u32, result: bool) -> bool {
    result <==> ((count as int) + 1 == index)
}
}
