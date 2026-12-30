use cma_kit_redis::{breaker, config, keyspace, wake};
use vstd::prelude::*;

verus! {

pub fn check_endpoint_length() {
    let first = config::endpoint_length_allowed(1);
    let last = config::endpoint_length_allowed(2048);
    let empty = config::endpoint_length_allowed(0);
    let over = config::endpoint_length_allowed(2049);
    assert(first && last && !empty && !over); // checks endpoint_length_rule with check_endpoint_length in endpoint_validation_is_offline_and_returns_redacted_errors
}

pub fn check_endpoint_mode() {
    let tcp = config::endpoint_mode_allowed(config::EndpointMode::Tcp);
    let tls = config::endpoint_mode_allowed(config::EndpointMode::VerifiedTls);
    let refused = config::endpoint_mode_allowed(config::EndpointMode::Unsupported);
    assert(tcp && tls && !refused); // checks endpoint_mode_rule with check_endpoint_mode in endpoint_validation_is_offline_and_returns_redacted_errors
}

pub fn check_address_part() {
    let valid = keyspace::valid_part(&[b'Z', b'2', b'-', b'_', b'.']);
    let separator = keyspace::valid_part(&[b'a', b':']);
    let empty = keyspace::valid_part(&[]);
    assert(valid && !separator && !empty); // checks address_part_rule with check_address_part in address_parts_refuse_separators_and_overflow
}

pub fn check_encoded_wake() {
    let encoded = wake::encode(1023, 1024);
    let outside = wake::encode(1024, 1024);
    assert(encoded is Some && encoded->Some_0@ =~= seq![1u8, 1, 3, 255] && outside is None); // checks encoded_wake_rule with check_encoded_wake in wake_round_trip_refuses_unknown_and_extra_bytes
}

pub fn check_decoded_wake() {
    let decoded = wake::decode(&[1, 1, 1, 2], 1024);
    let unknown = wake::decode(&[1, 2, 1, 2], 1024);
    let trailing = wake::decode(&[1, 1, 1, 2, 0], 1024);
    let outside = wake::decode(&[1, 1, 4, 0], 1024);
    assert(decoded == Some(258u16) && unknown is None && trailing is None && outside is None); // checks decoded_wake_rule with check_decoded_wake in wake_round_trip_refuses_unknown_and_extra_bytes
}

pub fn check_topic_wake() {
    let good = wake::topic_wake(&[3, 5], &[3, 5], &[1, 1, 0, 7], 8);
    let wrong = wake::topic_wake(&[3, 6], &[3, 5], &[1, 1, 0, 7], 8);
    let short = wake::topic_wake(&[3], &[3, 5], &[1, 1, 0, 7], 8);
    assert(good == Some(7u16) && wrong is None && short is None); // checks topic_wake_rule with check_topic_wake in topic_projection_uses_the_exact_subscribed_address
}

pub fn check_wake_deadline() {
    let exact = wake::wake_deadline(200, 200);
    let early = wake::wake_deadline(199, 200);
    let overflow = wake::wake_deadline(u64::MAX - 99, 200);
    assert(exact == Some(300u64) && early is None && overflow is None); // checks wake_deadline_rule with check_wake_deadline in notification_gate_keeps_one_hundred_milliseconds
}

pub fn check_initial_retry() {
    let start = breaker::initial_retry();
    assert(start.due_at == 0 && start.delay_ms == 250); // checks initial_retry_rule with check_initial_retry in retry_bounds_and_saturation_are_exact
}

pub fn check_retry_after_failure() {
    let first = breaker::retry_after_failure(17, 250);
    let capped = breaker::retry_after_failure(17, 1_500);
    let saturated = breaker::retry_after_failure(u64::MAX - 4, 0);
    assert(first.due_at == 267 && first.delay_ms == 500); // checks retry_after_failure_rule with check_retry_after_failure in retry_bounds_and_saturation_are_exact
    assert(capped.due_at == 1_517 && capped.delay_ms == 2_000);
    assert(saturated.due_at == u64::MAX && saturated.delay_ms == 500);
}

pub fn check_bounded_millis() {
    let ordinary = breaker::bounded_millis(871);
    let last = breaker::bounded_millis(u64::MAX as u128);
    let over = breaker::bounded_millis(u64::MAX as u128 + 1);
    assert(ordinary == 871 && last == u64::MAX && over == u64::MAX); // checks bounded_millis_rule with check_bounded_millis in retry_bounds_and_saturation_are_exact
}

pub fn check_retry_due() {
    let exact = breaker::retry_due(250, 250);
    let early = breaker::retry_due(249, 250);
    let saturated = breaker::retry_due(u64::MAX, u64::MAX);
    assert(exact && !early && !saturated); // checks retry_due_rule with check_retry_due in retry_bounds_and_saturation_are_exact
}

pub fn check_may_publish() {
    let final_nanosecond = breaker::may_publish(1, 250, 250);
    let expired = breaker::may_publish(0, 250, 250);
    let early = breaker::may_publish(50, 249, 250);
    let saturated = breaker::may_publish(1, u64::MAX, u64::MAX);
    assert(final_nanosecond && !expired && !early && !saturated); // checks may_publish_rule with check_may_publish in publication_requires_queue_time_and_retry_readiness
}

pub fn check_retry_wait() {
    let wait = breaker::retry_wait(300, 450);
    let due = breaker::retry_wait(450, 450);
    let late = breaker::retry_wait(451, 450);
    let saturated = breaker::retry_wait(451, u64::MAX);
    assert(wait == Some(150u64) && due == Some(0u64) && late == Some(0u64) && saturated is None); // checks retry_wait_rule with check_retry_wait in retry_bounds_and_saturation_are_exact
}

} // verus!
