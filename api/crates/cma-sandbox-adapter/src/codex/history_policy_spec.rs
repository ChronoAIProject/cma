use cma_runtime_wire::provider_finality::provider_finality_digest_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn codex_history_key_eq(left: CodexHistoryKey<'_>, right: CodexHistoryKey<'_>) -> bool {
    (left.agent@, left.conversation@) == (right.agent@, right.conversation@)
}

pub open spec fn codex_history_key_exists(
    keys: Seq<CodexHistoryKey<'_>>, key: CodexHistoryKey<'_>,
) -> bool {
    exists |i: int| 0 <= i < keys.len() && codex_history_key_eq(#[trigger] keys[i], key)
}

pub open spec fn codex_history_membership_rule(
    expected: &[CodexHistoryKey<'_>], key: CodexHistoryKey<'_>, found: bool,
) -> bool {
    found == codex_history_key_exists(expected@, key)
}

pub open spec fn codex_history_row_exists(
    entries: Seq<CodexHistoryRow<'_>>, key: CodexHistoryKey<'_>, limit: int,
) -> bool {
    exists |i: int| 0 <= i < limit && codex_history_key_eq((#[trigger] entries[i]).key, key)
}

pub open spec fn codex_history_readback_prefix_rule(
    entries: &[CodexHistoryRow<'_>], key: CodexHistoryKey<'_>, limit: usize, found: bool,
) -> bool {
    found == (limit <= entries@.len() && codex_history_row_exists(entries@, key, limit as int))
}

pub open spec fn codex_history_readback_row(
    expected: Seq<CodexHistoryKey<'_>>, actual: Seq<CodexHistoryRow<'_>>, i: int,
) -> bool {
    let row = actual[i];
    provider_finality_digest_rule(row.digest.spec_bytes())
        && codex_history_key_exists(expected, row.key)
        && !codex_history_row_exists(actual, row.key, i)
}

pub open spec fn codex_history_readback_valid_prefix(
    expected: Seq<CodexHistoryKey<'_>>, actual: Seq<CodexHistoryRow<'_>>, end: int,
) -> bool {
    forall |i: int| 0 <= i < end ==> #[trigger] codex_history_readback_row(expected, actual, i)
}

pub open spec fn codex_history_bijection_rule(
    expected: &[CodexHistoryKey<'_>], actual: &[CodexHistoryRow<'_>], admitted: bool,
) -> bool {
    admitted == (codex_history_readback_valid_prefix(expected@, actual@, actual@.len() as int)
        && forall |i: int| 0 <= i < expected@.len()
            ==> codex_history_row_exists(actual@, #[trigger] expected@[i], actual@.len() as int))
}


pub open spec fn codex_history_count_rule(expected: usize, returned: usize, within: bool) -> bool {
    !within == (returned > expected)
}

}
