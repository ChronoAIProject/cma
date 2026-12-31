use crate::report_validation::{
    blank_rule, control_free, opaque_id_rule, page_rule, prepare_report_input_rule, ReportIdentity,
};
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn query_text_preserved(source: Option<String>, actual: Option<&str>) -> bool {
    match source {
        None => actual is None,
        Some(text) => actual matches Some(value) && value@ == text@,
    }
}

pub open spec fn authorized_owner_page_rule(
    admin: bool, query: &OwnerQuery, result: core::result::Result<u16, QueryRefusal>,
) -> bool {
    &&& (result == Err(QueryRefusal::Forbidden)) <==> !admin
    &&& (admin ==> metrics_owner_rule(query, result))
}

pub open spec fn report_identity_preserved(source: &Filters, actual: ReportIdentity<'_>) -> bool {
    &&& query_text_preserved(source.sandbox_id, actual.sandbox)
    &&& query_text_preserved(source.agent_id, actual.agent)
    &&& query_text_preserved(source.owner, actual.owner)
    &&& query_text_preserved(source.runtime_version, actual.runtime)
}

pub open spec fn metrics_report_rule(
    input: ReportInput,
    now: u64,
    result: core::result::Result<ReportQuery, QueryRefusal>,
) -> bool {
    let window = match result {
        Ok(query) => Ok((Range { from: query.from, to: query.to }, query.step_seconds)),
        Err(refusal) => Err(refusal),
    };
    &&& (result matches Ok(query) ==> query.filters == input.filters)
    &&& exists |identity: ReportIdentity<'_>| #[trigger] report_identity_preserved(&input.filters, identity)
        && prepare_report_input_rule(input.from, input.to, now, input.step_seconds, &identity, window)
}

pub open spec fn metrics_series_rule(
    query: &SeriesQuery,
    admin: bool,
    result: core::result::Result<usize, QueryRefusal>,
) -> bool {
    let limit = query.top.unwrap_or(10);
    let valid_id = match query.series_id {
        None => true,
        Some(id) => {
            let bytes = encode_utf8(id@);
            !blank_rule(id@) && bytes.len() <= 256 && control_free(bytes)
                && query.group_by != GroupBy::Total
                && (query.group_by == GroupBy::Sandbox
                    ==> opaque_id_rule(bytes, seq![115u8, 98, 120, 95], true))
        },
    };
    result == if query.group_by == GroupBy::Owner && !admin {
        Err(QueryRefusal::Forbidden)
    } else if 1 <= limit <= 20 && valid_id {
        Ok(limit as usize)
    } else {
        Err(QueryRefusal::Series)
    }
}

pub open spec fn metrics_owner_rule(
    query: &OwnerQuery,
    result: core::result::Result<u16, QueryRefusal>,
) -> bool {
    let text = encode_utf8(query.search@);
    let cursor_len = match query.cursor {
        Some(cursor) => Some(encode_utf8(cursor@).len() as usize),
        None => None,
    };
    if text.len() == 0 || (!blank_rule(query.search@) && text.len() <= 128 && control_free(text)) {
        page_rule(query.limit, cursor_len, false, true, result)
    } else {
        result == Err(QueryRefusal::OwnerSearch)
    }
}

#[verifier::prophetic]
pub open spec fn query_renderers_ready<L: FnOnce(&'static str) -> String, S: FnOnce(u64) -> String>(
    message: QueryMessage, literal: L, step: S,
) -> bool {
    match message {
        QueryMessage::Invalid(text) => literal.requires((text,)),
        QueryMessage::Step(minimum) => step.requires((minimum,)),
        QueryMessage::Forbidden => true,
    }
}

#[verifier::prophetic]
pub open spec fn public_query_error_rule<L: FnOnce(&'static str) -> String, S: FnOnce(u64) -> String>(
    message: QueryMessage, literal: L, step: S, result: MetricsError,
) -> bool {
    match message {
        QueryMessage::Invalid(text) => result matches MetricsError::Invalid(rendered)
            && literal.ensures((text,), rendered),
        QueryMessage::Step(minimum) => result matches MetricsError::Invalid(rendered)
            && step.ensures((minimum,), rendered),
        QueryMessage::Forbidden => result is Forbidden,
    }
}

} // verus!
