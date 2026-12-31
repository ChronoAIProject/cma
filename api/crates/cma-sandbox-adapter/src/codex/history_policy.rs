use cma_runtime_wire::provider_finality::digest;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("history_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CodexHistoryKey<'a> {
    pub agent: &'a str,
    pub conversation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CodexHistoryRow<'a> {
    pub key: CodexHistoryKey<'a>,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures
    codex_history_membership_rule(expected, key, found)
))]
pub fn codex_history_membership(
    expected: &[CodexHistoryKey<'_>],
    key: CodexHistoryKey<'_>,
) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> !codex_history_key_eq(#[trigger] expected@[i], key),
    ))]
    for index in 0..expected.len() {
        let row = expected[index];
        if row.agent == key.agent && row.conversation == key.conversation {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < expected@.len()
                    && codex_history_key_eq(#[trigger] expected@[i], key)) by {
                        assert(0 <= index < expected@.len());
                        assert(codex_history_key_eq(expected@[index as int], key));
                    };
            }
            return true;
        }
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures
    codex_history_readback_prefix_rule(entries, key, limit, found)
))]
pub fn codex_history_readback_prefix(
    entries: &[CodexHistoryRow<'_>],
    key: CodexHistoryKey<'_>,
    limit: usize,
) -> bool {
    if limit > entries.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            limit <= entries.len(),
            forall |i: int| 0 <= i < index ==> !codex_history_key_eq((#[trigger] entries@[i]).key, key),
    ))]
    for index in 0..limit {
        let actual = entries[index].key;
        if actual.agent == key.agent && actual.conversation == key.conversation {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < limit
                    && codex_history_key_eq((#[trigger] entries@[i]).key, key)) by {
                        assert(0 <= index < limit);
                        assert(codex_history_key_eq(entries@[index as int].key, key));
                    };
            }
            return true;
        }
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures
    codex_history_bijection_rule(expected, actual, admitted)
))]
pub fn codex_history_bijection(
    expected: &[CodexHistoryKey<'_>],
    actual: &[CodexHistoryRow<'_>],
) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant codex_history_readback_valid_prefix(expected@, actual@, accepted as int),
    ))]
    for accepted in 0..actual.len() {
        let row = &actual[accepted];
        if !digest(row.digest)
            || !codex_history_membership(expected, row.key)
            || codex_history_readback_prefix(actual, row.key, accepted)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!codex_history_readback_valid_prefix(expected@, actual@, actual@.len() as int)) by {
                    if codex_history_readback_valid_prefix(expected@, actual@, actual@.len() as int) {
                        assert(codex_history_readback_row(expected@, actual@, accepted as int));
                    }
                };
            }
            return false;
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            codex_history_readback_valid_prefix(expected@, actual@, actual@.len() as int),
            forall |i: int| 0 <= i < accounted
                ==> codex_history_row_exists(actual@, #[trigger] expected@[i], actual@.len() as int),
    ))]
    for accounted in 0..expected.len() {
        if !codex_history_readback_prefix(actual, expected[accounted], actual.len()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < expected@.len()
                    && !codex_history_row_exists(actual@, #[trigger] expected@[i], actual@.len() as int)) by {
                        assert(0 <= accounted < expected@.len());
                        assert(!codex_history_row_exists(actual@, expected@[accounted as int], actual@.len() as int));
                    };
            }
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(within => ensures
    codex_history_count_rule(expected, returned, within)
))]
pub fn codex_history_count(expected: usize, returned: usize) -> bool {
    returned <= expected
}
