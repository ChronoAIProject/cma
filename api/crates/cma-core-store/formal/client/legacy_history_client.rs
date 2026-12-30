use cma_core_store::legacy_history::rules::*;
use vstd::prelude::*;

verus! {
    fn allocation(outer: &str, inner: Option<&str>) {
        proof! { reveal_strlit("alloc-a"); reveal_strlit("alloc-b"); }
        let foreign = legacy_history_allocation("alloc-a", Some("alloc-b"));
        assert(!foreign); // checks legacy_history_allocation_rule with legacy_history_client::allocation in legacy_history::allocation_rejects_missing_or_foreign_record_id
        let missing = legacy_history_allocation("alloc-a", None);
        assert(!missing);
        let exact = legacy_history_allocation("alloc-a", Some("alloc-a"));
        assert(exact);
        let actual = legacy_history_allocation(outer, inner);
        assert(actual == (inner.is_some() && inner.unwrap()@ == outer@));
    }

    fn count(raw: LegacyHistoryCount, policy_present: bool) {
        let missing_with_policy = legacy_history_count(LegacyHistoryCount::Missing, true);
        assert(missing_with_policy.is_none()); // checks legacy_history_count_rule with legacy_history_client::count in legacy_history::only_pre_policy_missing_counts_default_to_zero
        let missing_legacy = legacy_history_count(LegacyHistoryCount::Missing, false);
        assert(missing_legacy == Some(0i64));
        let negative = legacy_history_count(LegacyHistoryCount::Signed(-1), false);
        assert(negative.is_none());
        let actual = legacy_history_count(raw, policy_present);
        assert(raw == LegacyHistoryCount::Missing && policy_present ==> actual.is_none());
        assert(raw == LegacyHistoryCount::Missing && !policy_present ==> actual == Some(0i64));
        assert(match raw {
            LegacyHistoryCount::Signed(value) if value >= 0 => actual == Some(value),
            _ => true,
        });
    }

    fn replay(expected: LegacyReference, stored: LegacyReference, outer: Option<&str>) {
        proof! { reveal_strlit("digest-a"); reveal_strlit("digest-b"); }
        let proposed = LegacyReference {
            schema: 1, allocation: "alloc", kind: "late_upload_tombstone", target: "late", digest: "digest-a",
        };
        let changed = LegacyReference { digest: "digest-b", ..proposed };
        let wrong = legacy_history_replay(proposed, changed, Some("alloc"));
        assert(!wrong); // checks legacy_history_replay_rule with legacy_history_client::replay in legacy_history::replay_requires_the_original_reference_and_outer_allocation
        let exact = legacy_history_replay(proposed, proposed, Some("alloc"));
        assert(exact);
        let no_owner = legacy_history_replay(proposed, proposed, None);
        assert(!no_owner);
        let actual = legacy_history_replay(expected, stored, outer);
        assert(actual ==> stored.schema == expected.schema && stored.target@ == expected.target@);
        assert(actual ==> outer.is_some() && outer.unwrap()@ == expected.allocation@);
        assert(actual ==> stored.allocation@ == expected.allocation@ && stored.kind@ == expected.kind@);
        assert(actual ==> stored.digest@ == expected.digest@);
    }

    fn increment(count: i64) {
        let last = legacy_history_increment(i64::MAX - 1);
        assert(last == Some(i64::MAX)); // checks legacy_history_increment_rule with legacy_history_client::increment in legacy_history::reference_count_advances_once_or_refuses_overflow
        let exhausted = legacy_history_increment(i64::MAX);
        assert(exhausted.is_none());
        let actual = legacy_history_increment(count);
        assert(actual.is_none() == (count == i64::MAX));
        assert(actual.is_some() ==> actual.unwrap() as int == count as int + 1);
    }

    fn matched(rows: u64) {
        let absent = legacy_history_match(0);
        assert(!absent); // checks legacy_history_match_rule with legacy_history_client::matched in legacy_history::only_an_exact_counter_match_allows_insertion
        let exact = legacy_history_match(1);
        assert(exact);
        let ambiguous = legacy_history_match(2);
        assert(!ambiguous);
        let actual = legacy_history_match(rows);
        assert(actual == (rows == 1));
    }
}
