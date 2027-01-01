verus! {

pub open spec fn head_integer_fields_rule(fields: [&str; 11]) -> bool {
    fields@[0]@ == "format_version"@
        && fields@[1]@ == "revision"@
        && fields@[2]@ == "active_ordinal"@
        && fields@[3]@ == "active_start_seq"@
        && fields@[4]@ == "last_seq"@
        && fields@[5]@ == "active_count"@
        && fields@[6]@ == "active_bytes"@
        && fields@[7]@ == "lifetime_count"@
        && fields@[8]@ == "lifetime_bytes"@
        && fields@[9]@ == "projection_format"@
        && fields@[10]@ == "projection_through"@
}

pub open spec fn seal_integer_fields_rule(fields: [&str; 8]) -> bool {
    fields@[0]@ == "format_version"@
        && fields@[1]@ == "ordinal"@
        && fields@[2]@ == "start_seq"@
        && fields@[3]@ == "end_seq"@
        && fields@[4]@ == "entry_count"@
        && fields@[5]@ == "encoded_bytes"@
        && fields@[6]@ == "prefix_count"@
        && fields@[7]@ == "prefix_bytes"@
}

pub open spec fn exact_integer_fields_rule(values: &[Option<i64>], valid: bool) -> bool {
    valid == (forall |index: int| 0 <= index < values.len() ==> (#[trigger] values@[index]) is Some)
}

pub open spec fn seal_encoded_size_rule(bytes: usize, fits: bool) -> bool {
    fits == (bytes < 1_048_576)
}

// Only a seal that was found is compared. The comparison then has one answer.
#[verifier::prophetic]
pub open spec fn seal_comparison_answers_once<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observed: Option<&'a T>, expected: &'a T, equal: F,
) -> bool {
    match observed {
        None => true,
        Some(actual) => forall |one: bool, other: bool|
            #[trigger] equal.ensures((actual, expected), one) && #[trigger] equal.ensures((actual, expected), other) ==> one == other,
    }
}

#[verifier::prophetic]
pub open spec fn seal_predecessor_matches_rule<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    observed: Option<&'a T>, expected: &'a T, equal: F, matches: bool,
) -> bool {
    match observed {
        None => !matches,
        Some(actual) => equal.ensures((actual, expected), matches),
    }
}

pub open spec fn stored_segment_end_rule(
    agent: &str, incarnation: &str, ordinal: i64, sequence: i64, bytes: i64, end: SegmentEnd,
) -> bool {
    (end.agent@, end.incarnation@, end.ordinal, end.last_sequence, end.prefix_bytes)
        == (agent@, incarnation@, ordinal, sequence, bytes)
}

pub open spec fn stored_agent_version_rule(stored: AgentVersion, version: Option<i64>) -> bool {
    (version is None) == (stored is Other)
        && (stored matches AgentVersion::Int32(raw) ==> version == Some(raw as i64))
        && (stored matches AgentVersion::Int64(raw) ==> version == Some(raw))
}

pub open spec fn generic_binary_parts_rule<T>(bytes: T, parts: (u8, T)) -> bool {
    parts == (0u8, bytes)
}

pub open spec fn framed_digest_bytes_rule(bytes: &[u8], framed: (u64, &[u8])) -> bool {
    framed.0 as int == bytes.len() && framed.1@ == bytes@
}

pub open spec fn leaf_digest_input_rule(
    agent: &str, incarnation: &str, seq: i64, raw: &[u8], plan: (&str, [DigestPart; 4]),
) -> bool {
    &&& plan.0@ == "cma.agent-log.leaf.sha256_raw_bson_v1\0"@
    &&& plan.1@[0] == DigestPart::Text(agent)
    &&& plan.1@[1] == DigestPart::Text(incarnation)
    &&& plan.1@[2] == DigestPart::Signed(seq)
    &&& plan.1@[3] == DigestPart::Bytes(raw)
}

pub open spec fn incarnation_digest_input_rule(
    id: &str, creation_key: &str, created_at: &str, plan: (&str, [DigestPart; 3]),
) -> bool {
    &&& plan.0@ == "cma.agent-log.incarnation.v1\0"@
    &&& plan.1@[0] == DigestPart::Text(id)
    &&& plan.1@[1] == DigestPart::Text(creation_key)
    &&& plan.1@[2] == DigestPart::Text(created_at)
}

pub open spec fn seal_digest_input_rule(input: SealDigestInput, plan: (&str, [DigestPart; 17])) -> bool {
    &&& plan.0@ == "cma.agent-log.seal.sha256_raw_bson_v1\0"@
    &&& plan.1@[0] == DigestPart::Text(input.id)
    &&& plan.1@[1] == DigestPart::Text(input.agent)
    &&& plan.1@[2] == DigestPart::Text(input.incarnation)
    &&& plan.1@[3] == DigestPart::Signed(input.format)
    &&& plan.1@[4] == DigestPart::Signed(input.ordinal)
    &&& plan.1@[5] == DigestPart::Signed(input.first)
    &&& plan.1@[6] == DigestPart::Signed(input.last)
    &&& plan.1@[7] == DigestPart::Signed(input.entries)
    &&& plan.1@[8] == DigestPart::Signed(input.bytes)
    &&& plan.1@[9] == DigestPart::Signed(input.prefix_count)
    &&& plan.1@[10] == DigestPart::Signed(input.prefix_bytes)
    &&& match input.previous {
        Some(previous) => plan.1@[11] == DigestPart::Bytes(previous),
        None => plan.1@[11] matches DigestPart::Bytes(bytes) && bytes.len() == 0,
    }
    &&& plan.1@[12] == DigestPart::Bytes(input.leaves)
    &&& plan.1@[13] == DigestPart::Text(input.digest_version)
    &&& plan.1@[14] == DigestPart::Text(input.operation)
    &&& plan.1@[15] == DigestPart::Text(input.source_format)
    &&& plan.1@[16] == DigestPart::Text(input.storage_kind)
}

}
