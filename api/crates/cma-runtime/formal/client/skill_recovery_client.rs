use cma_runtime::skill_recovery::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_legacy_search(prepared: bool, publication: Option<bool>) {
    let result = legacy_search(prepared, publication);
    let ok = legacy_search(false, Some(false));
    let no = legacy_search(false, None);
    assert(ok && !no && (result <==> (!prepared && publication is Some && !publication->Some_0))); // checks legacy_search_rule with skill_recovery_client::check_legacy_search in skill_recovery::skill_recovery_boundaries
}

pub fn check_predecessor_origin(record: Result<Option<(bool, bool, bool, bool)>, ()>, receipt: Option<()>) {
    let result = predecessor_origin(record, receipt);
    let ok = predecessor_origin(Ok(Some((false,false,false,false))), Some(()));
    let no = predecessor_origin(Ok(None), Some(()));
    assert(ok is Recorded && no is Conflict && (record is Err ==> result is Conflict)); // checks predecessor_origin_rule with skill_recovery_client::check_predecessor_origin in skill_recovery::skill_recovery_boundaries
}

pub fn check_probe_unrecorded(attempts: u32) {
    let result = probe_unrecorded(attempts);
    let ok = probe_unrecorded(1);
    let no = probe_unrecorded(0);
    assert(ok && !no && (result <==> (attempts > 0))); // checks probe_unrecorded_rule with skill_recovery_client::check_probe_unrecorded in skill_recovery::skill_recovery_boundaries
}

pub fn check_reclaim_permitted(retain_previous: bool, entries: Option<usize>) {
    let result = reclaim_permitted(retain_previous, entries);
    let ok = reclaim_permitted(false, Some(2));
    let no = reclaim_permitted(false, None);
    assert(ok && !no && (result <==> (!retain_previous && entries is Some))); // checks reclaim_permitted_rule with skill_recovery_client::check_reclaim_permitted in skill_recovery::skill_recovery_boundaries
}

pub fn check_stage_width(entries: usize) {
    let result = stage_width(entries);
    let ok = stage_width(2);
    let no = stage_width(1);
    assert(ok && !no && (result <==> (1 < entries < 3))); // checks stage_width_rule with skill_recovery_client::check_stage_width in skill_recovery::skill_recovery_boundaries
}

pub fn check_stage_member(name: &str) {
    proof { reveal_strlit("previous"); reveal_strlit("new"); }
    let result = stage_member(name);
    let ok = stage_member("previous");
    let no = stage_member("newer");
    assert(ok && !no && (result <==> (name@ == "new"@ || name@ == "previous"@))); // checks stage_member_rule with skill_recovery_client::check_stage_member in skill_recovery::skill_recovery_boundaries
}

pub fn check_resume_isolation(isolated: bool, staged: Option<()>) {
    let result = resume_isolation(isolated, staged);
    let ok = resume_isolation(true, None);
    let no = resume_isolation(true, Some(()));
    assert(ok && !no && (result <==> (!(isolated && staged is Some)))); // checks resume_isolation_rule with skill_recovery_client::check_resume_isolation in skill_recovery::skill_recovery_boundaries
}

pub fn check_new_isolation(record: Option<()>, staged: Option<()>) {
    let result = new_isolation(record, staged);
    let ok = new_isolation(None, Some(()));
    let no = new_isolation(Some(()), Some(()));
    assert(ok && !no && (result <==> (record is None && staged is Some))); // checks new_isolation_rule with skill_recovery_client::check_new_isolation in skill_recovery::skill_recovery_boundaries
}

pub fn check_isolation_commit(isolated: bool, held: Option<()>) {
    let result = isolation_commit(isolated, held);
    let ok = isolation_commit(false, Some(()));
    let no = isolation_commit(false, None);
    assert(ok && !no && (result <==> (!isolated && held is Some))); // checks isolation_commit_rule with skill_recovery_client::check_isolation_commit in skill_recovery::skill_recovery_boundaries
}

pub fn check_retired_source(active: bool, held: Option<()>, isolated: bool, reclaim: bool) {
    let result = retired_source(active, held, isolated, reclaim);
    let ok = retired_source(false, None, true, true);
    let no = retired_source(false, None, true, false);
    assert(ok && !no && (result <==> (!active && (held is Some || (isolated && reclaim))))); // checks retired_source_rule with skill_recovery_client::check_retired_source in skill_recovery::skill_recovery_boundaries
}

pub fn check_settled_empty(entries: Option<usize>) {
    let result = settled_empty(entries);
    let ok = settled_empty(Some(0));
    let no = settled_empty(None);
    assert(ok && !no && (result <==> (entries is Some && entries->Some_0 == 0))); // checks settled_empty_rule with skill_recovery_client::check_settled_empty in skill_recovery::skill_recovery_boundaries
}

pub fn check_extraction_queued(moved: bool, queued: Option<bool>) {
    let result = extraction_queued(moved, queued);
    let ok = extraction_queued(true, Some(true));
    let no = extraction_queued(true, None);
    assert(ok && !no && (result <==> (moved ==> queued is Some && queued->Some_0))); // checks extraction_queued_rule with skill_recovery_client::check_extraction_queued in skill_recovery::skill_recovery_boundaries
}

pub fn check_unlinked(status: i32) {
    let result = unlinked(status);
    let ok = unlinked(0);
    let no = unlinked(-1);
    assert(ok && !no && (result <==> (-1 < status < 1))); // checks unlinked_rule with skill_recovery_client::check_unlinked in skill_recovery::skill_recovery_boundaries
}

pub fn check_allocation_retry(code: Option<i32>, exists: i32) {
    let result = allocation_retry(code, exists);
    let ok = allocation_retry(Some(17), 17);
    let no = allocation_retry(Some(13), 17);
    assert(ok && !no && (result <==> (code is Some && code->Some_0 == exists))); // checks allocation_retry_rule with skill_recovery_client::check_allocation_retry in skill_recovery::skill_recovery_boundaries
}
}
