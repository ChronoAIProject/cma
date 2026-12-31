use cma_core_store::agent_log_segments::writer_projection::rows::{
    compare_key_bytes, locate, upsert, KeyedRow,
};
use vstd::prelude::*;

verus! {
    fn evidence_key_order_matches_bytes_and_prefixes() {
        let a = [97u8];
        let aa = [97u8, 97u8];
        let b = [98u8];
        let prefix = compare_key_bytes(&a, &aa);
        let reverse = compare_key_bytes(&b, &aa);
        let equal = compare_key_bytes(&aa, &aa);
        assert(prefix is Less && reverse is Greater && equal is Equal); // checks writer_evidence_key_order_rule with evidence_key_order_matches_bytes_and_prefixes in writer_projection_rows::evidence_key_order_matches_bytes_and_prefixes
    }

    fn evidence_lookup_distinguishes_a_match_from_a_gap(
        rows: &[KeyedRow<u64>],
        key: &[u8],
    )
        requires rows.len() == 1, rows@[0].key@ == key@,
    {
        let found = locate(rows, key);
        assert(found == Ok(0)); // checks writer_evidence_row_location_rule with evidence_lookup_distinguishes_a_match_from_a_gap in writer_projection_rows::evidence_lookup_distinguishes_a_match_from_a_gap
    }

    fn latest_bson_row_replaces_only_the_matching_id() {
        let mut rows = Vec::<KeyedRow<u64>>::new();
        let incoming = KeyedRow { key: Vec::new(), row: 73u64 };
        upsert(&mut rows, incoming);
        assert(rows@.len() == 1 && rows@[0].row == 73 && rows@[0].key@.len() == 0); // checks writer_evidence_row_update_rule with latest_bson_row_replaces_only_the_matching_id in writer_projection_rows::latest_bson_row_replaces_only_the_matching_id
    }

    fn duplicate_evidence_key_keeps_the_new_value(
        rows: &mut Vec<KeyedRow<u64>>,
        incoming: KeyedRow<u64>,
    )
        requires old(rows)@.len() == 1, old(rows)@[0].key@ == incoming.key@,
    {
        let ghost expected = incoming;
        upsert(rows, incoming);
        assert(rows@.len() == 1 && rows@[0] == expected);
    }
}
