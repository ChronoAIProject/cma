use cma_core_store::stored_value::rules::*;
use vstd::prelude::*;

verus! {

pub fn an_unreadable_value_is_no_missing_one() {
    let missing = stored_value(false, false, StoredNull::IsMalformed, None::<u8>);
    let present = stored_value(true, false, StoredNull::IsMalformed, Some(7u8));
    let unreadable = stored_value(true, false, StoredNull::IsAbsent, None::<u8>);
    let empty = stored_value(true, true, StoredNull::IsAbsent, None::<u8>);
    let null = stored_value(true, true, StoredNull::IsMalformed, None::<u8>);
    assert(missing is Absent && present == StoredValue::Present(7u8) && unreadable is Malformed && empty is Absent && null is Malformed); // checks stored_value_rule with stored_value_client::an_unreadable_value_is_no_missing_one in stored_value::an_unreadable_value_is_no_missing_one
}

pub fn a_malformed_value_refuses(refused: u8) {
    let missing = readable(StoredValue::<u16>::Absent, refused);
    let present = readable(StoredValue::Present(7u16), refused);
    let malformed = readable(StoredValue::<u16>::Malformed, refused);
    assert(missing == Ok::<Option<u16>, u8>(None) && present == Ok::<Option<u16>, u8>(Some(7u16)) && malformed == Err::<Option<u16>, u8>(refused)); // checks readable_value_rule with stored_value_client::a_malformed_value_refuses in stored_value::a_malformed_value_refuses
}

} // verus!
