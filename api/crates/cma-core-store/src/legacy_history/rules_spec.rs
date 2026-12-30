verus! {
    pub open spec fn legacy_history_allocation_rule(outer: &str, inner: Option<&str>, valid: bool) -> bool {
        valid <==> inner.is_some() && inner.unwrap()@ == outer@
    }

    pub open spec fn legacy_history_count_rule(raw: LegacyHistoryCount, policy_present: bool, count: Option<i64>) -> bool {
        let valid = match raw {
            LegacyHistoryCount::Signed(value) => value >= 0,
            LegacyHistoryCount::Missing => !policy_present,
            LegacyHistoryCount::Invalid => false,
        };
        (count.is_some() <==> valid) && (count.is_some() ==> match raw {
            LegacyHistoryCount::Signed(value) => count == Some(value),
            LegacyHistoryCount::Missing => count == Some(0i64),
            LegacyHistoryCount::Invalid => false,
        })
    }

    pub open spec fn legacy_history_replay_rule(
        expected: LegacyReference, stored: LegacyReference, outer: Option<&str>, replayed: bool,
    ) -> bool {
        replayed <==> outer.is_some() && outer.unwrap()@ == expected.allocation@
            && (stored.schema, stored.allocation@, stored.kind@, stored.target@, stored.digest@)
                == (expected.schema, expected.allocation@, expected.kind@, expected.target@, expected.digest@)
    }

    pub open spec fn legacy_history_increment_rule(count: i64, next: Option<i64>) -> bool {
        (count == i64::MAX ==> next.is_none())
            && (count < i64::MAX ==> next.is_some() && next.unwrap() as int == count as int + 1)
    }

    pub open spec fn legacy_history_match_rule(matched: u64, applied: bool) -> bool {
        applied <==> matched == 1
    }
}
