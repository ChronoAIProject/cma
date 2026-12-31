verus! {
pub open spec fn activity_id_text_result(suffix: &str, output: Seq<char>) -> bool {
    output == "act_"@ + suffix@
}

pub open spec fn exact_activity_actor(actor: Option<SubjectId>) -> bool {
    match actor {
        Some(id) => {
            let text = id.0@;
            &&& 1 <= vstd::utf8::encode_utf8(text).len() <= 256
            &&& crate::text::no_edge_whitespace(text)
            &&& !crate::text::has_control(text)
        },
        None => false,
    }
}

pub open spec fn activity_query_validation(
    query: &ActivityQuery, times: Result<(), filters::TimeError>, result: Result<(), crate::CoreError>,
) -> bool {
    let error = if query.requests_only && !exact_activity_actor(query.actor) {
        Some(filters::QueryError::Actor)
    } else if !(1 <= query.limit <= 200) {
        Some(filters::QueryError::Limit)
    } else if query.cursor.is_some() && !filters::valid_cursor(
        vstd::utf8::encode_utf8((query.cursor->Some_0)@), true,
    ) {
        Some(filters::QueryError::Cursor)
    } else {
        match times { Ok(()) => None, Err(e) => Some(filters::QueryError::Time(e)) }
    };
    match (error, result) {
        (None, Ok(())) => true,
        (Some(e), Err(crate::CoreError::InvalidRequest(message))) =>
            activity_query_refusal_chars(e, message@),
        _ => false,
    }
}

pub open spec fn activity_time_error(error: filters::TimeError, result: crate::CoreError) -> bool {
    match result {
        crate::CoreError::InvalidRequest(message) => activity_time_refusal_chars(error, message@),
        _ => false,
    }
}

// ActivityResult uses the same snake_case labels as its stored variants.
pub open spec fn result_label(kind: ActivityResult, label: &str) -> bool {
    &&& (kind is Succeeded) == (label@ == "succeeded"@)
    &&& (kind is Refused) == (label@ == "refused"@)
    &&& (kind is Failed) == (label@ == "failed"@)
}

// ActivityChannel uses the same snake_case labels as its stored variants.
pub open spec fn channel_label(kind: ActivityChannel, label: &str) -> bool {
    &&& (kind is Web) == (label@ == "web"@)
    &&& (kind is Api) == (label@ == "api"@)
    &&& (kind is Cli) == (label@ == "cli"@)
    &&& (kind is Sdk) == (label@ == "sdk"@)
    &&& (kind is Service) == (label@ == "service"@)
    &&& (kind is Unknown) == (label@ == "unknown"@)
}

// An unfiltered query starts with 50 records, no continuation and no exclusions.
pub open spec fn unfiltered(q: ActivityQuery) -> bool {
    &&& q.limit == 50 && q.cursor.is_none()
    &&& !q.requests_only && !q.exclude_successful_reads
    &&& q.actor.is_none() && q.action.is_none() && q.result.is_none() && q.channel.is_none()
    &&& q.recorded_from.is_none() && q.recorded_before.is_none()
}

pub open spec fn activity_time_refusal_chars(error: filters::TimeError, message: Seq<char>) -> bool {
    match error {
        filters::TimeError::Format => message == "activity time must be RFC 3339"@,
        filters::TimeError::Order => message == "activity start must precede its end"@,
    }
}
pub open spec fn activity_query_refusal_chars(error: filters::QueryError, label: Seq<char>) -> bool {
    &&& (error is Actor) == (label == "request history requires one exact actor"@)
    &&& (error is Limit) == (label == "activity limit must be between 1 and 200"@)
    &&& (error is Cursor) == (label == "activity cursor is invalid"@)
    &&& match error {
        filters::QueryError::Time(time) => activity_time_refusal_chars(time, label),
        _ => true,
    }
}
pub open spec fn activity_time_refusal_message(error: filters::TimeError, message: &str) -> bool {
    activity_time_refusal_chars(error, message@)
}
pub open spec fn activity_query_refusal_message(error: filters::QueryError, label: &str) -> bool {
    activity_query_refusal_chars(error, label@)
}


}

pub mod checked {
    pub use super::filters::*;
    pub use super::query_validation::validate_with_bounds;
    pub use super::time_refusal::{activity_time_refusal_text, query_refusal_text, time_error};
}
