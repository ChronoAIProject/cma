use cma_core_store::retirement_parent_row::*;
use vstd::prelude::*;

verus! {

fn present_status() -> (out: Option<u8>)
    ensures out == Some(4),
{
    Some(4)
}

fn decoded_status(value: u8) -> (out: Result<u8, u8>)
    ensures out == if value == 4 { Ok(9) } else { Err(11) },
{
    if value == 4 { Ok(9) } else { Err(11) }
}

fn revision() -> (out: Result<i64, u8>)
    ensures out == Ok(21),
{
    Ok(21)
}

fn stored_lease() -> (out: RetirementParentLease<u8>)
    ensures out == RetirementParentLease::Stored(5),
{
    RetirementParentLease::Stored(5)
}

fn decoded_lease(value: u8) -> (out: Result<u8, u8>)
    ensures out == if value == 5 { Ok(7) } else { Err(12) },
{
    if value == 5 { Ok(7) } else { Err(12) }
}

pub fn parent_reads_in_order() {
    let kept = decode_retirement_parent_row(
        Ok(3u8), present_status, decoded_status, 10, revision, stored_lease, decoded_lease,
    );
    let absent = decode_retirement_parent_row(
        Ok(3u8), present_status, decoded_status, 10, revision,
        || -> (out: RetirementParentLease<u8>)
            ensures out == RetirementParentLease::Missing,
        { RetirementParentLease::Missing },
        decoded_lease,
    );
    let null = decode_retirement_parent_row(
        Ok(3u8), present_status, decoded_status, 10, revision,
        || -> (out: RetirementParentLease<u8>)
            ensures out == RetirementParentLease::Null,
        { RetirementParentLease::Null },
        decoded_lease,
    );
    let missing_status = decode_retirement_parent_row(
        Ok(3u8), || -> (out: Option<u8>) ensures out.is_none(), { None },
        decoded_status, 10, revision, stored_lease, decoded_lease,
    );
    let original = decode_retirement_parent_row(
        Err::<u8, _>(66), present_status, decoded_status, 10, revision, stored_lease, decoded_lease,
    );
    let bad_revision = decode_retirement_parent_row(
        Ok(3u8), present_status, decoded_status, 10,
        || -> (out: Result<i64, u8>) ensures out == Err(62), { Err(62) },
        stored_lease, decoded_lease,
    );
    let ghost exact = kept == Ok((3u8, 9, 21i64, Some(7)))
        && absent == Ok((3u8, 9, 21i64, None))
        && null == Ok((3u8, 9, 21i64, None))
        && missing_status == Err(10) && original == Err(66)
        && bad_revision == Err(62);
    assert(exact); // checks retirement_parent_row_result with retirement_parent_row_client::parent_reads_in_order in retirement_parent_row::parent_decode_stops_at_the_first_original_error
}


fn from_epoch(milliseconds: u64) -> (out: Option<u64>)
    ensures out == if milliseconds == 5 { Some(50) } else { None },
{
    if milliseconds == 5 { Some(50) } else { None }
}

fn elapsed(start: u64, amount: u64) -> (out: Option<u64>)
    ensures out == if start == 50 && amount == 7 { Some(57) } else { None },
{
    if start == 50 && amount == 7 { Some(57) } else { None }
}

pub fn clock_preserves_the_first_refusal() {
    let before = retirement_clock(-1, 7, from_epoch, elapsed);
    let base_overflow = retirement_clock(4, 7, from_epoch, elapsed);
    let elapsed_overflow = retirement_clock(5, 8, from_epoch, elapsed);
    let exact_time = retirement_clock(5, 7, from_epoch, elapsed);
    let ghost exact = before == Err(RetirementTimeRefusal::BeforeEpoch)
        && base_overflow == Err(RetirementTimeRefusal::Overflow)
        && elapsed_overflow == Err(RetirementTimeRefusal::Overflow) && exact_time == Ok(57);
    assert(exact); // checks retirement_clock_result with retirement_parent_row_client::clock_preserves_the_first_refusal in retirement_parent_row::clock_keeps_both_checked_additions_and_original_error
}

}
