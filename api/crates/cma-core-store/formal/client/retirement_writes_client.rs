use cma_core_store::sandbox_transactions::retirement_writes::rules::*;
use vstd::prelude::*;

verus! {
    pub fn a_checked_write_matches_exactly_one_row(other: u64)
        requires other != 1,
    {
        let one = retirement_write_result(WriteCheck::MatchedOne, 1, false);
        let none = retirement_write_result(WriteCheck::MatchedOne, other, true);
        let command = retirement_write_result(WriteCheck::MatchedOneCommand, other, true);
        let inserted = retirement_write_result(WriteCheck::MatchedOneOrUpserted, 0, true);
        let missing = retirement_write_result(WriteCheck::MatchedOneOrUpserted, other, false);
        let ghost applied = one is Applied && inserted is Applied;
        let ghost refused = none is Conflict && command is CommandConflict && missing is ProofMissing;
        assert(applied && refused); // checks retirement_write_result_rule with retirement_writes_client::a_checked_write_matches_exactly_one_row in retirement_writes::each_failed_check_keeps_its_error
    }

    pub fn only_an_old_server_gets_single_writes(code: i32)
        requires code != 59,
    {
        let old_driver = bulk_write_unsupported(BulkFailure::IncompatibleServer);
        let old_server = bulk_write_unsupported(BulkFailure::Command(59));
        let refused = bulk_write_unsupported(BulkFailure::Command(code));
        let other = bulk_write_unsupported(BulkFailure::Other);
        assert(old_driver && old_server && !refused && !other); // checks bulk_write_unsupported_rule with retirement_writes_client::only_an_old_server_gets_single_writes in retirement_writes::only_an_old_server_gets_the_writes_one_by_one
    }

    pub fn only_a_duplicate_key_gets_the_meaning_of_its_record(code: i32)
        requires code != 11_000,
    {
        let batch = RefusedWrite::InBatch { concern: false, first_code: Some(11_000) };
        let unsure = RefusedWrite::InBatch { concern: true, first_code: Some(11_000) };
        let coded = RefusedWrite::InBatch { concern: false, first_code: Some(code) };
        let debt = Some(WriteErrorClass::OutboxDebt);
        let outbox = retirement_write_failure(false, batch, debt);
        let event = retirement_write_failure(false, RefusedWrite::Single { duplicate_key: true }, Some(WriteErrorClass::SandboxEvent));
        let unknown = retirement_write_failure(true, batch, debt);
        let concern = retirement_write_failure(false, unsure, debt);
        let other = retirement_write_failure(false, coded, debt);
        let plain = retirement_write_failure(false, batch, Some(WriteErrorClass::Default));
        let ghost named = outbox is OutboxDebt && event is SequenceConflict;
        let ghost kept = unknown is Driver && concern is Driver && other is Driver && plain is Driver;
        assert(named && kept); // checks retirement_write_failure_rule with retirement_writes_client::only_a_duplicate_key_gets_the_meaning_of_its_record in retirement_writes::the_first_refused_write_of_a_batch_decides_its_error
    }

    pub fn every_refused_write_names_an_outbox_identity(own: &[FailedIndex<'_>], mixed: &[FailedIndex<'_>])
        requires
            own@.len() == 1, names_outbox_identity(own@[0]),
            mixed@.len() == 2, !names_outbox_identity(mixed@[1]),
    {
        let marked = outbox_identity_duplicate(false, false, own);
        let unknown = outbox_identity_duplicate(true, false, own);
        let concern = outbox_identity_duplicate(false, true, own);
        let other = outbox_identity_duplicate(false, false, mixed);
        assert(marked && !unknown && !concern && !other); // checks outbox_identity_duplicate_rule with retirement_writes_client::every_refused_write_names_an_outbox_identity in retirement_writes::only_the_two_outbox_identity_indexes_are_marked
    }

    pub fn the_lowest_write_keeps_its_own_code(low: usize, high: usize, code: i32, other: i32)
        requires low < high,
    {
        let last = [(high, other), (low, code)];
        let front = [(low, code), (high, other)];
        let behind = first_refused(&last);
        let before = first_refused(&front);
        let nothing = first_refused(&[]);
        let ghost same = behind == Some((low, code)) && before == Some((low, code));
        proof { assert(last@[0] == (high, other) && last@[1] == (low, code)); assert(front@[0] == (low, code) && front@[1] == (high, other)); }
        assert(same && nothing is None); // checks first_refused_rule with retirement_writes_client::the_lowest_write_keeps_its_own_code in retirement_writes::the_first_refused_write_of_a_batch_decides_its_error
    }

    pub fn a_text_is_found_at_its_first_place(message: &[u8], from: usize, text: &[u8], Ghost(first): Ghost<int>)
        requires first_text(message@, from as int, text@, first),
    {
        let place = text_place(message, from, text);
        assert(place is Some && place->0 == first); // checks text_place_rule with retirement_writes_client::a_text_is_found_at_its_first_place in retirement_writes::only_the_exact_part_of_a_message_names_an_index
    }

    pub fn a_named_index_is_never_missed(message: &[u8], Ghost(start): Ghost<int>, Ghost(end): Ghost<int>)
        requires names_index(message@, start, end),
    {
        let range = index_name_range(message);
        assert(range is Some && (range->0).0 == start && (range->0).1 == end); // checks index_name_range_rule with retirement_writes_client::a_named_index_is_never_missed in retirement_writes::only_the_exact_part_of_a_message_names_an_index
    }
}
