use cma_conversation_service::observation_cache_admission_rules::*;
use vstd::prelude::*;

verus! {

pub fn observation_readiness_preserves_the_reached_second_read() {
    let no_second = observation_readiness(false, None);
    let inspect = observation_readiness(true, None);
    let ready = observation_readiness(true, Some(true));
    let store_refused = observation_readiness(true, Some(false));
    let held = observation_readiness(false, Some(true));
    assert(no_second is Refused && inspect is InspectSecond && ready is Available && store_refused is Refused && held is Refused); // checks observation_readiness_rule with observation_cache_admission_rules_client::observation_readiness_preserves_the_reached_second_read in observation_cache_admission_rules::observation_readiness_preserves_the_reached_second_read
}

pub fn observation_page_cache_applies_both_limits_and_the_lease_and_store() {
    let inspect = observation_page_admission(4194304, 4194304, 201, None, None);
    let inspect_store = observation_page_admission(4194304, 4194304, 201, Some(true), None);
    let insert = observation_page_admission(4194304, 4194304, 201, Some(true), Some(true));
    let expired = observation_page_admission(8, 4194304, 1, Some(false), Some(true));
    let unavailable = observation_page_admission(8, 4194304, 1, Some(true), Some(false));
    let too_many = observation_page_admission(8, 4194304, 202, Some(true), Some(true));
    let too_large = observation_page_admission(4194305, 4194304, 1, Some(true), Some(true));
    assert(inspect is InspectLease && inspect_store is InspectStore && insert is Insert && expired is Skip && unavailable is Skip && too_many is Skip && too_large is Skip); // checks observation_page_admission_rule with observation_cache_admission_rules_client::observation_page_cache_applies_both_limits_and_the_lease_and_store in observation_cache_admission_rules::observation_page_cache_applies_both_limits_and_the_lease_and_store
}

pub fn observation_window_cache_checks_weight_before_custody() {
    let oversize = observation_window_admission(4194305, 4194304, None, None);
    let lease = observation_window_admission(4194304, 4194304, None, None);
    let ended = observation_window_admission(8, 4194304, Some(false), Some(true));
    let store = observation_window_admission(4194304, 4194304, Some(true), None);
    let outage = observation_window_admission(8, 4194304, Some(true), Some(false));
    let admitted = observation_window_admission(4194304, 4194304, Some(true), Some(true));
    assert(oversize is Skip && lease is InspectLease && ended is Skip && store is InspectStore && outage is Skip && admitted is Insert); // checks observation_window_admission_rule with observation_cache_admission_rules_client::observation_window_cache_checks_weight_before_custody in observation_cache_admission_rules::observation_window_cache_checks_weight_before_custody
}

pub fn observation_memo_cache_checks_custody_before_encoding() {
    let ended = observation_memo_admission(false, None, None, 4194304);
    let store = observation_memo_admission(true, None, None, 4194304);
    let outage = observation_memo_admission(true, Some(false), None, 4194304);
    let encode = observation_memo_admission(true, Some(true), None, 4194304);
    let oversize = observation_memo_admission(true, Some(true), Some(4194305), 4194304);
    let admitted = observation_memo_admission(true, Some(true), Some(4194304), 4194304);
    assert(ended is Skip && store is InspectStore && outage is Skip && encode is Encode && oversize is Skip && admitted is Insert); // checks observation_memo_admission_rule with observation_cache_admission_rules_client::observation_memo_cache_checks_custody_before_encoding in observation_cache_admission_rules::observation_memo_cache_checks_custody_before_encoding
}

}
