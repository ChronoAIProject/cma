use cma_api_rest::{
    idempotency_guard::{acquired_claim, completion_target, fresh_guard, legacy_guard, IdempotencyGuard},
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

}
