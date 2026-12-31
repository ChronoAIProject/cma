use cma_usage::{
    allowed_resolution, blank_text, canonical_status_ranks, chart_steps, contains_rank, control_at,
    eligible_step, filter_identity, finalized_range, first_step, fits_chart, literal_text_bytes,
    minimum_resolution, no_control, normalized_search, opaque_id_bytes, option_limit,
    optional_bytes, owner_limit, page_limit, prepare_report_input,
    report_resolution, report_window_and_step, requested_range, series_limit,
    validate_report_identity, GroupBy, QueryMessage, QueryRefusal, Range, ReportIdentity,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_finalized_range() {
    let range = finalized_range(20, 100, 180);
    assert(range.from == 20 && range.to == 60); // checks report_validation::finalized_range_rule as finalized_range with check_finalized_range in report_query_validation::report_filter_normalization_and_precedence
    let empty = finalized_range(20, 100, 59);
    assert(empty.from == 20 && empty.to == 20);
}

pub fn check_finalized_range_bounds(from: u64, to: u64, now: u64) {
    let range = finalized_range(from, to, now);
    assert(range.from == from && from <= range.to);
    assert(from <= to ==> range.to <= to);
    assert(from <= now as int - 120 ==> range.to <= now as int - 120);
}

pub fn check_requested_range() {
    let result = requested_range(None, None, 100_001);
    assert(result == Ok(Range { from: 13_560, to: 99_960 }));
    let refused = requested_range(Some(1), Some(604_801), 604_800);
    assert(refused == Err(QueryRefusal::Range)); // checks report_validation::requested_range_rule as requested_range with check_requested_range in report_query_validation::report_filter_normalization_and_precedence
}

pub fn check_report_resolution() {
    let result = report_resolution(Range { from: 1, to: 604_801 }, Some(300));
    proof {
        let steps = chart_steps();
        assert(steps[5] == 600);
        assert forall |i: int| 0 <= i < 5 implies !eligible_step(1, 604_801, 300, steps[i]) by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4);
            assert(!eligible_step(1, 604_801, 300, 60)) by(compute_only);
            assert(!eligible_step(1, 604_801, 300, 120)) by(compute_only);
            assert(!eligible_step(1, 604_801, 300, 180)) by(compute_only);
            assert(!eligible_step(1, 604_801, 300, 240)) by(compute_only);
            assert(!eligible_step(1, 604_801, 300, 300)) by(compute_only);
            assert(steps[0] == 60 && steps[1] == 120 && steps[2] == 180 && steps[3] == 240 && steps[4] == 300);
        }
        assert(first_step(1, 604_801, 300, 5));
        assert forall |i: int| first_step(1, 604_801, 300, i) implies i == 5 by {
            if i > 5 { assert(eligible_step(1, 604_801, 300, steps[5])); }
        }
    }
    assert(result == Err(QueryRefusal::Step(600))); // checks report_validation::report_resolution_rule as report_resolution with check_report_resolution in report_query_validation::report_filter_normalization_and_precedence
    let selected = report_resolution(Range { from: 1, to: 604_801 }, Some(600));
    assert(selected == Ok(600));
}

pub fn check_control_and_literal() {
    let c1 = [194u8, 159];
    assert(c1@ == seq![194u8, 159]);
    assert(control_at(c1@, 0));
    let valid = no_control(&c1);
    assert(!valid); // checks report_validation::control_free as no_control with check_control_and_literal in report_query_validation::report_filter_normalization_and_precedence
    let ordinary = no_control(&[b'x']);
    assert(ordinary);
}

pub fn check_control_byte_refusal(bytes: &[u8], index: usize)
    requires index < bytes.len(),
{
    let clean = no_control(bytes);
    assert(bytes@[index as int] < 32 ==> !clean) by {
        if bytes@[index as int] < 32 {
            assert(control_at(bytes@, index as int));
        }
    }
}

proof fn literal_space_bytes()
    ensures
        " ".spec_bytes() == seq![32u8],
        forall |i: int| 0 <= i < " "@.len()
            ==> cma_usage::completeness_contract::unicode_whitespace(#[trigger] " "@[i]),
{
    reveal_strlit(" ");
    is_ascii_spec_bytes(" ");
    assert(" ".spec_bytes() =~= seq![32u8]);
}

pub fn check_literal_bounds() {
    proof {
        literal_space_bytes();
        reveal_strlit("x");
        is_ascii_spec_bytes("x");
        assert("x".spec_bytes() =~= seq![b'x']);
        assert(!cma_usage::completeness_contract::unicode_whitespace("x"@[0]));
    }
    let blank = literal_text_bytes(" ", 1);
    assert(!blank); // checks report_validation::literal_text as literal_text_bytes with check_literal_bounds in report_query_validation::report_filter_normalization_and_precedence
    let allowed = literal_text_bytes("x", 1);
    assert(allowed);
    let too_long = literal_text_bytes("x", 0);
    assert(!too_long);
}

pub fn check_opaque_id() {
    let short = [115u8, 98, 120, 95, 48];
    let prefix = [115u8, 98, 120, 95];
    let result = opaque_id_bytes(&short, &prefix);
    assert(!result); // checks report_validation::opaque_id_rule as opaque_id_bytes with check_opaque_id in report_query_validation::report_filter_normalization_and_precedence
    let valid = [b'a'; 32];
    assert(valid@ =~= Seq::new(32, |_: int| b'a'));
    assert forall |i: int| 0 <= i < 32 implies #[trigger] valid@[i] == b'a' by { }
    let accepted = opaque_id_bytes(&valid, &[]);
    assert(accepted);
}

pub fn check_page_limit() {
    let result = page_limit(Some(201), None, true, false);
    assert(result == Err(QueryRefusal::Page)); // checks report_validation::page_rule as page_limit with check_page_limit in report_query_validation::page_series_owner_and_option_refusals_keep_public_priority
    let result = page_limit(None, Some(4096), false, false);
    assert(result == Ok(50));
}

pub fn check_page_precedence(limit: u16, cursor_len: usize, owner_sort: bool, admin: bool) {
    let result = page_limit(Some(limit), Some(cursor_len), owner_sort, admin);
    assert((limit == 0 || limit > 200 || cursor_len > 4096) ==> result == Err(QueryRefusal::Page));
    assert((1 <= limit <= 200 && cursor_len <= 4096 && owner_sort && !admin)
        ==> result == Err(QueryRefusal::Forbidden));
    assert((1 <= limit <= 200 && cursor_len <= 4096 && (!owner_sort || admin))
        ==> result == Ok(limit));
}

pub fn check_series_limit() {
    proof { literal_space_bytes(); reveal_strlit(" "); }
    let blank = series_limit(GroupBy::Owner, Some(20), Some(" "), true);
    assert(blank == Err(QueryRefusal::Series)); // checks report_validation::series_rule as series_limit with check_series_limit in report_query_validation::page_series_owner_and_option_refusals_keep_public_priority
    let forbidden = series_limit(GroupBy::Owner, Some(21), Some(" "), false);
    assert(forbidden == Err(QueryRefusal::Forbidden));
    let default = series_limit(GroupBy::Sandbox, None, None, false);
    assert(default == Ok(10));
}

pub fn check_owner_limit() {
    proof {
        literal_space_bytes();
        reveal_strlit("");
        is_ascii_spec_bytes("");
        assert("".spec_bytes() =~= Seq::<u8>::empty());
    }
    let result = owner_limit(" ", Some(0), None);
    assert(result == Err(QueryRefusal::OwnerSearch)); // checks report_validation::owner_rule as owner_limit with check_owner_limit in report_query_validation::page_series_owner_and_option_refusals_keep_public_priority
    let result = owner_limit("", None, None);
    assert(result == Ok(50));
}

pub fn check_option_limit() {
    let space = [32u8];
    assert(space@ == seq![32u8]);
    let whitespace_owner = option_limit(true, &[], Some(&space), None, None, None);
    assert(whitespace_owner == Ok(50)); // checks report_validation::option_rule as option_limit with check_option_limit in report_query_validation::page_series_owner_and_option_refusals_keep_public_priority
    let result = option_limit(true, &space, None, Some(&space), None, None);
    assert(result == Err(QueryRefusal::Options));
    let result = option_limit(true, &[], None, None, None, None);
    assert(result == Ok(50));
}

pub fn check_filter_identity() {
    proof { literal_space_bytes(); reveal_strlit(" "); }
    let blank = filter_identity(None, None, Some(" "), None);
    assert(blank == Err(QueryRefusal::OwnerOrRuntime)); // checks report_validation::filter_identity_rule as filter_identity with check_filter_identity in report_query_validation::report_filter_normalization_and_precedence
    let short = [115u8, 98, 120, 95, 48];
    let refused = filter_identity(Some(&short), None, Some(" "), None);
    assert(refused == Err(QueryRefusal::Resource));
    let valid = filter_identity(None, None, None, None);
    assert(valid == Ok(()));
}

pub fn check_normalized_search() {
    proof {
        literal_space_bytes();
        reveal_strlit("");
        is_ascii_spec_bytes("");
        assert("".spec_bytes() =~= Seq::<u8>::empty());
    }
    let blank = normalized_search(" ");
    assert(blank == Err(QueryRefusal::Search)); // checks report_validation::normalized_search_rule as normalized_search with check_normalized_search in report_query_validation::report_filter_normalization_and_precedence
    let empty = normalized_search("");
    assert(empty == Ok(()));
}

pub fn check_status_ranks() {
    let ranks = [8u8, 1, 8, 7, 9];
    assert(ranks@ == seq![8u8, 1, 8, 7, 9]);
    let ordered = canonical_status_ranks(&ranks);
    assert(ordered@.contains(1u8) && ordered@.contains(7u8) && ordered@.contains(8u8) && !ordered@.contains(9u8)); // checks report_validation::status_ranks_rule as canonical_status_ranks with check_status_ranks in report_query_validation::report_filter_normalization_and_precedence
    assert forall |i: int, j: int| 0 <= i < j < ordered.len() implies #[trigger] ordered@[i] < #[trigger] ordered@[j] by { }
}

pub fn check_blank_text() {
    let blank = blank_text("");
    proof { reveal_strlit(""); }
    assert(blank);
    let word = blank_text("x");
    proof { reveal_strlit("x"); }
    assert("x"@[0] == 'x');
    assert(!cma_usage::completeness_contract::unicode_whitespace('x'));
    assert(!word); // checks report_validation::blank_rule as blank_text with check_blank_text in report_query_validation::page_series_owner_and_option_refusals_keep_public_priority
}

pub fn check_report_input_priority() {
    let filters = ReportIdentity {
        sandbox: Some("bad"), agent: None, owner: Some(" "), runtime: None,
    };
    let result = prepare_report_input(Some(1), Some(604_801), 604_800, Some(300), &filters);
    assert(result == Err(QueryRefusal::Range)); // checks report_validation::prepare_report_input_rule as prepare_report_input with check_report_input_priority in report_query_validation::report_filter_normalization_and_precedence
}

pub fn check_query_message() {
    let error = QueryRefusal::Step(600).message();
    assert(error matches QueryMessage::Step(seconds) && seconds == 600); // checks report_validation::query_message_rule as query_message with check_query_message in report_query_validation::report_filter_normalization_and_precedence
    let error = QueryRefusal::Forbidden.message();
    assert(error is Forbidden);
}

pub fn check_minimum_resolution_message(minimum: u64) {
    let message = QueryRefusal::Step(minimum).message();
    assert(message matches QueryMessage::Step(seconds) && seconds == minimum);
}

pub fn check_allowed_resolution() {
    let accepted = allowed_resolution(60);
    assert(accepted); // checks report_validation::allowed_resolution_rule as allowed_resolution with check_allowed_resolution in report_query_validation::report_filter_normalization_and_precedence
    let refused = allowed_resolution(59);
    assert(!refused);
}

pub fn check_rank_membership() {
    let ranks = [1u8, 7, 8];
    assert(ranks@ == seq![1u8, 7, 8]);
    let present = contains_rank(&ranks, 7);
    assert(present); // checks report_validation::rank_membership_rule as contains_rank with check_rank_membership in report_query_validation::report_filter_normalization_and_precedence
    let absent = contains_rank(&ranks, 3);
    assert(!absent);
}

pub fn check_chart_bucket_limit() {
    let accepted = fits_chart(0, 120_960, 60, 60);
    assert(accepted);
    let refused = fits_chart(0, 121_020, 60, 60);
    assert(!refused); // checks report_validation::chart_fit_rule as fits_chart with check_chart_bucket_limit in report_query_validation::report_filter_normalization_and_precedence
}

proof fn first_minute_step()
    ensures first_step(0, 60, 60, 0),
        forall |index: int| #[trigger] first_step(0, 60, 60, index) ==> index == 0,
{
    assert(chart_steps()[0] == 60);
    assert(eligible_step(0, 60, 60, 60)) by(compute_only);
    assert(first_step(0, 60, 60, 0));
    assert forall |index: int| #[trigger] first_step(0, 60, 60, index) implies index == 0 by {
        if index > 0 { assert(eligible_step(0, 60, 60, chart_steps()[0])); }
    }
}

pub fn check_first_feasible_resolution() {
    proof { first_minute_step(); }
    let resolved = minimum_resolution(0, 60, 60);
    assert(resolved == Some(0)); // checks report_validation::minimum_resolution_rule as minimum_resolution with check_first_feasible_resolution in report_query_validation::report_filter_normalization_and_precedence
    let no_canonical_step = minimum_resolution(0, 60, 0);
    assert(no_canonical_step.is_none());
}


pub fn check_optional_bytes() {
    proof { reveal_strlit(""); }
    let absent = optional_bytes(None);
    assert(absent.is_none());
    let empty = optional_bytes(Some(""));
    assert(empty matches Some(bytes) && bytes@.len() == 0); // checks report_validation::optional_bytes_rule as optional_bytes with check_optional_bytes in report_query_validation::report_filter_normalization_and_precedence
}

pub fn check_window_and_step() {
    proof { first_minute_step(); }
    let accepted = report_window_and_step(Some(0), Some(60), 60, Some(60));
    assert(accepted == Ok((Range { from: 0, to: 60 }, 60)));
    let refused = report_window_and_step(Some(60), Some(60), 60, Some(1));
    assert(refused == Err(QueryRefusal::Range)); // checks report_validation::report_window_and_step_rule as report_window_and_step with check_window_and_step in report_query_validation::report_filter_normalization_and_precedence
}

pub fn check_report_identity_fields() {
    proof { reveal_strlit(""); }
    let absent = ReportIdentity { sandbox: None, agent: None, owner: None, runtime: None };
    let accepted = validate_report_identity(&absent);
    assert(accepted == Ok(()));
    let invalid = ReportIdentity { sandbox: Some(""), agent: None, owner: Some(""), runtime: None };
    let refused = validate_report_identity(&invalid);
    assert(refused == Err(QueryRefusal::Resource)); // checks report_validation::report_identity_rule as validate_report_identity with check_report_identity_fields in report_query_validation::report_filter_normalization_and_precedence
}

}

use cma_usage::sandbox_metrics::{
    owner_query_limit, prepare_metrics_report, public_query_error, series_query_limit, Filters,
    Metric, MetricsError, OwnerQuery, ReportInput, SeriesQuery,
};

verus! {

pub fn check_metrics_report_fields(input: ReportInput, now: u64) {
    let ghost filters = input.filters;
    let general = prepare_metrics_report(input, now);
    let refused = prepare_metrics_report(ReportInput {
        from: Some(15), to: Some(20), step_seconds: Some(60),
        filters: Filters { owner: None, statuses: Vec::new(), runtime_version: None,
            sandbox_id: None, agent_id: None, search: String::new() },
    }, 19);
    assert((general matches Ok(query) ==> query.filters == filters) && refused == Err(QueryRefusal::Range)); // checks sandbox_metrics::query::metrics_report_rule as metrics_report_wiring with check_metrics_report_fields in report_query_validation::report_filter_normalization_and_precedence
}

pub fn check_metrics_series_fields() {
    let refused = series_query_limit(&SeriesQuery {
        metric: Metric::Disk, group_by: GroupBy::Owner, series_id: None, top: Some(21),
    }, false);
    let accepted = series_query_limit(&SeriesQuery {
        metric: Metric::Memory, group_by: GroupBy::Sandbox, series_id: None, top: Some(16),
    }, false);
    assert(refused == Err(QueryRefusal::Forbidden) && accepted == Ok(16)); // checks sandbox_metrics::query::metrics_series_rule as metrics_series_wiring with check_metrics_series_fields in report_query_validation::page_series_owner_and_option_refusals_keep_public_priority
}

pub fn check_metrics_owner_fields() {
    let defaults = owner_query_limit(&OwnerQuery { search: String::new(), limit: None, cursor: None });
    let refused = owner_query_limit(&OwnerQuery { search: String::new(), limit: Some(0), cursor: None });
    let accepted = owner_query_limit(&OwnerQuery { search: String::new(), limit: Some(127), cursor: None });
    assert(defaults == Ok(50) && refused == Err(QueryRefusal::Page) && accepted == Ok(127)); // checks sandbox_metrics::query::metrics_owner_rule as metrics_owner_wiring with check_metrics_owner_fields in report_query_validation::page_series_owner_and_option_refusals_keep_public_priority
}

pub fn check_public_query_error() {
    let denied = public_query_error(QueryMessage::Forbidden, |_| String::new(), |_| String::new());
    let stepped = public_query_error(QueryMessage::Step(600), |_| String::new(), |_| String::new());
    let invalid = public_query_error(QueryMessage::Invalid("fixture"), |_| String::new(), |_| String::new());
    assert(denied is Forbidden && stepped is Invalid && invalid is Invalid); // checks sandbox_metrics::query::public_query_error_rule as metrics_query_error with check_public_query_error in report_query_validation::page_series_owner_and_option_refusals_keep_public_priority
}

} // verus!
