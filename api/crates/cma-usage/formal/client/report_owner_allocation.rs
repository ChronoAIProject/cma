use cma_usage::{allocation_size, allocation_cursor_amount, allocation_page_length, allocation_rank_at, allocation_amount_bits, allocation_cursor_position, allocation_rank, allocation_limit, allocation_metric, allocation_member_matches, owner_allocation_access, owner_allocation_coverage, owner_allocation_identity, owner_allocation_window};
use cma_usage::sandbox_metrics::{Metric, MetricsError};
use vstd::prelude::*;

verus! {

fn check_owner_allocation_access() {
    let tenant = owner_allocation_access(false);
    assert(tenant matches Err(MetricsError::Forbidden)); // checks owner_allocation_access_rule as export_owner_allocation_access with check_owner_allocation_access in report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
    let admin = owner_allocation_access(true);
    assert(admin is Ok);
}

fn check_owner_allocation_coverage() {
    let exact = owner_allocation_coverage(3, Some(3));
    let missing_member = owner_allocation_coverage(2, Some(3));
    assert(!missing_member); // checks owner_allocation_coverage_rule as export_owner_allocation_coverage with check_owner_allocation_coverage in report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
    let no_total = owner_allocation_coverage(0, None);
    let negative = owner_allocation_coverage(-1, Some(u64::MAX));
    assert(exact && !no_total && !negative);
}

fn check_owner_allocation_window() {
    let first = owner_allocation_window(4, None, 2);
    assert(first == Some((0, 3))); // checks owner_allocation_window_rule as export_owner_allocation_window with check_owner_allocation_window in report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
    let final_page = owner_allocation_window(4, Some(2), 2);
    let exhausted = owner_allocation_window(4, Some(3), 2);
    let invalid = owner_allocation_window(4, Some(4), 2);
    assert(final_page == Some((3, 4)) && exhausted == Some((4, 4)) && invalid.is_none());
}

fn check_owner_allocation_identity() {
    proof { reveal_strlit(""); reveal_strlit("a"); }
    let changed_source = owner_allocation_identity("a", Some("a"), Some(""), Some(0), 0);
    assert(!changed_source); // checks owner_allocation_identity_rule as export_owner_allocation_identity with check_owner_allocation_identity in report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
    let exact = owner_allocation_identity("a", Some("a"), Some("a"), Some(0), 0);
    let wrong_rank = owner_allocation_identity("a", Some("a"), Some("a"), Some(1), 0);
    assert(exact && !wrong_rank);
}


fn check_allocation_amount_bits() {
    let negative_zero = allocation_amount_bits(0x8000_0000_0000_0000);
    let positive_infinity = allocation_amount_bits(0x7ff0_0000_0000_0000);
    assert(negative_zero == Some(0x8000_0000_0000_0000) && positive_infinity.is_none()); // checks allocation_amount_bits_rule as export_allocation_amount_bits with check_allocation_amount_bits in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
    let last = allocation_amount_bits(0x7fef_ffff_ffff_ffff);
    let negative_subnormal = allocation_amount_bits(0x8000_0000_0000_0001);
    let nan = allocation_amount_bits(0x7ff0_0000_0000_0001);
    assert(last == Some(0x7fef_ffff_ffff_ffff) && negative_subnormal.is_none() && nan.is_none());
}

fn check_allocation_cursor_position(owner: &str) {
    let mut owners = Vec::new();
    let missing = allocation_cursor_position(owners.as_slice(), owner);
    assert(missing.is_none());
    owners.push(owner);
    owners.push(owner);
    assert(owners@.len() == 2);
    assert(owners@[0]@ == owner@);
    let first = allocation_cursor_position(owners.as_slice(), owner);
    assert(first is Some);
    assert(first->Some_0 > 0 ==> owners@[0]@ != owner@); // checks allocation_cursor_position_rule as export_allocation_cursor_position with check_allocation_cursor_position in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
    assert(first == Some(0));
}

fn check_allocation_rank(rank: i64) {
    let next = allocation_rank(rank);
    assert(next matches Some(value) ==> value as int == rank as int + 1); // checks allocation_rank_rule as export_allocation_rank with check_allocation_rank in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
    let initial = allocation_rank(0);
    let overflow = allocation_rank(i64::MAX);
    assert(initial == Some(1) && overflow.is_none());
}

fn check_allocation_limit() {
    let exact = allocation_limit(Some(200), Some(4096));
    assert(exact == Some(200)); // checks allocation_limit_rule as export_allocation_limit with check_allocation_limit in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
    let default = allocation_limit(None, None);
    let too_wide = allocation_limit(Some(200), Some(4097));
    let missing = allocation_limit(Some(200), Some(0));
    assert(default == Some(50) && too_wide.is_none() && missing.is_none());
}

fn check_allocation_metric() {
    let cpu = allocation_metric(Metric::Cpu);
    assert(cpu.index == 0 && cpu.field@ == "cpu_core_hours"@ && cpu.unit@ == "core-hours"@); // checks allocation_metric_rule as export_allocation_metric with check_allocation_metric in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
    let memory = allocation_metric(Metric::Memory);
    let disk = allocation_metric(Metric::Disk);
    assert(memory.index == 1 && memory.field@ == "memory_gib_hours"@);
    assert(disk.index == 2 && disk.field@ == "disk_gib_hours"@);
}

fn check_allocation_member(member: &str, observed: &str) {
    let exact = allocation_member_matches(member, Some(observed));
    assert(exact == (member@ == observed@)); // checks allocation_member_rule as export_allocation_member with check_allocation_member in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
    let missing = allocation_member_matches(member, None);
    assert(!missing);
}

fn check_allocation_size() {
    let exact = allocation_size(3, 3);
    let wrong_count = allocation_size(3, 4);
    let missing = allocation_size(3, 2);
    assert(exact && !wrong_count && !missing); // checks allocation_size_rule as export_allocation_size with check_allocation_size in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
}

fn check_allocation_page_length(start: usize, end: usize, actual: usize) {
    let valid = allocation_page_length(start, end, actual);
    assert(valid == (start as int + actual as int == end as int)); // checks allocation_page_length_rule as export_allocation_page_length with check_allocation_page_length in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
    let short = allocation_page_length(2, 5, 2);
    let exact = allocation_page_length(2, 5, 3);
    assert(!short && exact);
}

fn check_allocation_cursor_amount() {
    let exact = allocation_cursor_amount(Some(0), 0);
    let other_zero = allocation_cursor_amount(Some(0x8000_0000_0000_0000), 0);
    let absent = allocation_cursor_amount(None, 0);
    assert(exact && !other_zero && !absent); // checks allocation_cursor_amount_rule as export_allocation_cursor_amount with check_allocation_cursor_amount in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
}

fn check_allocation_rank_at(start: usize, offset: usize) {
    let index = allocation_rank_at(start, offset);
    assert(index matches Some(value) ==> value as int == start as int + offset as int); // checks allocation_rank_at_rule as export_allocation_rank_at with check_allocation_rank_at in report_owner_allocation::amounts_preserve_finite_binary64_boundaries
    let exact = allocation_rank_at(2, 3);
    let overflow = allocation_rank_at(usize::MAX, 1);
    assert(exact == Some(5) && overflow.is_none());
}
}
