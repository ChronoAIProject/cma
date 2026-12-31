use cma_runtime::desktop_confirmation_effects::*;
use cma_runtime::desktop_admission::{DesktopReceiverIdentity, DesktopSession};
use cma_runtime::desktop_admission_plan::DesktopTakeover;
use cma_runtime::desktop_floor_observation::ConfirmMode;

use vstd::prelude::*;

verus! {

pub fn check_challenge() {
    let owner = DesktopSession { sandbox: "sbx", runtime: "runtime", boot: Some("boot"), session: "owner", epoch: 7 };
    let accepted = confirmation_challenge(Some(1), "sbx", "runtime", owner);
    let expired = confirmation_challenge(Some(0), "sbx", "runtime", owner);
    let other = confirmation_challenge(Some(1), "sbx", "other", owner);
    assert(accepted && !expired && !other); // checks confirmation_challenge_rule as confirmation-challenge with desktop_confirmation_effects_client::check_challenge in desktop_confirmation_effects::confirmation_challenge_contract
}

pub fn check_live() {
    let owner = DesktopSession { sandbox: "sbx", runtime: "runtime", boot: Some("boot"), session: "owner", epoch: 7 };
    let receiver = DesktopReceiverIdentity { sandbox: "sbx", generation: 1, home: Some("home"), boot: "boot" };
    let retained = Some((receiver, owner, false));
    let accepted = confirmation_live(false, Some(1), retained, receiver, owner);
    let poisoned = confirmation_live(true, Some(1), retained, receiver, owner);
    let ended = confirmation_live(false, Some(1), Some((receiver, owner, true)), receiver, owner);
    assert(accepted && !poisoned && !ended); // checks confirmation_live_rule as confirmation-live with desktop_confirmation_effects_client::check_live in desktop_confirmation_effects::confirmation_live_contract
}

pub fn check_renewal() {
    let owner = DesktopSession { sandbox: "sbx", runtime: "runtime", boot: Some("boot"), session: "owner", epoch: 7 };
    let exact = confirmation_renewal_prior(owner, owner);
    let different = confirmation_renewal_prior(owner, DesktopSession { epoch: 8, ..owner });
    assert(exact && !different); // checks confirmation_renewal_prior_rule as confirmation-renewal with desktop_confirmation_effects_client::check_renewal in desktop_confirmation_effects::confirmation_renewal_prior_contract
}

pub fn check_fence() {
    let stale = confirmation_takeover_effects(DesktopTakeover::Stale);
    let exhausted = confirmation_takeover_effects(DesktopTakeover::ClearDeadlineAndRefuse);
    let fresh = confirmation_takeover_effects(DesktopTakeover::Advance(9));
    assert(stale == ConfirmationFencePlan::Refuse && exhausted == ConfirmationFencePlan::ClearAndRefuse(ConfirmationFenceEffect::ClearDeadline) && (fresh matches ConfirmationFencePlan::Advance(steps) && steps@[0] == ConfirmationFenceEffect::ClearDeadline && steps@[1] == ConfirmationFenceEffect::SetRevision(9) && steps@[2] == ConfirmationFenceEffect::ClearChallenges && steps@[3] == ConfirmationFenceEffect::Notify)); // checks confirmation_takeover_effects_rule as confirmation-fence with desktop_confirmation_effects_client::check_fence in desktop_confirmation_effects::confirmation_takeover_effects_contract
}

pub fn check_tombstone() {
    let written = confirmation_tombstone(true, 7u64, 9u64);
    let idle = confirmation_tombstone(false, 7u64, 9u64);
    assert(written == Some(ConfirmationRecord { version: 1, receiver: 7u64, owner: 9u64, retired: true }) && idle.is_none()); // checks confirmation_tombstone_rule as confirmation-tombstone with desktop_confirmation_effects_client::check_tombstone in desktop_confirmation_effects::confirmation_tombstone_contract
}

pub fn check_active_record() {
    let record = confirmation_record(7u64, 9u64);
    assert(record == ConfirmationRecord { version: 1, receiver: 7u64, owner: 9u64, retired: false }); // checks confirmation_record_rule as confirmation-active-record with desktop_confirmation_effects_client::check_active_record in desktop_confirmation_effects::confirmation_record_contract
}

pub fn check_install() {
    let fresh = confirmation_install(ConfirmMode::Fresh, 7u64, true);
    let renewal = confirmation_install(ConfirmMode::Renewal, 9u64, true);
    assert(fresh == (Some(7u64), false) && renewal == (Some(9u64), true)); // checks confirmation_install_rule as confirmation-install with desktop_confirmation_effects_client::check_install in desktop_confirmation_effects::confirmation_install_contract
}

pub fn check_expiry() {
    let fresh = confirmation_expiry(Some(1), None, ConfirmMode::Fresh);
    let renewal = confirmation_expiry(Some(1), Some(1), ConfirmMode::Renewal);
    let expired_prior = confirmation_expiry(Some(1), None, ConfirmMode::Renewal);
    let expired_challenge = confirmation_expiry(Some(0), Some(1), ConfirmMode::Renewal);
    assert(!fresh && !renewal && expired_prior && expired_challenge); // checks confirmation_expiry_rule as confirmation-expiry with desktop_confirmation_effects_client::check_expiry in desktop_confirmation_effects::confirmation_expiry_contract
}

pub fn check_receipt() {
    let receipt = confirmation_challenge_receipt(7u64, 9);
    assert(receipt == (7u64, 9u64)); // checks confirmation_challenge_receipt_rule as confirmation-receipt with desktop_confirmation_effects_client::check_receipt in desktop_confirmation_effects::confirmation_challenge_receipt_contract
}

pub fn check_prior_lease() {
    let held = confirmation_prior_lease(&Some(7u64));
    let missing = confirmation_prior_lease(&None::<u64>);
    assert(held && !missing); // checks confirmation_prior_lease_rule as confirmation-prior-lease with desktop_confirmation_effects_client::check_prior_lease in desktop_confirmation_effects::confirmation_prior_lease_contract
}

pub fn check_marker() {
    let writes = confirmation_marker_effects(7u64);
    assert((writes@[0] matches FloorMarkerEffect::Write { path, bytes } && path == 7 && bytes@ == b"cma-desktop-owner-v1\n"@) && (writes@[1] matches FloorMarkerEffect::SyncParent(path) && path == 7)); // checks confirmation_marker_effects_rule as confirmation-marker with desktop_confirmation_effects_client::check_marker in desktop_confirmation_effects::confirmation_marker_effects_contract
}

pub fn check_floor() {
    let effects = confirmation_floor_effects(b"record", 7u64, 9u64);
    assert((effects@[0] matches FloorSaveEffect::Write(data) && data@ == b"record"@) && (effects@[1] is SyncFile) && (effects@[2] matches FloorSaveEffect::Rename { from, to } && from == 7 && to == 9)); // checks confirmation_floor_effects_rule as confirmation-floor with desktop_confirmation_effects_client::check_floor in desktop_confirmation_effects::confirmation_floor_effects_contract
}

pub fn check_paths() {
    let paths = confirmation_floor_paths();
    assert(paths.0@ == "activated"@ && paths.1@ == "floor.json"@); // checks confirmation_floor_paths_rule as confirmation-paths with desktop_confirmation_effects_client::check_paths in desktop_confirmation_effects::confirmation_floor_paths_contract
}

pub fn check_prior_clock() {
    let renew = confirmation_prior_clock(Some(1), ConfirmMode::Renewal);
    let expired = confirmation_prior_clock(Some(0), ConfirmMode::Renewal);
    let fresh = confirmation_prior_clock(Some(1), ConfirmMode::Fresh);
    assert(renew && !expired && !fresh); // checks confirmation_prior_clock_rule as confirmation-prior-clock with desktop_confirmation_effects_client::check_prior_clock in desktop_confirmation_effects::confirmation_prior_clock_contract
}

pub fn check_removed() {
    let present = confirmation_removed_nonce(Some(7u64));
    let absent = confirmation_removed_nonce(None::<u64>);
    assert(present == Ok(7u64) && absent.is_err()); // checks confirmation_removed_nonce_rule as confirmation-removed with desktop_confirmation_effects_client::check_removed in desktop_confirmation_effects::confirmation_removed_nonce_contract
}

}
