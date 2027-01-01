verus! {

pub open spec fn booking_day_check_rule(
    units: u64, expected_units: u64, booked_at: u64, stored_owner_day: u64,
    result: Option<BookingDayCheck>,
) -> bool {
    match result {
        Some(check) => units == expected_units
            && check.booked_at == booked_at && check.stored_owner_day == stored_owner_day,
        None => units != expected_units,
    }
}

pub open spec fn attributed_booking_rule(
    check: &BookingDayCheck, attributed_owner_day: Option<u64>, last_usage_at: u64, result: bool,
) -> bool {
    result <==> attributed_owner_day == Some(check.stored_owner_day)
        && check.booked_at >= last_usage_at
}

}
