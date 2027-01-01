use cma_core_store::agent_capacity_recovery::carrier_key::recovery_carrier_key_rule;
use cma_core_store::agent_capacity_recovery::discovery::rules::*;
use cma_core_store::agent_capacity_recovery::observations::rules::Phase;
use cma_core_store::agent_log_segments::writer_projection::rows::key_before;
use vstd::prelude::*;

verus! {

fn each_stream_reads_its_own_index() {
    let admitted = stream_fields(Stream::Admitted);
    let expired = stream_fields(Stream::ExpiredLease);
    assert(admitted.0@ == "admitted"@ && admitted.1@ == "work.ready_at"@ && admitted.2@ == "agent_capacity_recovery_due"@ && expired.0@ == "attaching"@ && expired.1@ == "work.lease.expires_at"@ && expired.2@ == "agent_capacity_recovery_expired"@); // checks recovery_stream_fields_rule with recovery_discovery_client::each_stream_reads_its_own_index in recovery_discovery::a_page_continues_only_its_own_stream
}

fn a_cursor_stays_in_its_stream(key: &[u8], damaged: &[u8])
    requires recovery_carrier_key_rule(key@, true), !recovery_carrier_key_rule(damaged@, true),
{
    let point = SeekPoint { stream: Stream::Admitted, at_seconds: Some(9), key };
    let first = seek_accepted(Some(9), Stream::Admitted, None);
    let next = seek_accepted(Some(9), Stream::Admitted, Some(point));
    let other = seek_accepted(Some(9), Stream::ExpiredLease, Some(point));
    let undated = seek_accepted(None, Stream::Admitted, None);
    let unread = seek_accepted(Some(9), Stream::Admitted, Some(SeekPoint { at_seconds: None, ..point }));
    let broken = seek_accepted(Some(9), Stream::Admitted, Some(SeekPoint { key: damaged, ..point }));
    assert(first && next && !other && !undated && !unread && !broken); // checks recovery_seek_rule with recovery_discovery_client::a_cursor_stays_in_its_stream in recovery_discovery::a_page_continues_only_its_own_stream
}

fn stored<'a>() -> (result: (CandidateRequest<'a>, CandidateRow<'a>))
    ensures
        result.0.key == "key-a" && result.0.agent == "agent-a",
        result.1.format == Some(2i64) && result.1.key == Some("key-a") && result.1.agent == Some("agent-a"),
        result.1.phase == Some("admitted") && result.1.revision == Some(1i64),
{
    (CandidateRequest { key: "key-a", agent: "agent-a" }, CandidateRow {
        format: Some(2), key: Some("key-a"), agent: Some("agent-a"), phase: Some("admitted"), revision: Some(1) })
}

fn a_row_names_its_own_request() {
    let (request, row) = stored();
    let exact = candidate_identity(&request, &row);
    let format = candidate_identity(&request, &CandidateRow { format: Some(1), ..row });
    let revision = candidate_identity(&request, &CandidateRow { revision: Some(0), ..row });
    let key = candidate_identity(&request, &CandidateRow { key: None, ..row });
    let agent = candidate_identity(&request, &CandidateRow { agent: Some("agent-ab"), ..row });
    proof { reveal_strlit("agent-a"); reveal_strlit("agent-ab"); assert("agent-a"@.len() != "agent-ab"@.len()); }
    assert(exact && !format && !revision && !key && !agent); // checks recovery_candidate_identity_rule with recovery_discovery_client::a_row_names_its_own_request in recovery_discovery::a_candidate_names_its_own_request
}

fn a_later_row_is_not_due(at: &[u8], later: &[u8])
    requires key_before(at@, later@), !key_before(later@, at@), !key_before(at@, at@),
{
    let (request, row) = stored();
    let due = candidate_due(&request, &row, "admitted", at, Some(9), later);
    let now = candidate_due(&request, &row, "admitted", at, Some(9), at);
    let early = candidate_due(&request, &row, "admitted", later, Some(9), at);
    let unread = candidate_due(&request, &row, "admitted", at, None, later);
    let phase = candidate_due(&request, &row, "attaching", at, Some(9), later);
    proof { reveal_strlit("admitted"); reveal_strlit("attaching"); assert("admitted"@.len() != "attaching"@.len()); }
    assert(due && now && !early && !unread && !phase); // checks recovery_candidate_due_rule with recovery_discovery_client::a_later_row_is_not_due in recovery_discovery::a_candidate_names_its_own_request
}

fn an_equal_time_needs_a_greater_key(earlier: &[u8], at: &[u8], small: &[u8], large: &[u8])
    requires
        key_before(earlier@, at@), !key_before(at@, earlier@), !key_before(at@, at@), earlier@ != at@,
        key_before(small@, large@), !key_before(large@, small@), !key_before(small@, small@),
{
    let first = position_advances(None, at, small);
    let time = position_advances(Some((earlier, large)), at, small);
    let key = position_advances(Some((at, small)), at, large);
    let repeated = position_advances(Some((at, small)), at, small);
    let backward = position_advances(Some((at, small)), earlier, large);
    assert(first && time && key && !repeated && !backward); // checks recovery_position_rule with recovery_discovery_client::an_equal_time_needs_a_greater_key in recovery_discovery::positions_never_repeat_or_go_back
}

fn a_page_has_thirty_two_places() {
    let last = page_has_room(31);
    let full = page_has_room(32);
    assert(last && !full); // checks recovery_page_room_rule with recovery_discovery_client::a_page_has_thirty_two_places in recovery_discovery::one_agent_lookup_stays_bounded
}

fn an_agent_identity_is_bounded(longest: &[u8], longer: &[u8])
    requires longest@.len() == 512, longer@.len() == 513,
{
    let accepted = agent_lookup_accepted(longest);
    let refused = agent_lookup_accepted(longer);
    let empty = agent_lookup_accepted(&[]);
    assert(accepted && !refused && !empty); // checks recovery_agent_lookup_rule with recovery_discovery_client::an_agent_identity_is_bounded in recovery_discovery::one_agent_lookup_stays_bounded
}

fn an_agent_page_is_bounded_in_bytes() {
    let full = agent_page_bytes(131_071, 1);
    let over = agent_page_bytes(131_072, 1);
    let wide = agent_page_bytes(usize::MAX, 1);
    assert(full == Some(131_072usize) && over is None && wide is None); // checks recovery_agent_bytes_rule with recovery_discovery_client::an_agent_page_is_bounded_in_bytes in recovery_discovery::one_agent_lookup_stays_bounded
}

fn a_lookup_returns_only_its_agent() {
    let (request, row) = stored();
    let exact = agent_candidate("agent-a", &request, &row);
    let superseded = agent_candidate("agent-a", &request, &CandidateRow { phase: Some("superseded"), ..row });
    let foreign = agent_candidate("agent-ab", &request, &row);
    let phase = agent_candidate("agent-a", &request, &CandidateRow { phase: Some("new"), ..row });
    let format = agent_candidate("agent-a", &request, &CandidateRow { format: None, ..row });
    proof {
        reveal_strlit("agent-a"); reveal_strlit("agent-ab"); assert("agent-a"@.len() != "agent-ab"@.len());
        reveal_strlit("new"); reveal_strlit("admitted"); reveal_strlit("attaching"); reveal_strlit("completed");
        reveal_strlit("superseded");
        assert("new"@.len() == 3 && "admitted"@.len() == 8 && "attaching"@.len() == 9 && "completed"@.len() == 9
            && "superseded"@.len() == 10);
    }
    assert(exact && superseded && !foreign && !phase && !format); // checks recovery_agent_candidate_rule with recovery_discovery_client::a_lookup_returns_only_its_agent in recovery_discovery::a_candidate_names_its_own_request
}

fn each_stream_is_measured_under_its_own_phase() {
    let admitted = query_phase(Stream::Admitted);
    let expired = query_phase(Stream::ExpiredLease);
    assert(admitted == Phase::AdmittedQuery && expired == Phase::ExpiredQuery); // checks recovery_query_phase_rule with recovery_discovery_client::each_stream_is_measured_under_its_own_phase in recovery_discovery::each_query_is_measured_under_its_own_phase
}

fn a_page_goes_on_only_with_the_next_request_of_its_agent(earlier: &[u8], later: &[u8])
    requires earlier@ == seq![97u8], later@ == seq![98u8],
{
    let (request, row) = stored();
    let first = agent_candidate_follows("agent-a", &request, &row, None, earlier);
    let next = agent_candidate_follows("agent-a", &request, &row, Some(earlier), later);
    let back = agent_candidate_follows("agent-a", &request, &row, Some(later), earlier);
    let foreign = agent_candidate_follows("agent-ab", &request, &row, Some(earlier), later);
    proof {
        reveal_strlit("agent-a"); reveal_strlit("agent-ab"); assert("agent-a"@.len() != "agent-ab"@.len());
        assert(earlier@[0] < later@[0]);
    }
    assert(first && next && !back && !foreign); // checks recovery_agent_order_rule with recovery_discovery_client::a_page_goes_on_only_with_the_next_request_of_its_agent in recovery_discovery::a_page_goes_on_only_with_the_next_request_of_its_agent
}

}
