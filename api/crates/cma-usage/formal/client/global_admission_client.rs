use cma_usage::admission::{AdmissionCause, AdmissionCeilings, ExistingReserve};
use cma_usage::fresh_admission_rules::FreshHomeCapacity;
use cma_usage::global_admission_rules::*;
use cma_usage::home_room_rules::HomeActivation;
use vstd::prelude::*;

verus! {

fn check_global_activation_read() {
    let triggered = global_activation_read(HomeAdmissionOrigin::Trigger, FreshHomeCapacity::Unlimited);
    let manual = global_activation_read(HomeAdmissionOrigin::Manual, FreshHomeCapacity::Unlimited);
    let unreadable = global_activation_read(HomeAdmissionOrigin::Lifecycle, FreshHomeCapacity::Unreadable);
    assert(triggered); // checks global_activation_read_rule as global_activation_read with check_global_activation_read in global_admission::activation_read_preserves_the_unlimited_trigger_exception
    assert(!manual && unreadable);
}

fn check_global_activation() {
    let absent = global_activation::<u64>(HomeActivation::Unreadable);
    let inactive = global_activation::<u64>(HomeActivation::Readable(false));
    let active = global_activation::<u64>(HomeActivation::Readable(true));
    let driver = global_activation(HomeActivation::Driver(17u64));
    assert(absent is Refuse); // checks global_activation_rule as global_activation with check_global_activation in global_admission::activation_keeps_refusal_legacy_and_driver_distinct
    assert(inactive is Legacy && active is Enforce);
    assert(driver matches GlobalActivation::Driver(error) && error == 17);
}

fn check_global_legacy_limit() {
    let unlimited = global_legacy_limit(0);
    let limited = global_legacy_limit(1);
    assert(unlimited is None); // checks global_legacy_limit_rule as global_legacy_limit with check_global_legacy_limit in global_admission::zero_legacy_limit_skips_the_count
    assert(limited == Some(1));
}

fn check_global_admission_policy() {
    let missing = Err(());
    let settings = Ok(AdmissionCeilings {
        registrations: None, retained_homes: Some(4), active_sessions: None,
        owner_active_sessions: None,
        existing_reserve: ExistingReserve { retained_homes: Some(1), active_sessions: None },
    });
    let fresh = global_admission_policy(AdmissionCause::Fresh, HomeAdmissionOrigin::Manual, false, GlobalReservationKind::Legacy, &missing);
    let bound = global_admission_policy(AdmissionCause::Continuation, HomeAdmissionOrigin::Manual, true, GlobalReservationKind::Legacy, &settings);
    let reused = global_admission_policy(AdmissionCause::Continuation, HomeAdmissionOrigin::Trigger, false, GlobalReservationKind::Reused, &missing);
    let legacy = global_admission_policy(AdmissionCause::Continuation, HomeAdmissionOrigin::Trigger, false, GlobalReservationKind::Legacy, &settings);
    assert(fresh is Refuse); // checks global_admission_policy_rule as global_admission_policy with check_global_admission_policy in global_admission::fresh_and_lifecycle_hold_while_continuations_can_fall_back
    assert(bound matches GlobalAdmissionPolicy::Operator(ceilings) && ceilings.retained_homes == Some(4));
    assert(reused is Deployment && legacy is Deployment);
}

fn check_global_admission_path() {
    let limited = Some((4, 2));
    let reserved = global_admission_path(limited, GlobalReservationKind::Reserved);
    let reused = global_admission_path(limited, GlobalReservationKind::Reused);
    let legacy = global_admission_path(limited, GlobalReservationKind::Legacy);
    let unlimited = global_admission_path(None, GlobalReservationKind::Reserved);
    let skipped = global_admission_path(None, GlobalReservationKind::Legacy);
    assert(reserved matches GlobalAdmissionPath::Count {limit, reserve, fence} && limit == 4 && reserve == 2 && fence is CompleteBeforeCount); // checks global_admission_path_rule as global_admission_path with check_global_admission_path in global_admission::reservation_kind_selects_the_order_of_fence_and_count
    assert(reused matches GlobalAdmissionPath::Count {fence, ..} && fence is CompleteAfterCount);
    assert(legacy matches GlobalAdmissionPath::Count {fence, ..} && fence is AfterCount);
    assert(unlimited is CompleteWithoutCount && skipped is Skip);
}

fn check_global_public_cohort_read() {
    let bound = global_public_cohort_read(4, true);
    let unbound = global_public_cohort_read(4, false);
    let none = global_public_cohort_read(0, false);
    assert(!bound); // checks global_public_cohort_read_rule as global_public_cohort_read with check_global_public_cohort_read in global_admission::bound_and_zero_reserve_skip_cohort_reads
    assert(unbound && !none);
}

fn check_global_pending_read() {
    let legacy = global_pending_read(AdmissionCause::Continuation, HomeAdmissionOrigin::Trigger, false, GlobalReservationKind::Legacy);
    let reserved = global_pending_read(AdmissionCause::Continuation, HomeAdmissionOrigin::Trigger, false, GlobalReservationKind::Reserved);
    let bound = global_pending_read(AdmissionCause::Continuation, HomeAdmissionOrigin::Manual, true, GlobalReservationKind::Legacy);
    let cause = global_pending_read(AdmissionCause::Fresh, HomeAdmissionOrigin::Manual, false, GlobalReservationKind::Legacy);
    assert(!legacy); // checks global_pending_read_rule as global_pending_read with check_global_pending_read in global_admission::pending_count_respects_admission_authority
    assert(reserved && bound && cause);
}

}
