use cma_core_store::retirement_parent_row::{decode_retirement_parent_row, RetirementParentLease};

#[test]
fn parent_decode_stops_at_the_first_original_error() {
    let good = || Some("retiring");
    let decode_status = |status| {
        if status == "retiring" {
            Ok(status)
        } else {
            Err(2)
        }
    };
    let decode_lease = |lease| if lease == "lease" { Ok(lease) } else { Err(4) };
    let success = decode_retirement_parent_row(
        Ok("actual parent"),
        good,
        decode_status,
        1,
        || Ok(9),
        || RetirementParentLease::Stored("lease"),
        decode_lease,
    );
    assert_eq!(success, Ok(("actual parent", "retiring", 9, Some("lease"))));
    for lease in [RetirementParentLease::Missing, RetirementParentLease::Null] {
        assert_eq!(
            decode_retirement_parent_row(
                Ok("parent"),
                good,
                decode_status,
                1,
                || Ok(9),
                || lease,
                |_: &str| -> Result<&str, u8> { panic!("an absent lease must not be decoded") }
            ),
            Ok(("parent", "retiring", 9, None))
        );
    }
    assert_eq!(
        decode_retirement_parent_row(
            Err::<&str, _>(5),
            || panic!("status must follow the aggregate"),
            decode_status,
            1,
            || Ok(9),
            || RetirementParentLease::Stored("lease"),
            decode_lease,
        ),
        Err(5)
    );
    assert_eq!(
        decode_retirement_parent_row(
            Ok("parent"),
            || None,
            decode_status,
            1,
            || panic!("revision must follow status"),
            || RetirementParentLease::Stored("lease"),
            decode_lease,
        ),
        Err(1)
    );
    assert_eq!(
        decode_retirement_parent_row(
            Ok("parent"),
            || Some("bad"),
            decode_status,
            1,
            || panic!("bad status must prevent revision"),
            || RetirementParentLease::Stored("lease"),
            decode_lease,
        ),
        Err(2)
    );
    assert_eq!(
        decode_retirement_parent_row(
            Ok("parent"),
            good,
            decode_status,
            1,
            || Err(3),
            || panic!("lease must follow revision"),
            decode_lease,
        ),
        Err(3)
    );
    assert_eq!(
        decode_retirement_parent_row(
            Ok("parent"),
            good,
            decode_status,
            1,
            || Ok(9),
            || RetirementParentLease::Stored("bad"),
            decode_lease,
        ),
        Err(4)
    );
}

#[test]
fn clock_keeps_both_checked_additions_and_original_error() {
    use cma_core_store::retirement_parent_row::{retirement_clock, RetirementTimeRefusal};
    assert_eq!(
        retirement_clock(-1, 7u64, |_| panic!("before epoch"), u64::checked_add),
        Err(RetirementTimeRefusal::BeforeEpoch)
    );
    assert_eq!(
        retirement_clock(
            1,
            7u64,
            |_| None::<u64>,
            |_, _| panic!("base calculation refused")
        ),
        Err(RetirementTimeRefusal::Overflow)
    );
    assert_eq!(
        retirement_clock(1, 7u64, |_| Some(u64::MAX), u64::checked_add),
        Err(RetirementTimeRefusal::Overflow)
    );
    assert_eq!(retirement_clock(14, 7u64, Some, u64::checked_add), Ok(21));
}
