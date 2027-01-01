use cma_conversation_service::observation_cache_admission_rules::*;
use vstd::prelude::*;

verus! {

pub fn observation_readiness_preserves_the_reached_second_read() {
    let no_second = observation_readiness(false, None);
    let inspect = observation_readiness(true, None);
    let ready = observation_readiness(true, Some(true));
    let store_refused = observation_readiness(true, Some(false));
    let held = observation_readiness(false, Some(true));
    assert(no_second is Refused && inspect is InspectSecond && ready is Available && store_refused is Refused && held is Refused); // checks observation_readiness_rule with observation_cache_admission_rules_client::observation_readiness_preserves_the_reached_second_read in observation_cache_admission_rules::observation_readiness_preserves_the_reached_second_read
}

pub fn observation_page_cache_applies_both_limits_and_the_lease_and_store() {
    let inspect = observation_page_admission(4194304, 4194304, 201, None, None);
    let inspect_store = observation_page_admission(4194304, 4194304, 201, Some(true), None);
    let insert = observation_page_admission(4194304, 4194304, 201, Some(true), Some(true));
    let expired = observation_page_admission(8, 4194304, 1, Some(false), Some(true));
    let unavailable = observation_page_admission(8, 4194304, 1, Some(true), Some(false));
    let too_many = observation_page_admission(8, 4194304, 202, Some(true), Some(true));
    let too_large = observation_page_admission(4194305, 4194304, 1, Some(true), Some(true));
    assert(inspect is InspectLease && inspect_store is InspectStore && insert is Insert && expired is Skip && unavailable is Skip && too_many is Skip && too_large is Skip); // checks observation_page_admission_rule with observation_cache_admission_rules_client::observation_page_cache_applies_both_limits_and_the_lease_and_store in observation_cache_admission_rules::observation_page_cache_applies_both_limits_and_the_lease_and_store
}

pub fn observation_window_cache_checks_weight_before_custody() {
    let oversize = observation_window_admission(4194305, 4194304, None, None);
    let lease = observation_window_admission(4194304, 4194304, None, None);
    let ended = observation_window_admission(8, 4194304, Some(false), Some(true));
    let store = observation_window_admission(4194304, 4194304, Some(true), None);
    let outage = observation_window_admission(8, 4194304, Some(true), Some(false));
    let admitted = observation_window_admission(4194304, 4194304, Some(true), Some(true));
    assert(oversize is Skip && lease is InspectLease && ended is Skip && store is InspectStore && outage is Skip && admitted is Insert); // checks observation_window_admission_rule with observation_cache_admission_rules_client::observation_window_cache_checks_weight_before_custody in observation_cache_admission_rules::observation_window_cache_checks_weight_before_custody
}

pub fn observation_memo_cache_checks_custody_before_encoding() {
    let ended = observation_memo_admission(false, None, None, 4194304);
    let store = observation_memo_admission(true, None, None, 4194304);
    let outage = observation_memo_admission(true, Some(false), None, 4194304);
    let encode = observation_memo_admission(true, Some(true), None, 4194304);
    let oversize = observation_memo_admission(true, Some(true), Some(4194305), 4194304);
    let admitted = observation_memo_admission(true, Some(true), Some(4194304), 4194304);
    assert(ended is Skip && store is InspectStore && outage is Skip && encode is Encode && oversize is Skip && admitted is Insert); // checks observation_memo_admission_rule with observation_cache_admission_rules_client::observation_memo_cache_checks_custody_before_encoding in observation_cache_admission_rules::observation_memo_cache_checks_custody_before_encoding
}

pub fn observation_page_reads_the_original_key_and_preserves_the_hit() {
    let first: [u8; 2] = [4, 9];
    let key: &[u8] = &first;
    let pending = observation_page_read::<u64>(Some(key), None);
    let hit = observation_page_read(Some(key), Some(Some(83u64)));
    let miss = observation_page_read::<u64>(Some(key), Some(None));
    let generation_absent = observation_page_read(None, Some(Some(51u64)));
    assert(pending matches ObservationPageRead::Lookup(bytes) && bytes@ == key@);
    assert(hit matches ObservationPageRead::Cached(page) && page == 83);
    assert(miss is Load && generation_absent is Load); // checks observation_page_read_rule with observation_cache_admission_rules_client::observation_page_reads_the_original_key_and_preserves_the_hit in observation_cache_admission_rules::observation_page_reads_the_original_key_and_preserves_the_hit
}

pub proof fn one_observation_encoding_answer<'a, Row: 'a, Error, F: Fn(&'a Row) -> Result<usize, Error>>(
    rows: &'a [Row], encode: F, index: int, a: Result<usize, Error>, b: Result<usize, Error>,
)
    requires
        source_page_weight_answers(rows, encode),
        0 <= index < rows.len(),
        encode.ensures((&rows@[index],), a),
        encode.ensures((&rows@[index],), b),
    ensures a == b,
{
}

pub fn observation_page_counts_every_entry_and_returns_the_first_error() {
    let good_array: [usize; 3] = [4, 9, 2];
    let bad_array: [usize; 3] = [4, 11, 15];
    let good: &[usize] = &good_array;
    let bad: &[usize] = &bad_array;
    let encode = |entry: &usize| -> (answer: Result<usize, usize>)
        ensures answer == if *entry > 10 { Err(*entry) } else { Ok(*entry) },
    { if *entry > 10 { Err(*entry) } else { Ok(*entry) } };
    let overflow = |_: usize, _: usize| {};
    assert(good@ =~= seq![4usize, 9, 2]);
    assert(bad@ =~= seq![4usize, 11, 15]);
    assert forall |i: int| 0 <= i < good.len()
        implies encode.ensures((&good@[i],), encoded_reply(&good@[i], encode)) by {
        assert(i == 0 || i == 1 || i == 2);
        assert(encode.ensures((&good@[i],), Ok(good@[i])));
    }
    assert forall |i: int| 0 <= i < bad.len()
        implies encode.ensures((&bad@[i],), encoded_reply(&bad@[i], encode)) by {
        assert(i == 0 || i == 1 || i == 2);
        assert(encode.ensures((&bad@[i],), if bad@[i] > 10 { Err(bad@[i]) } else { Ok(bad@[i]) }));
    }
    let total = source_page_weight(good, encode, overflow);
    let error = source_page_weight(bad, encode, overflow);
    assert(encoded_reply(&good@[0], encode) == Ok(4));
    assert(encoded_reply(&good@[1], encode) == Ok(9));
    assert(encoded_reply(&good@[2], encode) == Ok(2));
    assert(encoded_reply(&bad@[0], encode) == Ok(4));
    assert(encoded_reply(&bad@[1], encode) == Err(11));
    reveal_with_fuel(encoded_prefix_weight, 4);
    assert(encoded_prefix_weight(good, encode, 3) == 15);
    if let Err(value) = error {
        proof {
            let index = choose |i: int| source_page_first_encoding_error(bad, encode, i, &value);
            if index > 1 {
                assert(encoded_reply(&bad@[1], encode) is Ok);
            }
            assert(index == 1);
        }
    }
    assert(total == Ok(15) && error == Err(11)); // checks source_page_weight_rule with observation_cache_admission_rules_client::observation_page_counts_every_entry_and_returns_the_first_error in observation_cache_admission_rules::observation_page_counts_every_entry_and_returns_the_first_error
}


pub fn observation_fold_key_preserves_tag_name_and_the_complete_fingerprint() {
    let name = [b'c', b'a'];
    let fingerprint = [9u8; 32];
    let key = observation_fold_memo_key(&name, &fingerprint);
    assert(key@.len() == 35 && key@[0] == 3 && key@[1] == 99 && key@[2] == 97 && key@[3] == 9 && key@[34] == 9); // checks observation_fold_memo_key_rule with observation_cache_admission_rules_client::observation_fold_key_preserves_tag_name_and_the_complete_fingerprint in observation_cache_admission_rules::observation_fold_key_preserves_tag_name_and_the_complete_fingerprint
}

pub fn observation_fold_memo_records_only_the_original_returned_value_and_weight() {
    let keep = observation_fold_memo_update::<u64>(None);
    let changed = observation_fold_memo_update(Some((71u64, 29)));
    assert(keep is Keep && (changed matches ObservationFoldMemo::Record(value, weight) && value == 71 && weight == 29)); // checks observation_fold_memo_update_rule with observation_cache_admission_rules_client::observation_fold_memo_records_only_the_original_returned_value_and_weight in observation_cache_admission_rules::observation_fold_memo_records_only_the_original_returned_value_and_weight
}

}
