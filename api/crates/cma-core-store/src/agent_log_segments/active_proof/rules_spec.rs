use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn certificate_header_matches(
    certificate_agent: &str,
    head_agent: &str,
    format_version: i64,
    generic_binary: bool,
    leaf_bytes: usize,
    active_count: i64,
    agent_revision: i64,
    valid: bool,
) -> bool {
    let encoded: int = leaf_bytes as int;
    let expected: int = active_count as int * 32;
    let width_fits = 0 <= encoded <= i64::MAX;
    let count_fits = i64::MIN <= expected <= i64::MAX;
    valid == (
        certificate_agent@ == head_agent@
        && format_version == 1
        && generic_binary
        && ((width_fits && count_fits && encoded == expected) || (!width_fits && !count_fits))
        && agent_revision > 0
    )
}

pub open spec fn active_certificate_revision_rule(revision: u64, result: Option<i64>) -> bool {
    match result {
        None => revision as int > i64::MAX as int,
        Some(signed) => signed as int == revision as int,
    }
}

pub open spec fn active_certificate_digest_rule(
    generic: bool, stored: Seq<u8>, expected: Seq<u8>, matches: bool,
) -> bool {
    matches == (generic && stored == expected)
}

}
