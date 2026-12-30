use cma_documents::rules::mongo_authority::*;
use cma_documents::rules::{Authority, DocumentError, DocumentSourceReservation, ScanLane, SourceState};
use core::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn check_decoded_field(value: Option<u64>, present: bool) {
    let result = decoded_field(present, value);
    let absent = decoded_field::<u64>(false, None);
    let malformed = decoded_field::<u64>(true, None);
    assert((value is Some ==> result == DecodedField::Value(value->Some_0)) && absent is Missing && malformed is Malformed); // checks decoded_field_result with mongo_authority_client::check_decoded_field in mongo_authority_scan_boundaries
}

pub fn check_authority_lease(holder: &str, until: i64) {
    let valid = authority_lease(DecodedField::Value(holder), DecodedField::Value(until));
    let missing = authority_lease(DecodedField::Missing, DecodedField::Missing);
    let partial = authority_lease(DecodedField::Value("worker"), DecodedField::Missing);
    let bad_time = authority_lease(DecodedField::Value("worker"), DecodedField::Malformed);
    let ghost exact = valid is Ok && valid->Ok_0 is Some && valid->Ok_0->Some_0.holder@ == holder@
        && valid->Ok_0->Some_0.until == until;
    assert(exact && missing == Ok(None) && partial == Err(DocumentError::Corrupt) && bad_time == Err(DocumentError::Corrupt)); // checks authority_lease_result with mongo_authority_client::check_authority_lease in mongo_authority_scan_boundaries
}

pub fn check_authority_key(source: &DocumentSourceReservation) {
    let key = authority_key(source);
    assert(key.prefix@ == "source_commit"@ && key.owner@ == source.owner_hash@ && key.document@ == source.document_id@ && key.sha256@ == source.sha256@); // checks authority_key_result with mongo_authority_client::check_authority_key in mongo_authority_scan_boundaries
}

pub fn check_authority_condition(authority: &Authority) {
    let plan = authority_condition(authority);
    let ghost expected_tag = match authority.state {
        SourceState::Reserved => "reserved",
        SourceState::Published => "published",
        SourceState::DeletePending => "delete_pending",
        SourceState::Settled => "settled",
    };
    let ghost key = plan.key.owner@ == authority.source.owner_hash@ && plan.key.document@ == authority.source.document_id@
        && plan.key.sha256@ == authority.source.sha256@ && plan.key.prefix@ == "source_commit"@;
    let ghost custody = plan.version == 1 && plan.schema == 1 && plan.fence == authority.fence as i64
        && plan.generation == authority.generation as i64 && plan.reservation@ == authority.reservation@
        && plan.state@ == expected_tag@;
    assert(key && custody); // checks authority_condition_result with mongo_authority_client::check_authority_condition in mongo_authority_scan_boundaries
}

pub fn check_legacy_condition(source: &DocumentSourceReservation) {
    let plan = legacy_condition(source);
    assert(plan.key.owner@ == source.owner_hash@ && plan.key.document@ == source.document_id@ && plan.key.sha256@ == source.sha256@ && plan.key.prefix@ == "source_commit"@ && plan.schema == 1 && !plan.version_exists); // checks legacy_condition_result with mongo_authority_client::check_legacy_condition in mongo_authority_scan_boundaries
}

pub fn check_terminal_lookup(state: SourceState, active: bool) {
    let result = terminal_lookup(state, active);
    let missing = terminal_lookup(SourceState::Published, false);
    let live = terminal_lookup(SourceState::Published, true);
    let reserved = terminal_lookup(SourceState::Reserved, false);
    assert(result == (state is Published && !active) && missing && !live && !reserved); // checks terminal_lookup_result with mongo_authority_client::check_terminal_lookup in mongo_authority_scan_boundaries
}

pub fn check_cursor_field(value: u64) {
    let selected = cursor_field(DecodedField::Value(value));
    let missing = cursor_field::<u64>(DecodedField::Missing);
    let corrupt = cursor_field::<u64>(DecodedField::Malformed);
    assert(selected == Ok(Some(value)) && missing == Ok(None) && corrupt == Err(DocumentError::Corrupt)); // checks cursor_field_result with mongo_authority_client::check_cursor_field in mongo_authority_scan_boundaries
}

pub fn check_repair_resolution(lane: ScanLane, keys: &[u64], now: i64) {
    let plan = repair_resolution(lane, keys, now);
    let absent = repair_resolution::<u64>(ScanLane::Effect, &[], 17);
    let one = repair_resolution(ScanLane::Discovery, &[13u64], 17);
    let ghost exact = plan is Some ==> plan->Some_0.keys@ == keys@ && plan->Some_0.lane == lane && plan->Some_0.exclusive_millis == now && plan->Some_0.age_operator@ == "$lt"@;
    assert(exact && (plan is None) == (keys@.len() == 0) && absent is None && one->Some_0.exclusive_millis == 17); // checks repair_resolution_result with mongo_authority_client::check_repair_resolution in mongo_authority_scan_boundaries
}

pub fn check_namespace_mature(bound: i64, cutoff: i64) {
    let mature = namespace_mature(bound, cutoff);
    let last = namespace_mature(5, 5);
    let after = namespace_mature(6, 5);
    assert(mature == (bound <= cutoff) && last && !after); // checks namespace_mature_result with mongo_authority_client::check_namespace_mature in mongo_authority_scan_boundaries
}

pub fn check_before_retry(order: Ordering) {
    let result = before_retry(order);
    let early = before_retry(Ordering::Less);
    let due = before_retry(Ordering::Equal);
    let late = before_retry(Ordering::Greater);
    assert(result == (order is Less) && early && !due && !late); // checks before_retry_result with mongo_authority_client::check_before_retry in mongo_authority_scan_boundaries
}

}
