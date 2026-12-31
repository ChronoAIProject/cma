use cma_core_store::sandbox_storage::event_append::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_event_batch() {
    let none = event_batch(0);
    let one = event_batch(1);
    let two = event_batch(2);
    let last = event_batch(usize::MAX);
    assert(none is Empty && one is One && two is Many && last is Many); // checks event_batch_rule with event_append_client::check_event_batch in event_append::a_batch_is_named_by_its_exact_length
}

pub fn check_event_sequence() {
    let next = event_sequence(41, 1);
    let same = event_sequence(41, 0);
    let third = event_sequence(41, 2);
    let outside = event_sequence(u64::MAX, 1);
    assert(next == Some(42u64) && same == Some(41u64) && third == Some(43u64) && outside is None); // checks event_sequence_rule with event_append_client::check_event_sequence in event_append::every_event_takes_the_next_unbroken_sequence
}

pub fn check_duplicate_write() {
    let empty: [i32; 0] = [];
    let other = [112i32, 251i32];
    let taken = [112i32, 11_000i32];
    let none = duplicate_write_among(&empty);
    let different = duplicate_write_among(&other);
    let duplicate = duplicate_write_among(&taken);
    proof {
        assert(other@[0] == 112 && other@[1] == 251);
        assert(taken@[1] == 11_000);
    }
    assert(!none && !different && duplicate); // checks duplicate_write_rule with event_append_client::check_duplicate_write in event_append::only_code_11000_reports_a_taken_sequence
}

pub fn check_grant_event() {
    let revision = grant_event_admitted(GrantEvent::<u8, u16>::AccessRevised(7));
    let other = grant_event_admitted(GrantEvent::<u8, u16>::Other(9));
    assert(revision == Ok::<u8, GrantEvent<u8, u16>>(7) && other == Err::<u8, _>(GrantEvent::<u8, u16>::Other(9))); // checks grant_event_admitted_rule with event_append_client::check_grant_event in event_append::only_an_access_revision_uses_the_grant_append
}

}
