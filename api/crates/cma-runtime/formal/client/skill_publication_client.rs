use cma_runtime::skill_publication::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_published_receipt(observed: Option<(&str, &str, &str, &str, &str)>, expected: (&str, &str, &str, &str, &str)) {
    let result = published_receipt(observed, expected);
    let ok = published_receipt(Some(("o","r","a","s","h")), ("o","r","a","s","h"));
    let no = published_receipt(Some(("o","r","a","s","H")), ("o","r","a","s","h"));
    assert(ok && !no && (result ==> observed is Some && observed->Some_0.4@ == expected.4@)); // checks published_receipt_rule with skill_publication_client::check_published_receipt in skill_publication::skill_publication_boundaries
}

pub fn check_proof_optional(published: bool, pending: Option<(u64, u64)>) {
    let result = proof_optional(published, pending);
    let ok = proof_optional(true, None);
    let no = proof_optional(true, Some((1,2)));
    assert(ok && !no && (result ==> published && pending is None)); // checks proof_optional_rule with skill_publication_client::check_proof_optional in skill_publication::skill_publication_boundaries
}

pub fn check_replay_authorized(published: bool, predecessor: bool) {
    let result = replay_authorized(published, predecessor);
    let ok = replay_authorized(false, true);
    let no = replay_authorized(false, false);
    assert(ok && !no && (result ==> published || predecessor)); // checks replay_authorized_rule with skill_publication_client::check_replay_authorized in skill_publication::skill_publication_boundaries
}

pub fn check_reservation_needed(comparison: Option<&str>, reserved: bool) {
    let result = reservation_needed(comparison, reserved);
    let ok = reservation_needed(Some("c"), true);
    let no = reservation_needed(Some("c"), false);
    assert(ok && !no && (result && !reserved ==> comparison is None)); // checks reservation_needed_rule with skill_publication_client::check_reservation_needed in skill_publication::skill_publication_boundaries
}

pub fn check_terminal_evidence(retryable: Option<bool>) {
    let result = terminal_evidence(retryable);
    let ok = terminal_evidence(Some(false));
    let no = terminal_evidence(None);
    assert(ok && !no && (result ==> retryable == Some(false))); // checks terminal_evidence_rule with skill_publication_client::check_terminal_evidence in skill_publication::skill_publication_boundaries
}

pub fn check_previous_unavailable(code: &str) {
    proof { reveal_strlit("skill_unavailable"); reveal_strlit("skill_unavailable_now"); }
    let result = previous_unavailable(code);
    let ok = previous_unavailable("skill_unavailable");
    let no = previous_unavailable("skill_unavailable_now");
    assert(ok && !no && (result ==> code@.len() == 17)); // checks previous_unavailable_rule with skill_publication_client::check_previous_unavailable in skill_publication::skill_publication_boundaries
}

pub fn check_retry_budget(before: bool, retryable: Option<bool>) {
    let result = retry_budget(before, retryable);
    let ok = retry_budget(true, Some(true));
    let no = retry_budget(false, Some(true));
    assert(ok && !no && (result ==> before && retryable is Some)); // checks retry_budget_rule with skill_publication_client::check_retry_budget in skill_publication::skill_publication_boundaries
}

pub fn check_discard_previous(retain: bool, identity: Option<(u64, u64)>) {
    let result = discard_previous(retain, identity);
    let ok = discard_previous(false, Some((1,2)));
    let no = discard_previous(true, Some((1,2)));
    assert(ok && !no && (result ==> !retain && identity is Some)); // checks discard_previous_rule with skill_publication_client::check_discard_previous in skill_publication::skill_publication_boundaries
}

pub fn check_archive_member(observed: Option<Option<&str>>, expected: Option<&str>) {
    let result = archive_member(observed, expected);
    let ok = archive_member(Some(None), None);
    let no = archive_member(None, None);
    assert(ok && !no && (result ==> observed is Some)); // checks archive_member_rule with skill_publication_client::check_archive_member in skill_publication::skill_publication_boundaries
}

pub fn check_retain_extras(observed: usize, expected: usize) {
    let result = retain_extras(observed, expected);
    let ok = retain_extras(3, 2);
    let no = retain_extras(2, 2);
    assert(ok && !no && (result ==> observed != expected)); // checks retain_extras_rule with skill_publication_client::check_retain_extras in skill_publication::skill_publication_boundaries
}

pub fn check_comparison_path(length: usize, separators: usize) {
    let result = comparison_path(length, separators);
    let ok = comparison_path(4096, 64);
    let no = comparison_path(1, 65);
    assert(ok && !no && (result ==> length <= 4096 && separators <= 64)); // checks comparison_path_rule with skill_publication_client::check_comparison_path in skill_publication::skill_publication_boundaries
}

pub fn check_root_marker(length: usize, name: &str, marker: &str) {
    let result = root_marker(length, name, marker);
    let ok = root_marker(0, "m", "m");
    let no = root_marker(1, "m", "m");
    assert(ok && !no && (result ==> length == 0)); // checks root_marker_rule with skill_publication_client::check_root_marker in skill_publication::skill_publication_boundaries
}

pub fn check_file_unchanged(before: (u64, i64, i64, i64, i64), after: (u64, i64, i64, i64, i64)) {
    let result = file_unchanged(before, after);
    let ok = file_unchanged((1,2,3,4,5), (1,2,3,4,5));
    let no = file_unchanged((1,2,3,4,5), (1,2,3,4,6));
    assert(ok && !no && (result ==> before.4 == after.4)); // checks file_unchanged_rule with skill_publication_client::check_file_unchanged in skill_publication::skill_publication_boundaries
}
}
