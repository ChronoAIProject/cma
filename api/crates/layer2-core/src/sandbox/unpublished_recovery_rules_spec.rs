use vstd::std_specs::hash::{
    hash_set_inv, lemma_hash_set_contains_ensures_if_obeys_deep_eq,
    lemma_hash_set_insert_ensures_if_obeys_deep_eq,
};

verus! {

broadcast use {
    vstd::std_specs::hash::group_hash_axioms,
    vstd::set::group_set_lemmas,
    vstd::seq_lib::group_seq_properties,
    Set::lemma_map_contains,
    Seq::to_set_ensures,
    Seq::lemma_take_succ_push,
    Seq::lemma_take_len,
    Seq::lemma_push_to_set_commute,
};

proof fn append_preserves_uniqueness<T>(prefix: Seq<T>, key: T)
    ensures prefix.push(key).no_duplicates() == (prefix.no_duplicates() && !prefix.contains(key)),
{
    let extended = prefix.push(key);
    if extended.no_duplicates() {
        assert forall |i: int, j: int| 0 <= i < prefix.len() && 0 <= j < prefix.len() && i != j
            implies #[trigger] prefix[i] != #[trigger] prefix[j] by {
            assert(extended[i] == prefix[i] && extended[j] == prefix[j]);
            assert(extended[i] != extended[j]);
        }
        if prefix.contains(key) {
            let i = prefix.lemma_contains_to_index(key);
            assert(extended[i] == extended[prefix.len() as int]);
        }
    }
    if prefix.no_duplicates() && !prefix.contains(key) {
        assert forall |i: int, j: int| 0 <= i < j < extended.len()
            implies #[trigger] extended[i] != #[trigger] extended[j] by {
            if j == prefix.len() {
                assert(prefix.contains(prefix[i]));
            }
        }
        assert(extended.no_duplicates());
    }
}

pub open spec fn conversation_prefix(
    keys: &[(&str, &str)], end: int, set: &HashSet<Key>, unique: bool,
) -> bool {
    let prefix = keys.deep_view().take(end);
    &&& hash_set_inv(set)
    &&& set.deep_view() == prefix.to_set()
    &&& unique == prefix.no_duplicates()
}

pub open spec fn collected_conversation_rule(
    keys: &[(&str, &str)], set: &HashSet<Key>, unique: bool,
) -> bool {
    &&& hash_set_inv(set)
    &&& set.deep_view() == keys.deep_view().to_set()
    &&& unique == keys.deep_view().no_duplicates()
}

pub open spec fn covers_conversations_rule(set: &HashSet<Key>, keys: &[(&str, &str)], covered: bool) -> bool {
    covered == keys.deep_view().to_set().subset_of(set.deep_view())
}

pub open spec fn exact_conversation_set_rule(
    expected: &[(&str, &str)], observed: &[(&str, &str)], accepted: bool,
) -> bool {
    accepted == (observed.deep_view().no_duplicates()
        && observed.deep_view().to_set() == expected.deep_view().to_set())
}

pub open spec fn lowercase_hex(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn recovery_digest(digest: Seq<u8>) -> bool {
    digest.len() == 64
        && forall |i: int| 0 <= i < digest.len() ==> lowercase_hex(#[trigger] digest[i])
}

pub open spec fn recovery_history_digests_rule(histories: &[&[u8]], valid: bool) -> bool {
    valid == (forall |i: int| 0 <= i < histories.len() ==> recovery_digest(#[trigger] histories@[i]@))
}

} // verus!
