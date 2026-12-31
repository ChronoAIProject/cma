verus! {

pub open spec fn publication_record_version_rule(version: i64, agent_present: bool, result: bool) -> bool {
    result <==> version as int == if agent_present { 2int } else { 1int }
}

pub open spec fn publication_wire_version_rule(version: Option<i64>, field_present: bool, result: bool) -> bool {
    !result <==> version == Some(1i64) && field_present
}

pub open spec fn publication_build_binding_rule(
    current: (&str, &str), next: (&str, &str, u64), head: (&str, &str, i64), result: bool,
) -> bool {
    result <==> (current.0@ == head.0@ && next.0@ == head.0@
        && current.1@ == head.1@ && next.1@ == head.1@ && head.2 as int == next.2 as int)
}

pub open spec fn publication_build_positions_rule(
    revision: u64, sequence: u64, result_revision: u64, result: Option<BuildPositions>,
) -> bool {
    let representable = revision <= i64::MAX as u64 && sequence < i64::MAX as u64
        && result_revision <= i64::MAX as u64;
    match result {
        None => !representable,
        Some(row) => {
            &&& representable
            &&& row.expected_revision as int == revision as int
            &&& row.expected_sequence as int == sequence as int
            &&& row.first_sequence as int - sequence as int == 1
            &&& row.result_revision as int == result_revision as int
        },
    }
}

pub open spec fn publication_record_coordinates_rule(record: Coordinates, maximum: i64, result: bool) -> bool {
    result <==> (0 <= record.expected_revision <= record.result_revision
        && 0 <= record.expected_sequence <= record.last <= maximum
        && record.first as int - record.expected_sequence as int == 1
        && record.last as int - record.expected_sequence as int <= 64
        && 0 < record.head_revision && 0 <= record.active_ordinal
        && (record.predecessor_present <==> 0 < record.active_ordinal))
}

pub open spec fn publication_record_byte_width_rule(
    agent: Seq<u8>, key: Seq<u8>, appended_at: Seq<u8>, result: bool,
) -> bool {
    result <==> (0 < agent.len() <= 512 && 0 < key.len() <= 512 && appended_at.len() <= 64)
}

pub open spec fn publication_record_fingerprint_rule(left: Seq<u8>, right: Seq<u8>, result: bool) -> bool {
    result <==> left =~= right
}

pub open spec fn publication_record_request_rule(stored: Request<'_>, request: Request<'_>, result: bool) -> bool {
    result <==> (stored.agent@ == request.agent@ && stored.incarnation@ == request.incarnation@
        && stored.key@ == request.key@ && stored.fingerprint@ =~= request.fingerprint@
        && stored.appended_at@ == request.appended_at@)
}

pub open spec fn publication_digest_domain_rule(domain: DigestDomain, result: Seq<u8>) -> bool {
    match domain {
        DigestDomain::Result => result == b"cma.agent-log.publication-result.v1\0"@,
        DigestDomain::Request => result == b"cma.agent-log.publication-request.v1\0"@,
        DigestDomain::Agent => result == b"cma.agent-log.current-agent.v1\0"@,
    }
}

}
