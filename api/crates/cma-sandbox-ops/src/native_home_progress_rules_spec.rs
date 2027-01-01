use crate::runtime_authority_rules::same_runtime_authority_fields;

verus! {

pub open spec fn native_home_sandbox_matches_rule(home: &str, sandbox: &str, allowed: bool) -> bool {
    allowed <==> home@ == sandbox@
}

pub open spec fn native_home_canary_matches_rule(
    image: Option<&[AuthorityField]>, pool: Option<(bool, &[AuthorityField])>, allowed: bool,
) -> bool {
    allowed <==> (image is None || (pool is Some && pool.unwrap().0
        && same_runtime_authority_fields(image.unwrap(), pool.unwrap().1)))
}

pub open spec fn native_home_reservation_rule<Pool>(
    reservation: Option<(&Pool, bool, bool)>, result: Result<&Pool, NativeHomeReservationError>,
) -> bool {
    &&& (result == Err(NativeHomeReservationError::Missing) <==> reservation is None)
    &&& (result == Err(NativeHomeReservationError::Retiring) <==>
        (reservation is Some && (reservation.unwrap().1 || reservation.unwrap().2)))
    &&& (result is Ok <==> (reservation is Some && !reservation.unwrap().1 && !reservation.unwrap().2))
    &&& (result is Ok ==> result.unwrap() == reservation.unwrap().0)
}

pub open spec fn native_home_claim_rule<Claim>(
    claim: Option<(Claim, bool)>, action: NativeHomeClaim<Claim>,
) -> bool {
    &&& (action is Create <==> claim is None)
    &&& (action is Observe <==> claim is Some && !claim.unwrap().1)
    &&& (action is Adopt <==> claim is Some && claim.unwrap().1)
    &&& (action matches NativeHomeClaim::Observe(original) ==> original == claim.unwrap().0)
    &&& (action matches NativeHomeClaim::Adopt(original) ==> original == claim.unwrap().0)
}

pub open spec fn native_home_assigned_claim_rule<Claim>(
    claim: (Claim, bool), result: Option<Claim>,
) -> bool {
    &&& (result is Some <==> claim.1)
    &&& (result is Some ==> result.unwrap() == claim.0)
}

pub open spec fn native_home_claim_name_rule<'a>(
    allocation: &'a str, cold_create: bool, name: Option<&'a str>,
) -> bool {
    &&& (name is Some <==> cold_create)
    &&& (name is Some ==> name.unwrap() == allocation)
}

pub open spec fn native_home_assignment_event_rule<'a, Claim>(
    observed: Option<(&'a Claim, bool, bool)>, prior_name: Option<&str>, result: Option<&'a Claim>,
) -> bool {
    &&& (result is Some <==> prior_name is None && observed is Some
        && observed.unwrap().1 && observed.unwrap().2)
    &&& (result is Some ==> result.unwrap() == observed.unwrap().0)
}

pub open spec fn native_home_read_due_rule(remaining_ns: Option<u128>, result: bool) -> bool {
    result <==> remaining_ns is Some && remaining_ns.unwrap() > 0
}

pub open spec fn native_home_wait_rule(
    initial_create: bool, interval: u64, result: NativeHomeWait,
) -> bool {
    &&& (result == NativeHomeWait::AfterResponse(250) <==> initial_create)
    &&& (result is FromStart <==> !initial_create)
    &&& (result matches NativeHomeWait::FromStart { delay_ms, next_ms } ==>
        delay_ms == interval && next_ms <= 2_000 && next_ms as int <= 2 * interval as int
        && (next_ms == 2_000 || next_ms as int == 2 * interval as int))
}

pub open spec fn native_home_cleanup_target_rule<Pool>(
    reservation: Option<(&Pool, bool)>, result: Option<&Pool>,
) -> bool {
    &&& (result is Some <==> reservation is Some && !reservation.unwrap().1)
    &&& (result is Some ==> result.unwrap() == reservation.unwrap().0)
}

pub open spec fn native_home_cleanup_committed_rule(
    retained: Option<&[AuthorityField]>, planned: &[AuthorityField], result: bool,
) -> bool {
    result <==> retained is Some && same_runtime_authority_fields(retained.unwrap(), planned)
}


pub open spec fn home_progress_admission_rule(
    released: bool, native: Option<(bool, bool)>, result: Result<(), HomeProgressRefusal>,
) -> bool {
    let retiring = native is Some && (native.unwrap().0 || native.unwrap().1);
    &&& (result == Err(HomeProgressRefusal::Released) <==> released)
    &&& (result == Err(HomeProgressRefusal::NativeRetiring) <==> !released && retiring)
    &&& (result == Ok(()) <==> !released && !retiring)
}

pub open spec fn home_progress_effect_rule<Attachment>(
    attachment: Option<Attachment>, native: bool, effect: HomeProgressEffect<Attachment>,
) -> bool {
    &&& (effect is Verify <==> attachment is Some)
    &&& (effect matches HomeProgressEffect::Verify(value) ==> value == attachment.unwrap())
    &&& (effect is AdvanceNative <==> attachment is None && native)
    &&& (effect is Prepare <==> attachment is None && !native)
}

pub open spec fn home_release_effect_rule(
    released: bool, native_cleaned: Option<bool>, effect: HomeReleaseEffect,
) -> bool {
    &&& (effect is Complete <==> released)
    &&& (effect is CleanupPending <==> !released && native_cleaned == Some(false))
    &&& (effect is Remove <==> !released && native_cleaned != Some(false))
}

}
