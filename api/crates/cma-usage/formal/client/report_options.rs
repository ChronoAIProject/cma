use cma_usage::report_options_rules::*;
use cma_usage::sandbox_metrics::MetricsError;
use vstd::prelude::*;

verus! {

fn check_owner_options_source() {
    proof { reveal_strlit("x"); reveal_strlit(""); }
    assert("x"@[0] == 'x');
    assert(!cma_usage::completeness_contract::unicode_whitespace('x'));
    let restricted = owner_options_source(false, "x");
    assert(restricted is RetainedSearch); // checks owner_options_source_rule as export_owner_options_source with check_owner_options_source in report_options::options_require_current_directory_authority
    let directory = owner_options_source(true, "x");
    let ids = owner_options_source(false, "");
    let merged = owner_options_source(true, "");
    assert(directory is DirectorySearch && ids is RetainedIds && merged is DirectoryAndRetainedIds);
}

fn check_options_range() {
    let selected = options_range(Some("owner-a"), Some("owner-f"));
    assert(selected matches OptionsRange::Selected(value) && value@ == "owner-a"@); // checks options_range_rule as export_options_range with check_options_range in report_options::options_require_current_directory_authority
    let after = options_range(None, Some("owner-f"));
    let all = options_range(None, None);
    assert(after matches OptionsRange::After(value) && value@ == "owner-f"@);
    assert(all is All);
}

fn check_options_access() {
    let result = options_access(false);
    assert(result matches Err(MetricsError::Forbidden)); // checks options_access_rule as export_options_access with check_options_access in report_options::options_require_current_directory_authority
    let admin = options_access(true);
    assert(admin is Ok);
}

fn check_options_cursor(count: usize, limit: u16) {
    let result = options_cursor(count, limit);
    assert(result matches Ok(Some(index)) ==> index as int + 2 == count as int);
    let lookahead = options_cursor(4, 3);
    assert(lookahead == Ok(Some(2))); // checks options_cursor_rule as export_options_cursor with check_options_cursor in report_options::options_require_current_directory_authority
    let exact = options_cursor(3, 3);
    let empty = options_cursor(0, 3);
    let impossible_page = options_cursor(1, 0);
    assert(exact == Ok(None) && empty == Ok(None));
    assert(impossible_page matches Err(MetricsError::Unavailable));
}

fn check_options_regex_escape() {
    let grouping = options_regex_escape('(');
    assert(grouping); // checks options_regex_escape_rule as export_options_regex_escape with check_options_regex_escape in report_options::options_require_current_directory_authority
    let separator = options_regex_escape('-');
    let letter = options_regex_escape('é');
    assert(!separator && !letter);
}

fn check_options_page_size(limit: u16) {
    let requested = options_page_size(limit);
    assert(requested as int == limit as int + 1); // checks options_page_size_rule as export_options_page_size with check_options_page_size in report_options::options_require_current_directory_authority
    let last = options_page_size(u16::MAX);
    let empty = options_page_size(0);
    assert(last == 65_536 && empty == 1);
}


fn check_options_read(owner: &str) {
    proof { reveal_strlit("x"); reveal_strlit(""); }
    assert("x"@[0] == 'x');
    assert(!cma_usage::completeness_contract::unicode_whitespace('x'));
    let sandbox = options_read(DiscoveryKind::Sandbox, false, Some(owner), "x");
    assert(sandbox matches OptionsRead::Sandbox { owner: Some(scoped), search: Some(name) } // checks options_read_rule as export_options_read with check_options_read in report_options::options_require_current_directory_authority
        && scoped@ == owner@ && name@ == "x"@);
    let runtime = options_read(DiscoveryKind::Runtime, false, Some(owner), "");
    assert(runtime matches OptionsRead::Runtime { search: None });
    let restricted = options_read(DiscoveryKind::Owner, false, None, "x");
    assert(restricted matches OptionsRead::Owner(OwnerOptionsSource::RetainedSearch));
}
}
