use cma_api_rest::{
    idempotency_guard::{
        acquired_claim, capture_creation_digest, completion_target, covered_key_request, decoded_body,
        fresh_guard, json_media_type, legacy_guard, IdempotencyGuard,
    },
    IdempotencyProblem,
};
use vstd::prelude::*;

verus! {

pub fn check_acquired_claim(store: u8, claim: u16) {
    let guard: IdempotencyGuard<u8, u16, u32> = IdempotencyGuard::Acquired {
        store, claim, replaced_expired: true,
    };
    let borrowed = acquired_claim(&guard);
    assert(borrowed == Some(&claim)); // checks acquired_claim_rule with idempotency_guard_client::check_acquired_claim in rest_guard_claim_borrows_only_the_acquired_claim
    let replay = IdempotencyGuard::<u8, u16, u32>::Replay(47);
    let replay_claim = acquired_claim(&replay);
    assert(replay_claim.is_none());
}

pub fn check_completion_target(store: u8, claim: u16) {
    let guard: IdempotencyGuard<u8, u16, u32> = IdempotencyGuard::Acquired {
        store, claim, replaced_expired: false,
    };
    let target = completion_target(guard);
    assert(target == Some((store, claim))); // checks completion_target_rule with idempotency_guard_client::check_completion_target in rest_completion_uses_the_original_store_and_claim
    let fenced = IdempotencyGuard::<u8, u16, u32>::Fenced(IdempotencyProblem::Pending);
    let fenced_target = completion_target(fenced);
    assert(fenced_target.is_none());
}

pub fn check_legacy_guard(refusal: IdempotencyProblem) {
    let fenced = legacy_guard(IdempotencyGuard::<u8, u16, u32>::Fenced(refusal));
    assert(fenced == Err(refusal)); // checks legacy_guard_rule with idempotency_guard_client::check_legacy_guard in rest_legacy_reservation_preserves_the_exact_fence
    let replay = legacy_guard(IdempotencyGuard::<u8, u16, u32>::Replay(47));
    assert(replay == Ok(IdempotencyGuard::Replay(47)));
}

pub fn check_fresh_guard(response: u32, failure: u32, store: u8, claim: u16) {
    let replay = fresh_guard(Ok(IdempotencyGuard::<u8, u16, u32>::Replay(response)));
    assert(replay == Err(response)); // checks fresh_guard_rule with idempotency_guard_client::check_fresh_guard in rest_required_commands_stop_on_the_original_replay_or_refusal
    let refused = fresh_guard::<u8, u16, u32>(Err(failure));
    let fresh = fresh_guard(Ok(IdempotencyGuard::<u8, u16, u32>::Acquired {
        store, claim, replaced_expired: true,
    }));
    assert(refused == Err(failure));
    assert(fresh == Ok(IdempotencyGuard::Acquired { store, claim, replaced_expired: true }));
}

pub fn check_decoded_body(body: u16) {
    let decoded = Ok::<u16, u8>(body);
    let borrowed = decoded_body(&decoded);
    assert(borrowed == Some(&body)); // checks decoded_body_rule with idempotency_guard_client::check_decoded_body in rest_request_body_keeps_the_exact_decoded_value
    let rejected = Err::<u16, u8>(47);
    let refused = decoded_body(&rejected);
    assert(refused.is_none());
}

pub fn check_capture_creation_digest() {
    let other = capture_creation_digest("/api/v1/workspaces", true);
    assert(!other); // checks capture_creation_digest_rule with idempotency_guard_client::check_capture_creation_digest in rest_wire_digest_is_limited_to_backed_creations
    let sandbox = capture_creation_digest("/api/v1/sandboxes", true);
    let agent = capture_creation_digest("/api/v1/agents", true);
    let unbacked = capture_creation_digest("/api/v1/agents", false);
    assert(sandbox && agent && !unbacked);
}

pub fn check_json_media_type() {
    let text_json = json_media_type("text", "json", None);
    assert(!text_json); // checks json_media_type_rule with idempotency_guard_client::check_json_media_type in rest_request_json_requires_application_and_a_json_type_or_suffix
    let plain = json_media_type("application", "json", None);
    let structured = json_media_type("application", "problem", Some("json"));
    let rejected = json_media_type("application", "problem", Some("xml"));
    assert(plain && structured && !rejected);
}

pub fn check_covered_key_request() {
    let trailing = covered_key_request(true, "POST", "/api/v1/agents/", false, true);
    assert(!trailing); // checks covered_key_request_rule with idempotency_guard_client::check_covered_key_request in rest_covered_creation_key_requires_the_original_creation_request
    let agents = covered_key_request(true, "POST", "/api/v1/agents", false, true);
    let sandbox = covered_key_request(true, "POST", "/api/v1/sandboxes", false, true);
    let wrong_method = covered_key_request(true, "GET", "/api/v1/agents", false, true);
    let queried = covered_key_request(true, "POST", "/api/v1/agents", true, true);
    let unbacked = covered_key_request(true, "POST", "/api/v1/agents", false, false);
    let ordinary = covered_key_request(false, "GET", "/somewhere", true, false);
    assert(agents && sandbox && !wrong_method && !queried && !unbacked && ordinary);
}

}
