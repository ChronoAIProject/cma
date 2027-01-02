verus! {

pub open spec fn nyxid_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(value) => Some(value@),
        None => None,
    }
}

pub open spec fn nyxid_completeness_status_rule(status: Option<&str>, allowed: bool) -> bool {
    let status = nyxid_text(status);
    allowed <==> (status == Some("pending"@) || status == Some("validated"@)
        || status == Some("superseded"@) || status == Some("rejected"@))
}

pub open spec fn nyxid_response_start_rule(status: u16, get: bool, action: NyxIdResponseStart) -> bool {
    match action {
        NyxIdResponseStart::Absent => get && status == 404,
        NyxIdResponseStart::Unauthorized => status == 401,
        NyxIdResponseStart::Forbidden => status == 403,
        NyxIdResponseStart::RateLimited => status == 429,
        NyxIdResponseStart::Unavailable => status >= 500,
        NyxIdResponseStart::ReadConflictBody => status == 409,
        NyxIdResponseStart::ReadBody => (status != 404 || !get)
            && status != 401 && status != 403 && status != 409 && status != 429 && status < 500,
    }
}

pub open spec fn nyxid_response_body_rule(
    status: u16, get: bool, path: Seq<&str>, code: Option<&str>, action: NyxIdResponseBody,
) -> bool {
    let code = nyxid_text(code);
    let cursor_conflict = get && path.len() > 0 && path[0]@ == "usage-cursors"@
        && code == Some("conflict"@);
    let prerequisite = code == Some("stream_not_open"@) || code == Some("predecessor_missing"@)
        || code == Some("statement_predecessor_missing"@);
    match action {
        NyxIdResponseBody::Accepted => (status == 200 || status == 201) && (!get || status == 200),
        NyxIdResponseBody::CursorChanged => status == 409 && cursor_conflict,
        NyxIdResponseBody::Prerequisite => status == 409 && !cursor_conflict && prerequisite,
        NyxIdResponseBody::Conflict => status == 409 && !cursor_conflict && !prerequisite,
        NyxIdResponseBody::Invalid => status != 409 && status != 200 && (get || status != 201),
    }
}

pub open spec fn nyxid_request_body_rule(length: usize, allowed: bool) -> bool {
    allowed <==> 1 <= length <= 524288
}

pub open spec fn nyxid_response_chunk_rule(length: usize, chunk: usize, allowed: bool) -> bool {
    allowed <==> length as int + chunk as int <= 524288
}

pub open spec fn nyxid_retry_after_rule(delta: Option<u64>, date: Option<u64>, seconds: u64) -> bool {
    let raw = if let Some(delta) = delta { delta } else if let Some(date) = date { date } else { 30 };
    1 <= seconds <= 3600 && (raw < 1 ==> seconds == 1) && (raw > 3600 ==> seconds == 3600)
        && (1 <= raw <= 3600 ==> seconds == raw)
}

}
