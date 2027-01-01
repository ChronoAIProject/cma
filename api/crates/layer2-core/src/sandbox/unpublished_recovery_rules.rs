//! Compare the complete set of recorded conversations in recovery evidence.

use std::collections::HashSet;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("unpublished_recovery_rules_spec.rs");

type Key = (String, String);

// Rule — Keep the set of all Agent and conversation pairs, and record if each pair occurred exactly once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures collected_conversation_rule(keys, &result.0, result.1)))]
pub fn collect_conversations(keys: &[(&str, &str)]) -> (HashSet<Key>, bool) {
    let mut set = HashSet::with_capacity(keys.len());
    let mut unique = true;
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(hash_set_inv(&set));
        assert(set.deep_view() =~= Set::empty());
        let prefix = keys.deep_view().take(0);
        assert(prefix =~= Seq::empty());
        assert(prefix.to_set() =~= Set::empty());
        assert(prefix.no_duplicates());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= keys.len(),
            conversation_prefix(keys, index as int, &set, unique),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        let (agent, conversation) = keys[index];
        let key = (agent.to_owned(), conversation.to_owned());
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = set; }
        let inserted = set.insert(key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal(vstd::laws_eq::obeys_deep_eq);
            assert(vstd::laws_eq::obeys_deep_eq::<Key>());
            lemma_hash_set_insert_ensures_if_obeys_deep_eq(&previous, &set, key, inserted);
            let prefix = keys.deep_view().take(index as int);
            let next = keys.deep_view().take(index as int + 1);
            assert(next =~= prefix.push(key.deep_view()));
            assert(next.to_set() =~= prefix.to_set().insert(key.deep_view()));
            append_preserves_uniqueness(prefix, key.deep_view());
        }
        unique = unique && inserted;
        index += 1;
    }
    (set, unique)
}

// Rule — The recorded set covers the submitted list exactly when it contains every submitted pair.
#[cfg_attr(verus_keep_ghost, verus_spec(covered =>
    requires hash_set_inv(set),
    ensures covers_conversations_rule(set, keys, covered),
))]
pub fn covers_conversations(set: &HashSet<Key>, keys: &[(&str, &str)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= keys.len(),
            hash_set_inv(set),
            keys.deep_view().take(index as int).to_set().subset_of(set.deep_view()),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        let (agent, conversation) = keys[index];
        let key = (agent.to_owned(), conversation.to_owned());
        let found = set.contains(&key);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal(vstd::laws_eq::obeys_deep_eq);
            assert(vstd::laws_eq::obeys_deep_eq::<Key>());
            lemma_hash_set_contains_ensures_if_obeys_deep_eq(set, &key, found);
            let prefix = keys.deep_view().take(index as int);
            let next = keys.deep_view().take(index as int + 1);
            assert(key.deep_view() == keys.deep_view()[index as int]);
            assert(next =~= prefix.push(key.deep_view()));
        }
        if !found {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Recovery evidence names every expected conversation pair exactly once, with no extra pair.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures exact_conversation_set_rule(expected, observed, accepted)))]
pub fn exact_conversation_set(expected: &[(&str, &str)], observed: &[(&str, &str)]) -> bool {
    let (observed_set, unique) = collect_conversations(observed);
    if !unique {
        return false;
    }
    let (expected_set, _) = collect_conversations(expected);
    let accepted = covers_conversations(&expected_set, observed)
        && covers_conversations(&observed_set, expected);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let expected_pairs = expected_set.deep_view();
        let observed_pairs = observed_set.deep_view();
        if accepted {
            assert(expected_pairs =~= observed_pairs);
        } else if expected_pairs == observed_pairs {
            assert(expected_pairs.subset_of(observed_pairs));
        }
    }
    accepted
}

// Rule — Every supplied history digest has exactly 64 bytes of lowercase hexadecimal text.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures recovery_history_digests_rule(histories, valid)))]
pub fn history_digests_valid(histories: &[&[u8]]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= histories.len(),
            forall |i: int| 0 <= i < index ==> recovery_digest(#[trigger] histories@[i]@),
        decreases histories.len() - index,
    ))]
    while index < histories.len() {
        let digest = histories[index];
        if digest.len() != 64 {
            return false;
        }
        let mut byte_index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index < histories.len(),
                digest == histories@[index as int],
                byte_index <= digest.len() == 64,
                forall |i: int| 0 <= i < index ==> recovery_digest(#[trigger] histories@[i]@),
                forall |i: int| 0 <= i < byte_index ==> lowercase_hex(#[trigger] digest@[i]),
            decreases digest.len() - byte_index,
        ))]
        while byte_index < digest.len() {
            let byte = digest[byte_index];
            if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
                return false;
            }
            byte_index += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(recovery_digest(digest@)); }
        index += 1;
    }
    true
}
