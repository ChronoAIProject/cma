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

    fn policy_layout() {
        let layout = legacy_policy_layout();
        assert(layout.fields@[7].null_if_missing); // checks legacy_policy_layout_rule with legacy_history_client::policy_layout in legacy_history::policy_digest_layout_preserves_order_and_only_optional_predecessor
        assert(layout.tag@ == "channel-history-allocation-v1"@ && layout.fields@.len() == 9);
        assert(layout.fields@[0].key@ == "identity"@ && layout.fields@[6].key@ == "operation_id"@);
        assert(layout.fields@[7].key@ == "predecessor"@ && layout.fields@[8].key@ == "created_at_ms"@);
        assert(!layout.fields@[0].null_if_missing && !layout.fields@[8].null_if_missing);
    }

    fn policy_gate(allocation: &str, retained: Option<&str>, digest: Option<&str>, disposition: Option<&str>, computed: Option<&str>) {
        proof! { reveal_strlit("retain"); reveal_strlit("discard"); reveal_strlit("alloc"); reveal_strlit("foreign"); }
        let discarded = legacy_policy_gate("alloc", Some("alloc"), Some("digest"), Some("discard"), Some("digest"));
        assert(discarded == LegacyPolicyGate::Reject); // checks legacy_policy_gate_rule with legacy_history_client::policy_gate in legacy_history::only_matching_legacy_policy_admits_the_digest_and_retention
        let unbound = legacy_policy_gate("alloc", Some("foreign"), None, None, None);
        assert(unbound == LegacyPolicyGate::Reject);
        let awaiting = legacy_policy_gate("alloc", Some("alloc"), None, None, None);
        assert(awaiting == LegacyPolicyGate::ComputeDigest);
        let exact = legacy_policy_gate("alloc", Some("alloc"), Some("digest"), Some("retain"), Some("digest"));
        assert(exact == LegacyPolicyGate::Retain);
        let actual = legacy_policy_gate(allocation, retained, digest, disposition, computed);
        assert(actual == LegacyPolicyGate::ComputeDigest
            ==> retained.is_some() && retained.unwrap()@ == allocation@ && computed.is_none());
        assert(actual == LegacyPolicyGate::Retain
            ==> digest.is_some() && computed.is_some() && digest.unwrap()@ == computed.unwrap()@);
        assert(actual == LegacyPolicyGate::Retain ==> disposition.is_some() && disposition.unwrap()@ == "retain"@);
    }

    fn allocation_query(requested: &str) {
        let query = legacy_history_query("sandbox");
        assert(query.limit == 2); // checks legacy_history_query_rule with legacy_history_client::allocation_query in legacy_history::allocation_query_detects_ambiguity_in_the_requested_sandbox
        assert(query.creates && query.creation_field@ == "creates_sandbox"@);
        assert(query.sandbox@ == "sandbox"@ && query.sandbox_field@ == "record.placement.target.sandbox_id"@);
        let actual = legacy_history_query(requested);
        assert(actual.limit == 2 && actual.creates && actual.sandbox@ == requested@);
    }

    fn allocation_select<T>(first: Option<T>, next: T) {
        let ambiguous = legacy_history_select(Some(1u64), 2u64);
        assert(ambiguous.is_none()); // checks legacy_history_select_rule with legacy_history_client::allocation_select in legacy_history::a_second_allocation_refuses_before_record_decode
        let unique = legacy_history_select(None, 2u64);
        assert(unique == Some(2u64));
        let actual = legacy_history_select(first, next);
        assert(first.is_none() ==> actual == Some(next));
        assert(first.is_some() ==> actual.is_none());
    }

    fn tombstone_material<T>(id: Option<T>, schema: Option<T>, object: Option<T>) {
        let kept = legacy_tombstone_material(Some(7u64), Some(2u64), Some(99u64));
        assert(kept.is_some() && kept.unwrap()@[2].value == 99); // checks legacy_tombstone_material_rule with legacy_history_client::tombstone_material in legacy_history::the_tombstone_digest_uses_the_exact_three_ordered_values
        assert(kept.unwrap()@[0].key@ == "_id"@ && kept.unwrap()@[0].value == 7);
        assert(kept.unwrap()@[1].key@ == "document_schema_version"@ && kept.unwrap()@[1].value == 2);
        assert(kept.unwrap()@[2].key@ == "object_key"@);
        let missing = legacy_tombstone_material(Some(7u64), Some(2u64), None);
        assert(missing.is_none());
        let actual = legacy_tombstone_material(id, schema, object);
        assert(actual.is_some() == (id.is_some() && schema.is_some() && object.is_some()));
        assert(actual.is_some() ==> actual.unwrap()@[2].value == object.unwrap());
    }
}
