verus! {
    pub open spec fn shared_prefix(left: Seq<u8>, right: Seq<u8>, end: int) -> bool {
        forall|i: int| 0 <= i < end ==> #[trigger] left[i] == right[i]
    }

    pub open spec fn key_before(left: Seq<u8>, right: Seq<u8>) -> bool {
        ||| left.len() < right.len() && shared_prefix(left, right, left.len() as int)
        ||| exists|i: int| 0 <= i < left.len() && i < right.len()
            && #[trigger] left[i] < right[i] && shared_prefix(left, right, i)
    }

    pub open spec fn writer_evidence_key_order_rule(left: Seq<u8>, right: Seq<u8>, result: Ordering) -> bool {
        &&& (result is Less <==> key_before(left, right))
        &&& (result is Greater <==> key_before(right, left))
        &&& (result is Equal <==> left == right)
    }

    pub open spec fn rows_are_ordered<Row>(rows: Seq<KeyedRow<Row>>) -> bool {
        forall|i: int, j: int| 0 <= i < j < rows.len() ==>
            key_before(#[trigger] rows[i].key@, #[trigger] rows[j].key@)
    }

    pub open spec fn writer_evidence_row_location_rule<Row>(
        rows: Seq<KeyedRow<Row>>, key: Seq<u8>, result: Result<usize, usize>,
    ) -> bool {
        match result {
            Ok(at) => at < rows.len() && rows[at as int].key@ == key,
            Err(at) => key_gap(rows, key, at as int),
        }
    }

    pub open spec fn key_gap<Row>(rows: Seq<KeyedRow<Row>>, key: Seq<u8>, at: int) -> bool {
        &&& 0 <= at <= rows.len()
        &&& forall|i: int| 0 <= i < at ==> key_before(#[trigger] rows[i].key@, key)
        &&& forall|i: int| at <= i < rows.len() ==> key_before(key, #[trigger] rows[i].key@)
    }

    pub open spec fn writer_evidence_row_update_rule<Row>(
        before: Seq<KeyedRow<Row>>, incoming: KeyedRow<Row>, after: Seq<KeyedRow<Row>>,
    ) -> bool {
        &&& rows_are_ordered(after)
        &&& exists|at: int| 0 <= at < after.len()
            && #[trigger] after[at] == incoming
            && (
                (after.len() == before.len()
                    && at < before.len() && before[at].key@ == incoming.key@
                    && after == before.update(at, after[at]))
                || (after.len() == before.len() + 1
                    && key_gap(before, incoming.key@, at)
                    && after == before.insert(at, after[at]))
            )
    }
}
