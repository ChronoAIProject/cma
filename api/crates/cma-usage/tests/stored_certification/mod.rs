use cma_usage::budget::{
    stored_applied::applied_booking_holds,
    stored_terminal::{
        conflict_holds, conservative_booking_holds, v2_conflict_holds, ConservativeBooking,
        DebitSource, StoredDebit,
    },
    BudgetPolicy, TurnReservation,
};

fn reservation(settled: bool, observed: u64) -> TurnReservation {
    let mut reservation = TurnReservation::new(
        BudgetPolicy {
            owner_day_limit: 1000,
            turn_limit: 100,
            max_calls_per_turn: 4,
            day_timezone: "UTC".into(),
            input_token_units: 1,
            output_token_units: 1,
            max_unobserved_units: 1,
            usage_timeout_seconds: 30,
        },
        86400,
    );
    reservation.reserved_units = 100;
    reservation.observed = observed;
    reservation.settled = settled;
    reservation
}

const DEBIT: StoredDebit = StoredDebit {
    source: DebitSource::Conservative,
    units: 100,
    at: 86400,
    owner_day: 1,
};

#[test]
fn an_applied_correction_needs_its_plan_its_day_and_its_difference() {
    let mut final_usage = reservation(true, 30);
    final_usage.final_usage_known = true;
    final_usage.final_model_calls = Some(2);
    let holds = |calls, correction, day| {
        applied_booking_holds(
            &final_usage,
            30,
            calls,
            DEBIT,
            correction,
            |debit, units| {
                assert_eq!((debit.units, debit.owner_day, units), (100, 1, 100));
                day
            },
        )
    };
    assert!(holds(2, -70, true));
    assert!(!holds(2, -70, false));
    assert!(!holds(2, 70, true));
    assert!(!holds(1, -70, true));
    assert!(!applied_booking_holds(
        &final_usage,
        30,
        1,
        DEBIT,
        -70,
        |_, _| panic!("the day is asked for only behind a booking plan"),
    ));
}

#[test]
fn a_conservative_booking_needs_its_day_and_its_coverage() {
    let booking = |observed_units| ConservativeBooking {
        debit: DEBIT,
        expected_units: 90,
        observed_units,
    };
    let day = |answer| {
        move |debit: StoredDebit, units| {
            assert_eq!((debit.units, units), (100, 90));
            answer
        }
    };
    assert!(conservative_booking_holds(&booking(100), day(true)));
    assert!(!conservative_booking_holds(&booking(100), day(false)));
    assert!(!conservative_booking_holds(&booking(101), day(true)));
}

#[test]
fn a_conflict_holds_unbooked_before_settlement_and_booked_after_it() {
    let open = reservation(false, 40);
    let settled = reservation(true, 40);
    let unread = |_: StoredDebit, _: u64| -> bool { panic!("no booking is checked here") };
    assert!(conflict_holds(&open, 30, None, unread));
    assert!(!conflict_holds(&open, 30, Some(DEBIT), unread));
    assert!(!conflict_holds(&settled, 30, None, unread));
    assert!(!conflict_holds(&settled, 40, Some(DEBIT), unread));
    assert!(conflict_holds(&settled, 30, Some(DEBIT), |_, _| true));
    assert!(!conflict_holds(&settled, 30, Some(DEBIT), |_, _| false));
}

#[test]
fn a_version_two_conflict_also_needs_its_budget_and_its_receipt() {
    let settled = reservation(true, 40);
    let holds = |reservation: &TurnReservation, units: Option<u64>, day| {
        v2_conflict_holds(reservation, || units, Some(DEBIT), |_, _| day)
    };
    assert!(holds(&settled, Some(30), true));
    assert!(!holds(&settled, Some(30), false));
    assert!(!holds(&settled, Some(40), true));
    assert!(!holds(&settled, None, true));
    assert!(!v2_conflict_holds(
        &reservation(true, 101),
        || panic!("the receipt is read only within the reservation"),
        Some(DEBIT),
        |_, _| true,
    ));
}
