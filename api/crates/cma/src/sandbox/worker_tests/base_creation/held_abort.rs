//! A Create whose Phase C abort is unconfirmed holds its Sandbox until the
//! exact session ends. Both counted held sweeps must find a live claim of
//! the original operation. The operation lease is short: on a loaded host it
//! can lapse inside the held window, and every claim then conflicts with the
//! held transaction until that session ends. Such a run is held to the full
//! quiet bounds, ended, and repeated on a fresh fixture.
use super::super::native_suspension_tests::FencedNativeFixture;
use super::phase_c_probe::PhaseCProbe;
use super::roster_fixtures::{
    assert_complete_roster, assert_nothing_published, binding_id, conflict_slot, lift_conflict,
    observe_withheld, slot_key, two_slot_create, PinnedCreate,
};
use super::*;
use crate::sandbox::worker::fenced_timeout::constructed;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use std::time::SystemTime;

/// Fresh fixtures tried before a live held window is required.
const RUNS: usize = 3;

pub(super) async fn require_confirmed_abort_before_retry() {
    for run in 0..RUNS {
        if constructed(held_run).await {
            return;
        }
        eprintln!("held run {run}: the operation lease lapsed in the held window");
    }
    panic!("no held window kept a live claim for both counted sweeps in {RUNS} runs");
}

async fn held_run() -> bool {
    let (fixture, probe) = PhaseCProbe::fixture().await;
    let create = two_slot_create(&fixture).await;
    let lifetime = probe.extend_transaction_lifetime(300).await;
    conflict_slot(&fixture, &create, 1).await;
    // The ordinary refusal confirms its abort and recovers without a hold.
    probe.confirmed_refusal_control(&fixture, &create).await;
    probe.drop_abort_replies().await;
    let id = &create.sandbox.id;
    let mark = probe.mark();
    let unconfirmed = probe.worker(&fixture).run_one(id, SystemTime::now()).await;
    assert!(
        matches!(&unconfirmed, Err(SandboxStoreError::Unavailable(message))
            if message.contains("abort is unconfirmed")),
        "{unconfirmed:?}"
    );
    // The same call made exactly one attempt: no retry after the abort.
    let attempts = probe.attempts_since(mark);
    let [original] = attempts.as_slice() else {
        panic!("one Phase C transaction in the same call: {attempts:?}");
    };
    assert!(original.slot_zero_staged(&create), "{original:?}");
    assert!(original.refused_slot_one(&create), "{original:?}");
    assert!(original.aborts_unacknowledged() && !original.commit_sent());
    probe.assert_transaction_outstanding(original).await;
    // Aborts are acknowledged again, but the held session cannot be ended
    // through the client; the unacknowledged transaction stays open.
    probe.release_fail_point().await;
    probe.refuse_session_kills().await;
    probe.assert_transaction_outstanding(original).await;
    probe
        .assert_session_recorded(&fixture, &create, original)
        .await;
    let held = observe_withheld(&fixture, &create).await;
    assert_eq!(held.status, SandboxStatus::Provisioning);
    assert_nothing_published(&fixture, &create, Some(1)).await;
    // Clear the refusal while the original transaction is still open.
    lift_conflict(&fixture, &create, 1).await;
    // Later eligible sweeps each discover and then claim the original
    // operation and fence, and start no Phase C transaction at all. Every
    // command from here to the exact session's end is in the held window.
    let held_from = probe.mark();
    for sweep in 0..2 {
        let swept = probe.run_executing_sweep(&fixture, &create).await;
        eprintln!("held sweep {sweep}: {}", swept.brief());
        if swept.claim.2 != "confirmed live incumbent" {
            // The lease lapsed inside the held window: this run cannot count
            // a live claim. Hold it to every quiet bound, then end it.
            probe
                .assert_lapsed_sweep(&fixture, &create, original, &swept)
                .await;
            probe.assert_held_window(held_from, original);
            // The conflict was lifted: nothing is published and the refusing
            // slot holds no binding for its owner and creation key.
            assert_nothing_published(&fixture, &create, None).await;
            assert_eq!(slot_bindings(&fixture, &create, 1).await, 0);
            probe.release_fail_point().await;
            probe.kill_exact_session(original).await;
            probe.extend_transaction_lifetime(lifetime).await;
            fixture.finish().await;
            return false;
        }
        probe
            .assert_withheld_sweep(&fixture, &create, original, &swept)
            .await;
    }
    probe.assert_held_window(held_from, original);
    // Only the exact session's end releases the parent for the next attempt.
    probe.release_fail_point().await;
    probe.kill_exact_session(original).await;
    let commit = probe.run_recovery_sweeps(&fixture, &create).await;
    assert!(probe.recorded_session(&fixture, &create).await.is_none());
    let mut keys = commit.agent_keys();
    keys.sort();
    assert_eq!(keys, [0, 1].map(|index| slot_key(&create, index)));
    assert_complete_roster(&fixture, &create).await;
    probe.extend_transaction_lifetime(lifetime).await;
    fixture.finish().await;
    true
}

/// Majority count of a slot's reuse bindings for its owner and creation key.
async fn slot_bindings(fixture: &FencedNativeFixture, create: &PinnedCreate, index: u16) -> u64 {
    let id = binding_id(create.sandbox.owner.as_str(), &slot_key(create, index));
    fixture
        .database()
        .collection::<Document>("agent_reuse_bindings")
        .count_documents(doc! {"_id": id})
        .read_concern(ReadConcern::majority())
        .await
        .unwrap()
}
