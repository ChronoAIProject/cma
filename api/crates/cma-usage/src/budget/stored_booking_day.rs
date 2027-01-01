#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stored_booking_day_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BookingDayCheck {
    pub booked_at: u64,
    pub stored_owner_day: u64,
}

/// Prepare the calendar lookup only for a debit of the expected amount.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    booking_day_check_rule(units, expected_units, booked_at, stored_owner_day, result),
))]
pub fn booking_day_check(
    units: u64,
    expected_units: u64,
    booked_at: u64,
    stored_owner_day: u64,
) -> Option<BookingDayCheck> {
    if units != expected_units {
        return None;
    }
    Some(BookingDayCheck {
        booked_at,
        stored_owner_day,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl BookingDayCheck {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        attributed_booking_rule(self, attributed_owner_day, last_usage_at, result),
    ))]
    pub fn matches(&self, attributed_owner_day: Option<u64>, last_usage_at: u64) -> bool {
        match attributed_owner_day {
            Some(day) => day == self.stored_owner_day && last_usage_at <= self.booked_at,
            None => false,
        }
    }
}
