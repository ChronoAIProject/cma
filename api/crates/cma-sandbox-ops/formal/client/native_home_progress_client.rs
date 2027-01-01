use cma_sandbox_ops::native_home_progress_rules::*;
use cma_sandbox_ops::runtime_authority_rules::AuthorityField;
use vstd::prelude::*;

verus! {

pub fn check_native_home_sandbox_matches_rule(home: &str, sandbox: &str) {
    let allowed = native_home_sandbox_matches(home, sandbox);
    assert(allowed == (home@ == sandbox@)); // checks native_home_sandbox_matches_rule with check_native_home_sandbox_matches_rule in native_claim_cadence::native_home_sandbox_matches_rule
}

pub fn check_native_home_canary_matches_rule() {
    let equal = [AuthorityField::Number(7)];
    let changed = [AuthorityField::Number(8)];
    let exact = native_home_canary_matches(Some(&equal), Some((true, &equal)));
    let foreign = native_home_canary_matches(Some(&equal), Some((true, &changed)));
    let ordinary = native_home_canary_matches(None, None);
    let non_canary = native_home_canary_matches(Some(&equal), Some((false, &equal)));
    let missing = native_home_canary_matches(Some(&equal), None);
    assert(exact && !foreign && ordinary && !non_canary && !missing); // checks native_home_canary_matches_rule with check_native_home_canary_matches_rule in native_claim_cadence::native_home_canary_matches_rule
}

pub fn check_native_home_reservation_rule(pool: &u64) {
    let missing = native_home_reservation::<u64>(None);
    let ready = native_home_reservation(Some((pool, false, false)));
    let closed = native_home_reservation(Some((pool, true, false)));
    let planned = native_home_reservation(Some((pool, false, true)));
    assert(missing == Err(NativeHomeReservationError::Missing) && ready == Ok(pool) && closed == Err(NativeHomeReservationError::Retiring) && planned == Err(NativeHomeReservationError::Retiring)); // checks native_home_reservation_rule with check_native_home_reservation_rule in native_claim_cadence::native_home_reservation_rule
}

pub fn check_native_home_claim_rule() {
    let absent = native_home_claim::<u64>(None);
    let pending = native_home_claim(Some((7u64, false)));
    let assigned = native_home_claim(Some((9u64, true)));
    assert(absent == NativeHomeClaim::Create && pending == NativeHomeClaim::Observe(7) && assigned == NativeHomeClaim::Adopt(9)); // checks native_home_claim_rule with check_native_home_claim_rule in native_claim_cadence::native_home_claim_rule
}

pub fn check_native_home_assigned_claim_rule(value: u64) {
    let assigned = native_home_assigned_claim((value, true));
    let pending = native_home_assigned_claim((value, false));
    assert(assigned == Some(value) && pending == None); // checks native_home_assigned_claim_rule with check_native_home_assigned_claim_rule in native_claim_cadence::native_home_claim_rule
}

pub fn check_native_home_claim_name_rule(allocation: &str) {
    let named = native_home_claim_name(allocation, true);
    let ordinary = native_home_claim_name(allocation, false);
    assert(named == Some(allocation) && ordinary == None); // checks native_home_claim_name_rule with check_native_home_claim_name_rule in native_claim_cadence::native_home_claim_rule
}

pub fn check_native_home_assignment_event_rule(claim: &u64) {
    let first = native_home_assignment_event(Some((claim, true, true)), None);
    let repeated = native_home_assignment_event(Some((claim, true, true)), Some("prior"));
    let ordinary = native_home_assignment_event(Some((claim, true, false)), None);
    let pending = native_home_assignment_event(Some((claim, false, true)), None);
    let absent = native_home_assignment_event::<u64>(None, None);
    assert(first == Some(claim) && repeated == None && ordinary == None && pending == None && absent == None); // checks native_home_assignment_event_rule with check_native_home_assignment_event_rule in native_claim_cadence::native_home_claim_rule
}

pub fn check_native_home_read_due_rule() {
    let before = native_home_read_due(Some(1));
    let equal = native_home_read_due(Some(0));
    let after = native_home_read_due(None);
    assert(before && !equal && !after); // checks native_home_read_due_rule with check_native_home_read_due_rule in native_claim_cadence::native_home_observation_rules
}

pub fn check_native_home_wait_rule() {
    let initial = native_home_wait(true, 999);
    let increasing = native_home_wait(false, 999);
    let capped = native_home_wait(false, 1_001);
    assert(initial == NativeHomeWait::AfterResponse(250) && increasing == (NativeHomeWait::FromStart { delay_ms: 999, next_ms: 1_998 }) && capped == (NativeHomeWait::FromStart { delay_ms: 1_001, next_ms: 2_000 })); // checks native_home_wait_rule with check_native_home_wait_rule in native_claim_cadence::native_home_observation_rules
}

pub fn check_native_home_cleanup_target_rule(pool: &u64) {
    let unclean = native_home_cleanup_target(Some((pool, false)));
    let cleaned = native_home_cleanup_target(Some((pool, true)));
    let absent = native_home_cleanup_target::<u64>(None);
    assert(unclean == Some(pool) && cleaned == None && absent == None); // checks native_home_cleanup_target_rule with check_native_home_cleanup_target_rule in native_claim_cadence::native_home_cleanup_rules
}

pub fn check_native_home_cleanup_committed_rule() {
    let original = [AuthorityField::Number(7)];
    let changed = [AuthorityField::Number(8)];
    let exact = native_home_cleanup_committed(Some(&original), &original);
    let different = native_home_cleanup_committed(Some(&original), &changed);
    let missing = native_home_cleanup_committed(None, &original);
    assert(exact && !different && !missing); // checks native_home_cleanup_committed_rule with check_native_home_cleanup_committed_rule in native_claim_cadence::native_home_cleanup_rules
}

pub fn check_home_progress_admission_rule() {
    let both = home_progress_admission(true, Some((true, true)));
    let retired = home_progress_admission(false, Some((true, false)));
    let planned = home_progress_admission(false, Some((false, true)));
    let ready = home_progress_admission(false, Some((false, false)));
    assert(both == Err(HomeProgressRefusal::Released) && retired == Err(HomeProgressRefusal::NativeRetiring) && planned == Err(HomeProgressRefusal::NativeRetiring) && ready == Ok(())); // checks home_progress_admission_rule with check_home_progress_admission_rule in native_claim_cadence::home_progress_admission_rule
}

pub fn check_home_progress_effect_rule(attachment: u64) {
    let bound = home_progress_effect(Some(attachment), true);
    let native = home_progress_effect::<u64>(None, true);
    let ordinary = home_progress_effect::<u64>(None, false);
    assert(bound == HomeProgressEffect::Verify(attachment) && native == HomeProgressEffect::AdvanceNative && ordinary == HomeProgressEffect::Prepare); // checks home_progress_effect_rule with check_home_progress_effect_rule in native_claim_cadence::home_progress_admission_rule
}

pub fn check_home_release_effect_rule() {
    let released = home_release_effect(true, Some(false));
    let pending = home_release_effect(false, Some(false));
    let cleaned = home_release_effect(false, Some(true));
    let ordinary = home_release_effect(false, None);
    assert(released == HomeReleaseEffect::Complete && pending == HomeReleaseEffect::CleanupPending && cleaned == HomeReleaseEffect::Remove && ordinary == HomeReleaseEffect::Remove); // checks home_release_effect_rule with check_home_release_effect_rule in native_claim_cadence::home_release_effect_rule
}

}
