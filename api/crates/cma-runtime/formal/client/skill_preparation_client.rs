use cma_runtime::skill_preparation::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_attempt_readable(gap: bool, index: u32, limit: u32) {
    let result = attempt_readable(gap, index, limit);
    let ok = attempt_readable(false, 5, 5);
    let no = attempt_readable(true, 2, 5);
    assert(ok && !no && (result ==> !gap && index <= limit)); // checks attempt_readable_rule with skill_preparation_client::check_attempt_readable in skill_preparation::skill_preparation_boundaries
}

pub fn check_attempt_complete(record: &[u8], request: &[u8]) {
    let result = attempt_complete(record, request);
    let ok = attempt_complete(b"abc", b"abc");
    let no = attempt_complete(b"ab", b"abc");
    assert(ok && !no && (result ==> record@.len() == request@.len())); // checks attempt_complete_rule with skill_preparation_client::check_attempt_complete in skill_preparation::skill_preparation_boundaries
}

pub fn check_interrupted_write(record: &[u8], request: &[u8]) {
    let result = interrupted_write(record, request);
    let no = interrupted_write(b"abc", b"abc");
    assert(!no && ((record@.len() == 0 && request@.len() > 0 ==> result) && (result ==> record@.len() < request@.len()))); // checks interrupted_write_rule with skill_preparation_client::check_interrupted_write in skill_preparation::skill_preparation_boundaries
}

pub fn check_attempt_available(count: u32, limit: u32) {
    let result = attempt_available(count, limit);
    let ok = attempt_available(4, 5);
    let no = attempt_available(5, 5);
    assert(ok && !no && (result ==> count < limit)); // checks attempt_available_rule with skill_preparation_client::check_attempt_available in skill_preparation::skill_preparation_boundaries
}

pub fn check_search_fits(first: usize, probes: usize) {
    let result = search_fits(first, probes);
    let ok = search_fits(usize::MAX - 1, 1);
    let no = search_fits(usize::MAX, 1);
    assert(ok && !no && (result ==> first as int + probes <= usize::MAX)); // checks search_fits_rule with skill_preparation_client::check_search_fits in skill_preparation::skill_preparation_boundaries
}

pub fn check_allocation_matches(record: &[u8], canonical: Option<&[u8]>) {
    let result = allocation_matches(record, canonical);
    let ok = allocation_matches(b"1:3", Some(b"1:3"));
    let no = allocation_matches(b"01:3", Some(b"1:3"));
    assert(ok && !no && (result ==> canonical is Some)); // checks allocation_matches_rule with skill_preparation_client::check_allocation_matches in skill_preparation::skill_preparation_boundaries
}

pub fn check_proof_file(regular: bool, symlink: bool, size: u64) {
    let result = proof_file(regular, symlink, size);
    let ok = proof_file(true, false, 4096);
    let no = proof_file(true, false, 4097);
    assert(ok && !no && (result ==> !symlink && size <= 4096)); // checks proof_file_rule with skill_preparation_client::check_proof_file in skill_preparation::skill_preparation_boundaries
}

pub fn check_proof_request(stored: &str, requested: &str) {
    let result = proof_request(stored, requested);
    let ok = proof_request("a", "a");
    let no = proof_request("a", "A");
    assert(ok && !no && (result ==> stored@ == requested@)); // checks proof_request_rule with skill_preparation_client::check_proof_request in skill_preparation::skill_preparation_boundaries
}

pub fn check_proof_digest(digest: &[u8]) {
    let result = proof_digest(digest);
    let no = proof_digest(b"F");
    assert(!no && ((cma_runtime::enforcement::lowercase_hex(digest@, 64) ==> result) && (result ==> digest@.len() == 64))); // checks proof_digest_rule with skill_preparation_client::check_proof_digest in skill_preparation::skill_preparation_boundaries
}

pub fn check_legacy_evidence(candidate: bool, previous: bool, comparison: bool, tree: bool) {
    let result = legacy_evidence(candidate, previous, comparison, tree);
    let ok = legacy_evidence(false, false, false, false);
    let no = legacy_evidence(false, false, false, true);
    assert(ok && !no && (result ==> !tree && !candidate)); // checks legacy_evidence_rule with skill_preparation_client::check_legacy_evidence in skill_preparation::skill_preparation_boundaries
}

pub fn check_recoverable_attempt(count: u32, interrupted: bool) {
    let result = recoverable_attempt(count, interrupted);
    let ok = recoverable_attempt(1, false);
    let no = recoverable_attempt(1, true);
    assert(ok && !no && (result ==> count > 0)); // checks recoverable_attempt_rule with skill_preparation_client::check_recoverable_attempt in skill_preparation::skill_preparation_boundaries
}

pub fn check_published_tree(installed: bool, displaced: bool) {
    let result = published_tree(installed, displaced);
    let ok = published_tree(false, true);
    let no = published_tree(false, false);
    assert(ok && !no && (installed ==> result)); // checks published_tree_rule with skill_preparation_client::check_published_tree in skill_preparation::skill_preparation_boundaries
}

pub fn check_tree_evidence(actual: Option<&str>, expected: &str) {
    let result = tree_evidence(actual, expected);
    let ok = tree_evidence(Some("a"), "a");
    let no = tree_evidence(None, "");
    assert(ok && !no && (result ==> actual is Some)); // checks tree_evidence_rule with skill_preparation_client::check_tree_evidence in skill_preparation::skill_preparation_boundaries
}

pub fn check_isolation_binding(name: &str, prefix: &str, numbered: Option<&str>, saved: &str, original: &str) {
    let result = isolation_binding(name, prefix, numbered, saved, original);
    let ok = isolation_binding("x-1", "x", Some("x-1"), "d", "d");
    let no = isolation_binding("x-01", "x", Some("x-1"), "d", "d");
    assert(ok && !no && (result ==> saved@ == original@)); // checks isolation_binding_rule with skill_preparation_client::check_isolation_binding in skill_preparation::skill_preparation_boundaries
}

pub fn check_isolation_retired(isolated: bool, reclaim: bool) {
    let result = isolation_retired(isolated, reclaim);
    let ok = isolation_retired(true, true);
    let no = isolation_retired(true, false);
    assert(ok && !no && (result ==> isolated && reclaim)); // checks isolation_retired_rule with skill_preparation_client::check_isolation_retired in skill_preparation::skill_preparation_boundaries
}
}
