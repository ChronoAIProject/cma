use layer2_core::sandbox::unpublished_recovery_rules::{
    collect_conversations, covers_conversations, exact_conversation_set, history_digests_valid,
    recovery_digest,
};

verus! {

broadcast use {
    vstd::seq_lib::group_seq_properties,
    vstd::set::group_set_lemmas,
    Seq::to_set_ensures,
};

proof fn single_pair_set<T>(pairs: Seq<T>)
    requires pairs.len() == 1,
    ensures pairs.no_duplicates(), pairs.to_set() =~= set![pairs[0]],
{
    assert forall |key: T| #[trigger] pairs.to_set().contains(key) implies key == pairs[0] by {
        let index = pairs.lemma_contains_to_index(key);
        assert(index == 0);
    }
    assert(pairs.to_set().contains(pairs[0]));
}

proof fn pair_set<T>(pairs: Seq<T>)
    requires pairs.len() == 2,
    ensures
        pairs.no_duplicates() == (pairs[0] != pairs[1]),
        pairs.to_set() =~= set![pairs[0], pairs[1]],
{
    assert forall |key: T| #[trigger] pairs.to_set().contains(key) implies key == pairs[0] || key == pairs[1] by {
        let index = pairs.lemma_contains_to_index(key);
        assert(index == 0 || index == 1);
    }
    assert(pairs.to_set().contains(pairs[0]) && pairs.to_set().contains(pairs[1]));
}

pub fn check_collected_conversations() {
    let pair = ("a", "x");
    let once = [pair];
    let twice = [pair, pair, ("b", "y")];
    let (_, once_unique) = collect_conversations(&once);
    let (repeated, twice_unique) = collect_conversations(&twice);
    let recovered = covers_conversations(&repeated, &once);
    proof {
        let a = once.deep_view();
        let b = twice.deep_view();
        single_pair_set(a);
        assert(b[0] == b[1]);
        assert(b[0] == a[0]);
        assert(b.to_set().contains(a[0]));
    }
    assert(once_unique && !twice_unique && recovered); // checks collected_conversation_rule with check_collected_conversations in sandbox::unpublished_recovery::tests::recovery_evidence_covers_all_conversations_in_either_order
}

pub fn check_covered_conversations() {
    let actual = [("a", "x"), ("b", "y")];
    let reversed = [("b", "y"), ("a", "x")];
    let foreign = [("a", "y")];
    let (set, _) = collect_conversations(&actual);
    let all = covers_conversations(&set, &reversed);
    let incomplete = covers_conversations(&set, &foreign);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("x");
        reveal_strlit("y");
        let actual = actual.deep_view();
        let reversed = reversed.deep_view();
        let foreign = foreign.deep_view();
        pair_set(actual);
        pair_set(reversed);
        single_pair_set(foreign);
        assert(actual[0] == reversed[1] && actual[1] == reversed[0]);
        assert(foreign[0] != actual[0] && foreign[0] != actual[1]);
        assert(actual.to_set() =~= reversed.to_set());
        assert(!actual.to_set().contains(foreign[0]));
    }
    assert(all && !incomplete); // checks covers_conversations_rule with check_covered_conversations in sandbox::unpublished_recovery::tests::recovery_evidence_covers_all_conversations_in_either_order
}

pub fn check_exact_conversation_set() {
    let expected = [("a", "x"), ("b", "y")];
    let reversed = [("b", "y"), ("a", "x")];
    let duplicate = [("a", "x"), ("a", "x"), ("b", "y")];
    let missing = [("a", "x")];
    let same = exact_conversation_set(&expected, &reversed);
    let twice = exact_conversation_set(&expected, &duplicate);
    let truncated = exact_conversation_set(&expected, &missing);
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        let expected = expected.deep_view();
        let reversed = reversed.deep_view();
        let duplicate = duplicate.deep_view();
        let missing = missing.deep_view();
        pair_set(expected);
        pair_set(reversed);
        single_pair_set(missing);
        assert(expected[0] != expected[1]);
        assert(expected[0] == reversed[1] && expected[1] == reversed[0]);
        assert(expected.to_set() =~= reversed.to_set());
        assert(duplicate[0] == duplicate[1]);
        assert(!missing.to_set().contains(expected[1]));
        assert(expected.to_set().contains(expected[1]));
    }
    assert(same && !twice && !truncated); // checks exact_conversation_set_rule with check_exact_conversation_set in sandbox::unpublished_recovery::tests::recovery_evidence_covers_all_conversations_in_either_order
}

pub fn check_recovery_history_digests() {
    let lower = [b'a'; 64];
    let mut upper = lower;
    upper[63] = b'F';
    let short = [b'a'; 63];
    let good: [&[u8]; 2] = [&lower, &lower];
    let malformed: [&[u8]; 2] = [&lower, &upper];
    let truncated: [&[u8]; 2] = [&short, &lower];
    let both = history_digests_valid(&good);
    let last_bad = history_digests_valid(&malformed);
    let first_bad = history_digests_valid(&truncated);
    proof {
        assert(recovery_digest(lower@));
        assert(upper@[63] == b'F');
        assert(malformed@[1]@ == upper@);
        assert(malformed@[1]@[63] == b'F');
        assert(!recovery_digest(malformed@[1]@));
        assert(!recovery_digest(truncated@[0]@));
        assert forall |i: int| 0 <= i < good@.len() implies recovery_digest(#[trigger] good@[i]@) by {
            assert(good@[i]@ == lower@);
        }
    }
    assert(both && !last_bad && !first_bad); // checks recovery_history_digests_rule with check_recovery_history_digests in sandbox::unpublished_recovery::tests::recovery_evidence_covers_all_conversations_in_either_order
}

}
