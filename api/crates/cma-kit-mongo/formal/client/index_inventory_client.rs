use cma_kit_mongo::index_inventory::{
    batch_entries, batch_entries_rule, candidate, collation_free, cursor_entries_rule,
    entries_view, exact_candidate, index_options, index_options_rule, observed_options_known,
    observes_yes, ordered_keys, ordered_keys_rule, read_entries, strict_index, strict_index_rule,
    unique_candidate, IndexProbe,
};

use cma_kit_mongo::index_inventory::{
    inventory_reply, inventory_reply_rule, list_indexes_plan, list_indexes_rule, pending_index,
    pending_index_rule,
};

verus! {

pub fn check_cursor_id_order(id: Option<Option<i64>>) {
    let read = || -> (batch: Option<Vec<Option<i32>>>) ensures batch == None { None };
    let result = read_entries(id, read);
    let ghost expected = if id == Some(Some(0i64)) {
        Err("Query index batch malformed")
    } else if id == None {
        Err("Query index cursor malformed")
    } else if id == Some(None) {
        Err("Query index cursor id malformed")
    } else {
        Err("Query index inventory exceeds bound")
    };
    assert forall |batch: Option<Vec<Option<i32>>>| #[trigger] read.ensures((), batch)
        implies batch == None by {};
    assert(entries_view(result) == expected); // checks cursor_entries_rule as cursor-id with check_cursor_id_order in index_cursor_requires_complete_document_batch
    assert(read.ensures((), None));
    assert(cursor_entries_rule(Some(Some(0i64)), read, Err("Query index batch malformed")));
    assert(!cursor_entries_rule(Some(Some(1i64)), read, Err("Query index batch malformed")));
    assert(!cursor_entries_rule(Some(Some(-1i64)), read, Err("Query index batch malformed")));
    assert(cursor_entries_rule(Some(Some(i64::MIN)), read, Err("Query index inventory exceeds bound")));
    assert(cursor_entries_rule(Some(Some(i64::MAX)), read, Err("Query index inventory exceeds bound")));
    assert(cursor_entries_rule(None, read, Err("Query index cursor malformed")));
    assert(cursor_entries_rule(Some(None), read, Err("Query index cursor id malformed")));
    assert(!cursor_entries_rule(Some(None), read, Err("Query index cursor malformed")));
}

pub fn check_cursor_forwards_batch_payload() {
    let read = || -> (batch: Option<Vec<Option<i32>>>)
        ensures
            batch is Some,
            batch->Some_0@.len() == 2,
            batch->Some_0@[0] == Some(7),
            batch->Some_0@[1] == Some(-3i32),
    {
        Some(vec![Some(7), Some(-3)])
    };
    let result = read_entries(Some(Some(0i64)), read);
    assert forall |batch: Option<Vec<Option<i32>>>| #[trigger] read.ensures((), batch)
        implies batch is Some && batch->Some_0@.len() == 2
            && batch->Some_0@[0] == Some(7) && batch->Some_0@[1] == Some(-3i32) by {};
    let ghost payload = entries_view(result);
    let ghost exact = payload is Ok && payload->Ok_0.len() == 2
        && payload->Ok_0[0] == 7 && payload->Ok_0[1] == -3;
    assert(exact); // checks cursor_entries_rule as cursor-batch-payload with check_cursor_forwards_batch_payload in index_cursor_requires_complete_document_batch definition of index_inventory::rules::read_entries
}

pub fn check_batch_entry_order() {
    let rows: [Option<i32>; 3] = [Some(7), Some(-3), Some(41)];
    let batch: &[Option<i32>] = &rows;
    let result = batch_entries(Some(batch));
    assert(batch@ =~= seq![Some(7i32), Some(-3i32), Some(41i32)]);
    let ghost payload = entries_view(result);
    let ghost exact = payload is Ok && payload->Ok_0.len() == 3
        && payload->Ok_0[0] == 7 && payload->Ok_0[1] == -3 && payload->Ok_0[2] == 41;
    assert(exact); // checks batch_entries_rule as cursor-batch with check_batch_entry_order in index_cursor_requires_complete_document_batch

    assert(batch_entries_rule::<i32>(None, Err("Query index batch malformed")));
    assert(batch_entries_rule(Some(seq![None::<i32>]), Err("Query index entry malformed"))) by {
        assert(seq![None::<i32>][0] == None);
    };
    assert(!batch_entries_rule(Some(seq![Some(7i32), None]), Ok(seq![7i32])));
    assert(batch_entries_rule(Some(seq![Some(7i32)]), Ok(seq![7i32])));
    assert(!batch_entries_rule(Some(seq![Some(7i32)]), Ok(seq![8i32]))) by {
        assert(seq![Some(7i32)][0] == Some(7i32) && seq![8i32][0] == 8);
    };
    assert(!batch_entries_rule(Some(seq![Some(7i32)]), Ok(seq![])));
    assert(batch_entries_rule::<i32>(Some(seq![]), Ok(seq![])));
    assert(!batch_entries_rule(Some(seq![Some(7i32), Some(-3i32)]), Ok(seq![-3i32, 7i32])));
}

pub fn check_batch_rejects_malformed_row() {
    let rows: [Option<i32>; 3] = [Some(7), None, Some(41)];
    let batch: &[Option<i32>] = &rows;
    let result = batch_entries(Some(batch));
    assert(batch@.len() == 3 && batch@[1] == None);
    assert(entries_view(result) == Err("Query index entry malformed")); // checks batch_entries_rule as cursor-malformed-row with check_batch_rejects_malformed_row in index_cursor_requires_complete_document_batch definition of index_inventory::rules::batch_entries
}

pub fn check_ordered_index_keys() {
    let equal = |pair: ((u8, i32), (u8, i32))| -> (same: bool)
        ensures same == (pair.0 == pair.1)
    {
        let ((left_name, left_value), (right_name, right_value)) = pair;
        left_name == right_name && left_value == right_value
    };
    let actual: &[(u8, i32)] = &[(1, 1), (2, -1), (3, 1)];
    let reordered: &[(u8, i32)] = &[(1, 1), (3, 1), (2, -1)];
    let shorter: &[(u8, i32)] = &[(1, 1), (2, -1)];
    let empty: &[(u8, i32)] = &[];
    let result = ordered_keys(Some(actual), Some(reordered), equal);

    assert(actual@[1] == (2u8, -1i32));
    assert(reordered@[1] == (3u8, 1i32));
    assert(!observes_yes(equal, (actual@[1], reordered@[1])));
    assert(!result); // checks ordered_keys_rule as ordered-index-keys with check_ordered_index_keys in strict_index_keys_compare_positions_and_bson_values

    assert(!ordered_keys_rule(Some(actual), Some(reordered), equal, true));
    assert(ordered_keys_rule(Some(actual), Some(actual), equal, true));
    assert(!ordered_keys_rule(Some(actual), Some(shorter), equal, true));
    assert(ordered_keys_rule(Some(empty), Some(empty), equal, true));
    assert(!ordered_keys_rule(Some(empty), None, equal, true));
    assert(!ordered_keys_rule(None, Some(empty), equal, true));
    assert(!ordered_keys_rule(None, None, equal, true));
}

pub fn check_strict_index_selection() {
    let observe = |query: (usize, IndexProbe)| -> (present: bool)
        ensures present == (query.0 < 2)
    { query.0 < 2 };
    let collations: [(Option<&str>, bool); 3] =
        [(Some("_ID_"), true), (None, true), (Some("_id_"), true)];
    let rows: &[(Option<&str>, bool)] = &collations;
    let result = strict_index(rows, observe);
    proof {
        reveal_strlit("_ID_");
        reveal_strlit("_id_");
    }
    assert(!collation_free(rows@, 3)) by {
        assert(rows@[2] == (Some("_id_"), true));
    };
    assert(result == Err("Query collection has an unreviewed default collation")); // checks strict_index_rule as strict-index-selection with check_strict_index_selection in strict_index_matches_raw_names_and_checks_global_collation

    let ghost one = seq![(Some("_ID_"), true)];
    let ghost two = seq![(Some("_ID_"), true), (None, true)];
    assert(collation_free(one, 1));
    assert(collation_free(two, 2));
    assert(exact_candidate(observe, 0));
    assert(unique_candidate(observe, 1, Some(0usize)));
    assert(candidate(observe, 0) && candidate(observe, 1));
    assert forall |i: usize| !(#[trigger] unique_candidate(observe, 2, Some(i))) by {
        if i == 0 {
            assert(candidate(observe, 1));
        } else {
            assert(candidate(observe, 0));
        }
    };
    assert(strict_index_rule(seq![], observe, Ok(true)));
    assert(!strict_index_rule(seq![], observe, Ok(false)));
    assert(strict_index_rule(one, observe, Ok(false)));
    assert(!strict_index_rule(one, observe, Ok(true)));
    assert(strict_index_rule(two, observe, Err("Query index key or option drift")));
    assert(!strict_index_rule(two, observe, Ok(false)));
    assert(strict_index_rule(rows@, observe, Err("Query collection has an unreviewed default collation")));
    assert(!strict_index_rule(rows@, observe, Ok(true)));
}

pub fn check_strict_index_options() {
    let equal = |field: (&str, i32)| -> (same: bool)
        ensures same == (field.1 == -7)
    { field.1 == -7 };
    let listed = |_name: &str| -> (present: bool) ensures !present { false };
    let expected: &[(&str, i32)] = &[("key", 8), ("hidden", -7)];
    let observed: &[&str] = &["v", "ns", "extra"];
    let result = index_options(expected, observed, equal, listed);

    proof {
        reveal_strlit("key");
        reveal_strlit("hidden");
        reveal_strlit("v");
        reveal_strlit("ns");
        reveal_strlit("extra");
        reveal_strlit("NS");
    }
    assert(observed@[2]@ == "extra"@);
    assert(!observes_yes(listed, observed@[2]));
    assert(!observed_options_known(observed@, 3, listed));
    assert(!result); // checks index_options_rule as strict-index-options with check_strict_index_options in strict_index_requires_listed_options_and_only_ignores_v_and_ns_extras

    assert(index_options_rule(seq![("key", 8i32), ("hidden", -7i32)], seq!["ns", "v"], equal, listed, true));
    assert(!index_options_rule(seq![("key", 8i32), ("hidden", 7i32)], seq!["v"], equal, listed, true));
    assert(!index_options_rule(seq![("ns", 8i32)], seq![], equal, listed, true)) by {
        assert(seq![("ns", 8i32)][0] == ("ns", 8i32));
    };
    assert(!index_options_rule(seq![("v", 8i32)], seq![], equal, listed, true)) by {
        assert(seq![("v", 8i32)][0] == ("v", 8i32));
    };
    assert(!index_options_rule(seq![("hidden", -7i32)], seq!["NS"], equal, listed, true)) by {
        assert(seq!["NS"][0] == "NS");
    };
    assert(!index_options_rule(expected@, observed@, equal, listed, true));
}


    pub fn check_inventory_reply() {
        let absent = inventory_reply::<u32>(Err(Some(26)));
        let refused = inventory_reply::<u32>(Err(Some(27)));
        let preserved = inventory_reply(Ok(73u32));
        assert(absent == Ok(None) && refused == Err("Query index inventory unavailable") && preserved == Ok(Some(73u32))); // checks inventory_reply_rule as index-inventory-reply with check_inventory_reply in topology_query::index_inventory_preserves_command_and_missing_namespace
        assert(!inventory_reply_rule::<u32>(Err(None), Ok(None)));
    }

    pub fn check_refusal_does_not_require_cursor_callback() {
        let unreadable = || -> (batch: Option<Vec<Option<u32>>>) requires false { None };
        let result = read_entries(Some(Some(7i64)), unreadable);
        assert(entries_view(result) == Err("Query index inventory exceeds bound"));
    }

    pub fn check_collation_does_not_require_probes() {
        let unavailable = |_request: (usize, IndexProbe)| -> (result: bool) requires false { false };
        let fields = [(Some("_id_"), true)];
        let result = strict_index(&fields, unavailable);
        proof {
            reveal_strlit("_id_");
            assert(!collation_free(fields@, fields.len() as int)) by {
                assert(fields@[0] == (Some("_id_"), true));
            }
        }
        assert(result == Err("Query collection has an unreviewed default collation"));
    }

    pub fn check_pending_index() {
        let missing = pending_index(Ok(true), 73u32);
        let existing = pending_index(Ok(false), 73u32);
        let drift = pending_index(Err("Query index key or option drift"), 73u32);
        assert(missing == Ok(Some(73u32)) && existing == Ok(None) && drift == Err("Query index key or option drift")); // checks pending_index_rule as pending-index with check_pending_index in strict_indexes_preserve_key_order_and_options
        assert(!pending_index_rule(Ok(true), 73u32, Ok(Some(74u32))));
    }

    pub fn check_list_indexes_plan() {
        let plan = list_indexes_plan("fixture");
        proof {
            reveal_strlit("listIndexes");
            reveal_strlit("fixture");
        }
        assert(plan.command@ == "listIndexes"@ && plan.collection@ == "fixture"@ && plan.batch_size == 64 && plan.max_time_ms == 5000); // checks list_indexes_rule as list-indexes-plan with check_list_indexes_plan in topology_query::index_inventory_preserves_command_and_missing_namespace
    }

pub fn check_required_index_inventory(value: u64) {
    let present = cma_kit_mongo::index_inventory::required_index_inventory(Some(value));
    let missing = cma_kit_mongo::index_inventory::required_index_inventory(None::<u64>);
    assert(present == Ok(value) && missing == Err("Query index inventory unavailable")); // checks required_index_inventory_rule as index-inventory-required with check_required_index_inventory in topology_query::index_inventory_observes_before_decoding
}

}
