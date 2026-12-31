use cma_runtime::skill_destination::FileFault;
use cma_runtime::skill_exchange::*;
use cma_runtime::filesystem_rules::PathPart;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_journal_conflict(retryable: Option<bool>, evidence: Option<Result<(), ()>>) {
    let result = journal_conflict(retryable, evidence);
    let ok = journal_conflict(Some(false), Some(Ok(())));
    let no = journal_conflict(Some(false), Some(Err(())));
    assert(ok && !no && (result <==> (retryable is Some && !retryable->Some_0 && evidence is Some && evidence->Some_0 is Ok))); // checks journal_conflict_rule with skill_exchange_client::check_journal_conflict in skill_exchange::skill_exchange_boundaries
}

pub fn check_failed_stage_cleanup(failed: Option<bool>, evidence: Option<FileFault>) {
    let result = failed_stage_cleanup(failed, evidence);
    let ok = failed_stage_cleanup(Some(true), Some(FileFault::Absent));
    let no = failed_stage_cleanup(Some(false), Some(FileFault::Other));
    assert(ok && !no && (result <==> (failed is Some && evidence is Some && evidence->Some_0 is Absent))); // checks failed_stage_cleanup_rule with skill_exchange_client::check_failed_stage_cleanup in skill_exchange::skill_exchange_boundaries
}

pub fn check_retry_exhausted(before: bool, retry: Option<bool>, journal: Option<(u32, u32)>) {
    let result = retry_exhausted(before, retry, journal);
    let ok = retry_exhausted(true, Some(true), Some((5,5)));
    let no = retry_exhausted(true, Some(true), Some((4,5)));
    assert(ok && !no && (result <==> (before && retry is Some && retry->Some_0 && journal is Some && journal->Some_0.0 >= journal->Some_0.1))); // checks retry_exhausted_rule with skill_exchange_client::check_retry_exhausted in skill_exchange::skill_exchange_boundaries
}

pub fn check_exchange_identity(saved: Option<(u64,u64)>, current: Option<(u64,u64)>) {
    let result = exchange_identity(saved, current);
    let ok = exchange_identity(Some((3,4)), Some((8,4)));
    let no = exchange_identity(Some((3,4)), Some((3,5)));
    assert(ok && !no && (result <==> (saved is None || (current is Some && saved->Some_0.1 == current->Some_0.1)))); // checks exchange_identity_rule with skill_exchange_client::check_exchange_identity in skill_exchange::skill_exchange_boundaries
}

pub fn check_allow_comparison_cleanup(directory: Option<(u64,u64)>, tree: Option<&str>) {
    let result = allow_comparison_cleanup(directory, tree);
    let ok = allow_comparison_cleanup(Some((1,2)), Some("t"));
    let no = allow_comparison_cleanup(Some((1,2)), None);
    assert(ok && !no && (result <==> (directory is Some && tree is Some))); // checks allow_comparison_cleanup_rule with skill_exchange_client::check_allow_comparison_cleanup in skill_exchange::skill_exchange_boundaries
}

pub fn check_sync_evidence_parent(created: Option<FileFault>) {
    let result = sync_evidence_parent(created);
    let ok = sync_evidence_parent(None);
    let no = sync_evidence_parent(Some(FileFault::Occupied));
    assert(ok && !no && (result <==> (created is None))); // checks sync_evidence_parent_rule with skill_exchange_client::check_sync_evidence_parent in skill_exchange::skill_exchange_boundaries
}

pub fn check_resume_unrecorded(proof: Option<()>, isolation: Option<bool>, attempts: u32, source: Option<bool>) {
    let result = resume_unrecorded(proof, isolation, attempts, source);
    let ok = resume_unrecorded(None, Some(false), 1, Some(true));
    let no = resume_unrecorded(None, Some(false), 0, Some(true));
    assert(ok && !no && (result <==> (proof is Some || (isolation is Some && isolation->Some_0) || (attempts > 0 && source is Some && source->Some_0)))); // checks resume_unrecorded_rule with skill_exchange_client::check_resume_unrecorded in skill_exchange::skill_exchange_boundaries
}

pub fn check_sealed_attempt(record: Option<()>, isolation: Option<bool>, attempts: u32, source: Option<bool>, partial: Option<()>) {
    let result = sealed_attempt(record, isolation, attempts, source, partial);
    let ok = sealed_attempt(Some(()), None, 1, None, None);
    let no = sealed_attempt(Some(()), None, 1, None, Some(()));
    assert(ok && !no && (result <==> ((record is Some || (isolation is Some && isolation->Some_0) || (attempts > 0 && source is Some && source->Some_0)) && attempts > 0 && partial is None))); // checks sealed_attempt_rule with skill_exchange_client::check_sealed_attempt in skill_exchange::skill_exchange_boundaries
}

pub fn check_reclaim_recorded(policy: Option<bool>) {
    let result = reclaim_recorded(policy);
    let ok = reclaim_recorded(Some(false));
    let no = reclaim_recorded(None);
    assert(ok && !no && (result <==> (policy is Some && !policy->Some_0))); // checks reclaim_recorded_rule with skill_exchange_client::check_reclaim_recorded in skill_exchange::skill_exchange_boundaries
}

pub fn check_isolation_candidate(code: Option<&str>) {
    proof { reveal_strlit("file_not_found"); }
    let result = isolation_candidate(code);
    let ok = isolation_candidate(Some("file_not_found"));
    let no = isolation_candidate(None);
    assert(ok && !no && (result <==> (code is Some && code->Some_0@ == "file_not_found"@))); // checks isolation_candidate_rule with skill_exchange_client::check_isolation_candidate in skill_exchange::skill_exchange_boundaries
}

pub fn check_skip_current(entry: &[PathPart<'_>], current: &[PathPart<'_>]) {
    let result = skip_current(entry, current);
    let ok = skip_current(&[], &[]);
    let no = skip_current(&[], &[PathPart::Root]);
    assert(ok && !no && (result <==> (entry@.len() == current@.len() && cma_runtime::filesystem_rules::path_window(entry@, 0, current@, 0, entry@.len() as int)))); // checks skip_current_rule with skill_exchange_client::check_skip_current in skill_exchange::skill_exchange_boundaries
}

pub fn check_private_allocation(source: u64, destination: u64, entries: usize) {
    let result = private_allocation(source, destination, entries);
    let ok = private_allocation(1,1,0);
    let no = private_allocation(1,2,0);
    assert(ok && !no && (result <==> (source == destination && entries < 1))); // checks private_allocation_rule with skill_exchange_client::check_private_allocation in skill_exchange::skill_exchange_boundaries
}

pub fn check_attempt_gap(missing: bool, interrupted: Option<()>) {
    let result = attempt_gap(missing, interrupted);
    let ok = attempt_gap(false, Some(()));
    let no = attempt_gap(false, None);
    assert(ok && !no && (result <==> (missing || interrupted is Some))); // checks attempt_gap_rule with skill_exchange_client::check_attempt_gap in skill_exchange::skill_exchange_boundaries
}

pub fn check_first_free_attempt(count: u32, index: u32) {
    let result = first_free_attempt(count, index);
    let ok = first_free_attempt(0, 1);
    let no = first_free_attempt(2, 4);
    assert(ok && !no && (result <==> ((count as int) + 1 == index))); // checks first_free_attempt_rule with skill_exchange_client::check_first_free_attempt in skill_exchange::skill_exchange_boundaries
}
}
