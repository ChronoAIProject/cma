use cma_types::activity::checked::TimeError as TimeRefusal;
use cma_types::paging::PageError as PageRefusal;

verus! {
pub fn check_paging_refusal_message() {
    let limit = paging::paging_refusal_text(PageRefusal::Limit);
    assert(limit@ == "page limit must be between 1 and 200"@); // checks paging_refusal_message with check_paging_refusal_message in checks::refusal_messages::paging_refusal_messages_cross_both_public_paths
    let cursor = paging::paging_refusal_text(PageRefusal::Cursor);
    assert(cursor@ == "page cursor must not be empty"@);
}

pub proof fn paging_refusal_literals() {
    assert(MAX_PAGE_SIZE == 200);
    assert(paging::paging_refusal_message(PageRefusal::Limit, "page limit must be between 1 and 200"));
    assert(!paging::paging_refusal_message(PageRefusal::Limit, "page cursor must not be empty"));
    assert(paging::paging_refusal_message(PageRefusal::Cursor, "page cursor must not be empty"));
    assert(!paging::paging_refusal_message(PageRefusal::Cursor, "page limit must be between 1 and 200"));
}

pub fn check_activity_time_refusal_message() {
    let format = activity::checked::activity_time_refusal_text(TimeRefusal::Format);
    assert(format@ == "activity time must be RFC 3339"@); // checks activity_time_refusal_message with check_activity_time_refusal_message in checks::refusal_messages::activity_time_refusal_messages_cross_both_public_paths
    let order = activity::checked::activity_time_refusal_text(TimeRefusal::Order);
    assert(order@ == "activity start must precede its end"@);
}

pub proof fn activity_time_refusal_literals() {
    assert(activity::activity_time_refusal_message(TimeRefusal::Format, "activity time must be RFC 3339"));
    assert(!activity::activity_time_refusal_message(TimeRefusal::Format, "activity start must precede its end"));
    assert(activity::activity_time_refusal_message(TimeRefusal::Order, "activity start must precede its end"));
    assert(!activity::activity_time_refusal_message(TimeRefusal::Order, "activity time must be RFC 3339"));
}
pub fn check_activity_query_refusal_message() {
    let actor = activity::checked::query_refusal_text(QueryError::Actor);
    let limit = activity::checked::query_refusal_text(QueryError::Limit);
    let cursor = activity::checked::query_refusal_text(QueryError::Cursor);
    let format = activity::checked::query_refusal_text(QueryError::Time(TimeRefusal::Format));
    let order = activity::checked::query_refusal_text(QueryError::Time(TimeRefusal::Order));
    assert(actor@ == "request history requires one exact actor"@); // checks activity_query_refusal_message with check_activity_query_refusal_message in checks::activity::actor_limit_cursor_time_precedence
    assert(limit@ == "activity limit must be between 1 and 200"@);
    assert(cursor@ == "activity cursor is invalid"@);
    assert(format@ == "activity time must be RFC 3339"@);
    assert(order@ == "activity start must precede its end"@);
}
}
