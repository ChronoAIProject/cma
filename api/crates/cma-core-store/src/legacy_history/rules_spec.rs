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

    pub open spec fn legacy_policy_layout_rule(layout: LegacyPolicyLayout) -> bool {
        let fields = layout.fields@;
        &&& layout.tag@ == "channel-history-allocation-v1"@
        &&& fields.len() == 9
        &&& fields[0].key@ == "identity"@
        &&& fields[1].key@ == "owner"@
        &&& fields[2].key@ == "pin"@
        &&& fields[3].key@ == "config"@
        &&& fields[4].key@ == "first_source"@
        &&& fields[5].key@ == "placement"@
        &&& fields[6].key@ == "operation_id"@
        &&& fields[7].key@ == "predecessor"@
        &&& fields[8].key@ == "created_at_ms"@
        &&& !fields[0].null_if_missing
        &&& !fields[1].null_if_missing
        &&& !fields[2].null_if_missing
        &&& !fields[3].null_if_missing
        &&& !fields[4].null_if_missing
        &&& !fields[5].null_if_missing
        &&& !fields[6].null_if_missing
        &&& fields[7].null_if_missing
        &&& !fields[8].null_if_missing
    }

    pub open spec fn legacy_policy_gate_rule(
        allocation: &str, retained: Option<&str>, digest: Option<&str>, disposition: Option<&str>,
        computed: Option<&str>, gate: LegacyPolicyGate,
    ) -> bool {
        let bound = retained.is_some() && retained.unwrap()@ == allocation@;
        let allow = computed.is_some() && digest.is_some() && digest.unwrap()@ == computed.unwrap()@
            && disposition.is_some() && disposition.unwrap()@ == "retain"@;
        (gate == LegacyPolicyGate::ComputeDigest <==> bound && computed.is_none())
            && (gate == LegacyPolicyGate::Retain <==> bound && allow)
            && (gate == LegacyPolicyGate::Reject <==> !bound || computed.is_some() && !allow)
    }

    pub open spec fn legacy_history_query_rule(sandbox: &str, query: LegacyHistoryQuery) -> bool {
        query.creation_field@ == "creates_sandbox"@ && query.creates
            && query.sandbox_field@ == "record.placement.target.sandbox_id"@
            && query.sandbox@ == sandbox@ && query.limit == 2
    }

    pub open spec fn legacy_history_select_rule<T>(previous: Option<T>, row: T, selected: Option<T>) -> bool {
        (previous.is_some() ==> selected.is_none())
            && (previous.is_none() ==> selected == Some(row))
    }

    pub open spec fn legacy_tombstone_material_rule<T>(
        id: Option<T>, schema: Option<T>, object: Option<T>, material: Option<[LegacyTombstoneField<T>; 3]>,
    ) -> bool {
        let present = id.is_some() && schema.is_some() && object.is_some();
        &&& material.is_some() <==> present
        &&& present ==> {
            let fields = material.unwrap()@;
            &&& fields.len() == 3
            &&& fields[0].key@ == "_id"@ && fields[0].value == id.unwrap()
            &&& fields[1].key@ == "document_schema_version"@ && fields[1].value == schema.unwrap()
            &&& fields[2].key@ == "object_key"@ && fields[2].value == object.unwrap()
        }
    }
}
