use cma_sandbox_contract::tool_diff::{
    diff_append, diff_line, diff_report_mode, diff_total_lines, DiffLineChange,
    DiffLineCounts, FileDiffCounts,
};
use vstd::prelude::*;

verus! {

pub fn check_diff_append() {
    let input = &[0x61u8, 0xF0, 0x9F, 0xAA, 0xB4, 0x7A];
    let split = diff_append(input, 16_382);
    let fit = diff_append(input, 16_378);
    let none = diff_append(input, 16_384);
    assert(split.bytes == 1 && split.truncated && fit.bytes == 6 && !fit.truncated && none.bytes == 0); // checks diff_append_rule with tool_diff_client::check_diff_append in tool_diff::diff_text_uses_the_maximum_complete_utf8_prefix
}

pub fn check_diff_line() {
    let inc = diff_line(DiffLineCounts { added: 3, removed: 7 }, DiffLineChange::Add);
    let dec = diff_line(DiffLineCounts { added: 3, removed: 7 }, DiffLineChange::Remove);
    let overflow = diff_line(DiffLineCounts { added: u64::MAX, removed: 0 }, DiffLineChange::Add);
    let ghost added = inc.is_some() && inc.unwrap().added == 4 && inc.unwrap().removed == 7;
    let ghost removed = dec.is_some() && dec.unwrap().added == 3 && dec.unwrap().removed == 8;
    assert(added && removed && overflow.is_none()); // checks diff_line_rule with tool_diff_client::check_diff_line in tool_diff::line_counts_follow_the_observed_change_or_refuse_overflow
}

pub fn check_diff_report_mode() {
    let exact = FileDiffCounts { lines: DiffLineCounts { added: 2, removed: 3 }, exact: true };
    let incomplete = FileDiffCounts { lines: DiffLineCounts { added: 4, removed: 0 }, exact: false };
    let mixed = diff_report_mode(&[((), exact), ((), incomplete)]);
    let empty = diff_report_mode::<()>(&[]);
    let all = diff_report_mode(&[((), exact)]);
    assert(mixed is Incomplete && empty is Empty && all is Exact); // checks diff_report_mode_rule with tool_diff_client::check_diff_report_mode in tool_diff::file_stats_are_exact_only_when_every_file_finished_before_its_cutoff
}

pub fn check_diff_totals() {
    let first = FileDiffCounts { lines: DiffLineCounts { added: 3, removed: 7 }, exact: true };
    let next = FileDiffCounts { lines: DiffLineCounts { added: 19, removed: 1 }, exact: true };
    let max = FileDiffCounts { lines: DiffLineCounts { added: 0, removed: u64::MAX }, exact: true };
    let sum = diff_total_lines(&[((), first), ((), next)]);
    let overflow = diff_total_lines(&[((), max), ((), next)]);
    let ghost exact = sum.is_some() && sum.unwrap().added == 22 && sum.unwrap().removed == 8;
    assert(exact && overflow.is_none()); // checks diff_total_lines_rule with tool_diff_client::check_diff_totals in tool_diff::aggregate_counts_use_both_counters_and_refuse_overflow
}

}
