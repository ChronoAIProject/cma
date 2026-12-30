use cma_documents::rules::reclamation_checks::*;
use cma_documents::rules::{DocumentError::*, ScanLane, SourceState};
use core::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn check_decoded_field(value: Option<u64>, present: bool) {
    let result = decoded_field(present, value);
    let absent = decoded_field::<u64>(false, None);
    let malformed = decoded_field::<u64>(true, None);
    assert((value is Some ==> result == DecodedField::Value(value->Some_0)) && absent is Missing && malformed is Malformed); // checks decoded_field_result with reclamation_client::check_decoded_field in reclamation_lease_boundary
}

pub fn check_authority_lease(holder: &str, until: i64) {
    let valid = authority_lease(DecodedField::Value(holder), DecodedField::Value(until));
    let missing = authority_lease(DecodedField::Missing, DecodedField::Missing);
    let partial = authority_lease(DecodedField::Value(holder), DecodedField::Missing);
    let bad_time = authority_lease(DecodedField::Value(holder), DecodedField::Malformed);
    let ghost exact = valid is Ok && valid->Ok_0 is Some && valid->Ok_0->Some_0.holder@ == holder@
        && valid->Ok_0->Some_0.until == until;
    assert(exact && missing == Ok(None) && partial == Err(Corrupt) && bad_time == Err(Corrupt)); // checks authority_lease_result with reclamation_client::check_authority_lease in reclamation_lease_boundary
}

pub fn check_terminal_lookup(state: SourceState, active: bool) {
    let result = terminal_lookup(state, active);
    let missing = terminal_lookup(SourceState::Published, false);
    let live = terminal_lookup(SourceState::Published, true);
    let reserved = terminal_lookup(SourceState::Reserved, false);
    assert(result == (state is Published && !active) && missing && !live && !reserved); // checks terminal_lookup_result with reclamation_client::check_terminal_lookup in reclamation_claim_boundary
}

pub fn check_cursor_field(value: u64) {
    let selected = cursor_field(DecodedField::Value(value));
    let missing = cursor_field::<u64>(DecodedField::Missing);
    let corrupt = cursor_field::<u64>(DecodedField::Malformed);
    assert(selected == Ok(Some(value)) && missing == Ok(None) && corrupt == Err(Corrupt)); // checks cursor_field_result with reclamation_client::check_cursor_field in reclamation_cursor_boundary
}

pub fn check_namespace_mature() {
    let exact = namespace_mature(11, 3600011);
    let young = namespace_mature(12, 3600011);
    let saturated = namespace_mature(i64::MIN, i64::MIN);
    assert(exact && !young && saturated); // checks namespace_mature_result with reclamation_client::check_namespace_mature in reclamation_maturity_boundary
}

pub fn check_before_retry() {
    let early = before_retry(Ordering::Less);
    let exact = before_retry(Ordering::Equal);
    let late = before_retry(Ordering::Greater);
    assert(early && !exact && !late); // checks before_retry_result with reclamation_client::check_before_retry in reclamation_effect_boundary
}

pub fn check_reclamation_attempt_plan() {
    let plan = reclamation_attempt_plan();
    assert(plan.attempts@ == seq![0u32, 1u32, 2u32, 3u32, 4u32] && plan.exhausted == Unavailable); // checks reclamation_attempt_plan_result with reclamation_client::check_reclamation_attempt_plan in reclamation_attempt_boundary
}

pub fn check_write_failure(error: cma_documents::rules::DocumentError) {
    let retry = write_failure(WriteFailure::Driver { confirmed_retry: true });
    let refuse = write_failure(WriteFailure::Driver { confirmed_retry: false });
    let domain = write_failure(WriteFailure::Domain(error));
    assert(retry == Ok(()) && refuse == Err(Unavailable) && domain == Err(error)); // checks write_failure_result with reclamation_client::check_write_failure in reclamation_attempt_boundary
}

pub fn check_binding_namespace(namespace: &str) {
    let required = binding_namespace(true, Some(7u32), false, Some(namespace));
    let bound = binding_namespace(false, Some(7u32), true, Some(namespace));
    let missing_namespace = binding_namespace(false, Some(7u32), true, None);
    let missing_row = binding_namespace::<u32>(true, None, false, Some(namespace));
    let unused = binding_namespace(false, Some(7u32), false, None);
    assert(required == Ok(Some((7u32, namespace))) && bound == required && missing_namespace == Err(Unavailable) && missing_row == Err(Unavailable) && unused == Ok(None)); // checks binding_namespace_result with reclamation_client::check_binding_namespace in reclamation_binding_boundary
}

pub fn check_reclamation_cursor() {
    let disabled = reclamation_cursor(ScanLane::Effect, Ok(false), CursorKey::Other, DecodedField::Malformed);
    let broken = reclamation_cursor(ScanLane::Effect, Err(Conflict), CursorKey::Null, DecodedField::Missing);
    let malformed = reclamation_cursor(ScanLane::Effect, Ok(true), CursorKey::Other, DecodedField::Missing);
    let null = reclamation_cursor(ScanLane::Effect, Ok(true), CursorKey::Null, DecodedField::Value(8));
    let initial = reclamation_cursor(ScanLane::Discovery, Ok(true), CursorKey::Missing, DecodedField::Missing);
    assert(disabled == Err(Unavailable) && broken == Err(Conflict) && malformed == Err(Corrupt) && null == Ok((None, 8u64)) && initial == Ok((None, 0u64))); // checks reclamation_cursor_result with reclamation_client::check_reclamation_cursor in reclamation_cursor_boundary
}

pub fn check_reclamation_effect_page() {
    let ready = reclamation_effect_page(Ok(true));
    let disabled = reclamation_effect_page(Ok(false));
    let unavailable = reclamation_effect_page(Err(Unavailable));
    let ghost exact = ready is Ok && ready->Ok_0 is Some && ready->Ok_0->Some_0.lane is Effect && ready->Ok_0->Some_0.limit == 4;
    assert(exact && disabled == Ok(None) && unavailable == Err(Unavailable)); // checks reclamation_effect_page_result with reclamation_client::check_reclamation_effect_page in reclamation_effect_boundary
}

pub fn check_reclamation_effect_entry(key: u64) {
    let stop = reclamation_effect_entry(key, Ok(()), Ordering::Less);
    let resume = reclamation_effect_entry(key, Ok(()), Ordering::Equal);
    let failure = reclamation_effect_entry(key, Err(Conflict), Ordering::Greater);
    assert(stop == Ok((key, false)) && resume == Ok((key, true)) && failure == Err(Conflict)); // checks reclamation_effect_entry_result with reclamation_client::check_reclamation_effect_entry in reclamation_effect_boundary
}

pub fn check_legacy_reclamation_claim() {
    let exact = legacy_reclamation_claim(true, Some(true), 12, 3600012);
    let young = legacy_reclamation_claim(true, None, 13, 3600012);
    let absent = legacy_reclamation_claim(true, None, 12, 3600012);
    let corrupt = legacy_reclamation_claim(true, Some(false), 13, 3600012);
    let changed = legacy_reclamation_claim(false, Some(false), 12, 3600012);
    let ghost exact_plan = exact is Ok && exact->Ok_0 is Some && exact->Ok_0->Some_0.marker_present && exact->Ok_0->Some_0.mature_before == 12;
    let ghost absent_plan = absent is Ok && absent->Ok_0 is Some && !absent->Ok_0->Some_0.marker_present && absent->Ok_0->Some_0.mature_before == 12;
    assert(exact_plan && absent_plan && young == Ok(None) && changed == Ok(None) && corrupt == Err(Corrupt)); // checks legacy_reclamation_claim_result with reclamation_client::check_legacy_reclamation_claim in reclamation_claim_boundary
}
}
