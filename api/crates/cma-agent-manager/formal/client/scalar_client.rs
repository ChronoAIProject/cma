use cma_agent_manager::{
    policy_bytes_within_limit, required_value, service_id_count_valid, service_id_token_valid,
    unsigned_decimal, unsigned_in_range,
};
use vstd::prelude::*;

verus! {

pub fn check_required(value: Option<u64>, nonblank: bool) {
    let selected = required_value(value, nonblank);
    let present = required_value(Some(42u64), true);
    let blank = required_value(Some(42u64), false);
    assert(selected == if nonblank { value } else { None }); // checks required_value_rule as required_value_rule with scalar_client::check_required in scalar_boundary::configuration_scalar_boundaries
    assert(present == Some(42u64) && blank.is_none());
}

pub fn check_interval(value: u64, minimum: u64, maximum: u64) {
    let allowed = unsigned_in_range(value, minimum, maximum);
    let endpoint = unsigned_in_range(5, 5, 5);
    let outside = unsigned_in_range(6, 5, 5);
    assert(allowed == (minimum <= value && value <= maximum)); // checks unsigned_interval_rule as unsigned_interval_rule with scalar_client::check_interval in scalar_boundary::configuration_scalar_boundaries
    assert(endpoint && !outside);
}

pub fn check_decimal(raw: &[u8], allow_plus: bool) {
    let parsed = unsigned_decimal(raw, allow_plus);
    let plus: &[u8] = &[43, 48, 53];
    let padded: &[u8] = &[48, 53];
    let signed = unsigned_decimal(plus, true);
    let strict = unsigned_decimal(plus, false);
    let five = unsigned_decimal(padded, false);
    proof {
        let start = if raw.len() > 0 && raw@[0] == 43 && allow_plus { 1int } else { 0int };
        let value = cma_agent_manager::unsigned_value(raw@, start, raw.len() as int);
        assert(parsed == if start < raw.len() && 0 <= value <= u64::MAX && (forall|i: int| start <= i < raw.len() ==> 48 <= #[trigger] raw@[i] <= 57) { Some(value as u64) } else { None }); // checks unsigned_decimal_rule as unsigned_decimal_rule with scalar_client::check_decimal in scalar_boundary::configuration_scalar_boundaries
        assert(cma_agent_manager::unsigned_value(plus@, 1, 3) == 5) by (compute);
        assert(cma_agent_manager::unsigned_value(padded@, 0, 2) == 5) by (compute);
    }
    assert(signed == Some(5) && strict.is_none() && five == Some(5));
}

pub fn check_service_token(token: &[u8]) {
    let valid = service_id_token_valid(token);
    let ordinary = service_id_token_valid(&[97]);
    let slash = service_id_token_valid(&[47]);
    assert(valid == (1 <= token.len() <= 128 && forall|i: int| 0 <= i < token.len() ==> 48 <= #[trigger] token@[i] <= 57 || 65 <= token@[i] <= 90 || 97 <= token@[i] <= 122 || token@[i] == 45 || token@[i] == 46 || token@[i] == 95 )); // checks service_id_token_rule as service_id_token_rule with scalar_client::check_service_token in scalar_boundary::service_id_boundaries
    assert(ordinary && !slash);
}

pub fn check_service_count(count: usize) {
    let valid = service_id_count_valid(count);
    let maximum = service_id_count_valid(64);
    let too_many = service_id_count_valid(65);
    assert(valid == (1 <= count <= 64)); // checks service_id_count_rule as service_id_count_rule with scalar_client::check_service_count in scalar_boundary::service_id_boundaries
    assert(maximum && !too_many);
}

pub fn check_policy_bytes(bytes: usize) {
    let valid = policy_bytes_within_limit(bytes);
    let maximum = policy_bytes_within_limit(65536);
    let too_many = policy_bytes_within_limit(65537);
    assert(valid == (bytes <= 65536)); // checks policy_bytes_rule as policy_bytes_rule with scalar_client::check_policy_bytes in scalar_boundary::policy_file_boundaries
    assert(maximum && !too_many);
}

}
