use crate::agent_capacity_recovery::carrier_key::recovery_carrier_key_rule;
use crate::agent_log_segments::writer_projection::rows::key_before;

verus! {

pub open spec fn recovery_stored(value: Option<&str>, expected: Seq<char>) -> bool {
    value matches Some(text) && text@ == expected
}

pub open spec fn recovery_stream_fields_rule(stream: Stream, result: (&str, &str, &str)) -> bool {
    match stream {
        Stream::Admitted => result.0@ == "admitted"@ && result.1@ == "work.ready_at"@
            && result.2@ == "agent_capacity_recovery_due"@,
        Stream::ExpiredLease => result.0@ == "attaching"@ && result.1@ == "work.lease.expires_at"@
            && result.2@ == "agent_capacity_recovery_expired"@,
    }
}

pub open spec fn recovery_seek_rule(now_seconds: Option<u64>, stream: Stream, after: Option<SeekPoint>, result: bool) -> bool {
    result <==> now_seconds is Some && (after matches Some(point) ==> {
        &&& point.stream == stream && point.at_seconds is Some
        &&& recovery_carrier_key_rule(point.key@, true)
    })
}

pub open spec fn recovery_candidate_identity_rule(request: &CandidateRequest, row: &CandidateRow, result: bool) -> bool {
    result <==> {
        &&& row.format == Some(2i64) && recovery_stored(row.key, request.key@)
        &&& recovery_stored(row.agent, request.agent@) && (row.revision matches Some(revision) && revision >= 1)
    }
}

pub open spec fn recovery_candidate_due_rule(
    request: &CandidateRequest, row: &CandidateRow, phase: &str, at: &[u8], at_seconds: Option<u64>, now: &[u8],
    result: bool,
) -> bool {
    result <==> {
        &&& recovery_candidate_identity_rule(request, row, true)
        &&& recovery_stored(row.phase, phase@) && at_seconds is Some
        &&& !key_before(now@, at@)
    }
}

pub open spec fn recovery_position_rule(previous: Option<(&[u8], &[u8])>, at: &[u8], key: &[u8], result: bool) -> bool {
    result <==> (previous matches Some((prior_at, prior_key)) ==>
        key_before(prior_at@, at@) || (prior_at@ == at@ && key_before(prior_key@, key@)))
}

pub open spec fn recovery_page_room_rule(found: usize, result: bool) -> bool {
    result <==> found < 32
}

pub open spec fn recovery_agent_lookup_rule(agent: Seq<u8>, result: bool) -> bool {
    result <==> 1 <= agent.len() <= 512
}

pub open spec fn recovery_agent_bytes_rule(total: usize, size: usize, result: Option<usize>) -> bool {
    match result {
        Some(bytes) => bytes == total + size && bytes <= 128 * 1024,
        None => total + size > 128 * 1024,
    }
}

pub open spec fn recovery_agent_candidate_rule(agent: &str, request: &CandidateRequest, row: &CandidateRow, result: bool) -> bool {
    result <==> {
        &&& request.agent@ == agent@ && recovery_candidate_identity_rule(request, row, true)
        &&& {
            ||| recovery_stored(row.phase, "admitted"@)
            ||| recovery_stored(row.phase, "attaching"@)
            ||| recovery_stored(row.phase, "completed"@)
            ||| recovery_stored(row.phase, "superseded"@)
        }
    }
}

pub open spec fn recovery_agent_order_rule(
    agent: &str, request: &CandidateRequest, row: &CandidateRow, previous: Option<&[u8]>, key: &[u8], result: bool,
) -> bool {
    result <==> {
        &&& recovery_agent_candidate_rule(agent, request, row, true)
        &&& crate::agent_capacity_recovery::lineage_cursor::recovery_lineage_cursor_rule(previous, key, true)
    }
}

pub open spec fn recovery_query_phase_rule(stream: Stream, phase: Phase) -> bool {
    phase == match stream {
        Stream::Admitted => Phase::AdmittedQuery,
        Stream::ExpiredLease => Phase::ExpiredQuery,
    }
}

}
