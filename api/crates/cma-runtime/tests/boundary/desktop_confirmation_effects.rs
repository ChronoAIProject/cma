use cma_runtime::desktop_admission::{DesktopReceiverIdentity, DesktopSession};
use cma_runtime::desktop_admission_plan::DesktopTakeover;
use cma_runtime::desktop_confirmation_effects::*;
use cma_runtime::desktop_floor_observation::ConfirmMode;

#[test]
fn confirmation_challenge_contract() {
    let owner = DesktopSession {
        sandbox: "sbx",
        runtime: "runtime",
        boot: Some("boot"),
        session: "owner",
        epoch: 7,
    };
    let accepted = confirmation_challenge(Some(1), "sbx", "runtime", owner);
    let expired = confirmation_challenge(Some(0), "sbx", "runtime", owner);
    let other = confirmation_challenge(Some(1), "sbx", "other", owner);
    assert!(accepted && !expired && !other);
}

#[test]
fn confirmation_live_contract() {
    let owner = DesktopSession {
        sandbox: "sbx",
        runtime: "runtime",
        boot: Some("boot"),
        session: "owner",
        epoch: 7,
    };
    let receiver = DesktopReceiverIdentity {
        sandbox: "sbx",
        generation: 1,
        home: Some("home"),
        boot: "boot",
    };
    let retained = Some((receiver, owner, false));
    let accepted = confirmation_live(false, Some(1), retained, receiver, owner);
    let poisoned = confirmation_live(true, Some(1), retained, receiver, owner);
    let ended = confirmation_live(
        false,
        Some(1),
        Some((receiver, owner, true)),
        receiver,
        owner,
    );
    assert!(accepted && !poisoned && !ended);
}

#[test]
fn confirmation_renewal_prior_contract() {
    let owner = DesktopSession {
        sandbox: "sbx",
        runtime: "runtime",
        boot: Some("boot"),
        session: "owner",
        epoch: 7,
    };
    let exact = confirmation_renewal_prior(owner, owner);
    let different = confirmation_renewal_prior(owner, DesktopSession { epoch: 8, ..owner });
    assert!(exact && !different);
}

#[test]
fn confirmation_takeover_effects_contract() {
    let stale = confirmation_takeover_effects(DesktopTakeover::Stale);
    let exhausted = confirmation_takeover_effects(DesktopTakeover::ClearDeadlineAndRefuse);
    let fresh = confirmation_takeover_effects(DesktopTakeover::Advance(9));
    assert!(
        stale == ConfirmationFencePlan::Refuse
            && exhausted
                == ConfirmationFencePlan::ClearAndRefuse(ConfirmationFenceEffect::ClearDeadline)
            && fresh
                == ConfirmationFencePlan::Advance([
                    ConfirmationFenceEffect::ClearDeadline,
                    ConfirmationFenceEffect::SetRevision(9),
                    ConfirmationFenceEffect::ClearChallenges,
                    ConfirmationFenceEffect::Notify
                ])
    );
}

#[test]
fn confirmation_tombstone_contract() {
    let written = confirmation_tombstone(true, 7u64, 9u64);
    let idle = confirmation_tombstone(false, 7u64, 9u64);
    assert!(
        written
            == Some(ConfirmationRecord {
                version: 1,
                receiver: 7u64,
                owner: 9u64,
                retired: true
            })
            && idle.is_none()
    );
}

#[test]
fn confirmation_record_contract() {
    let record = confirmation_record(7u64, 9u64);
    assert!(
        record
            == ConfirmationRecord {
                version: 1,
                receiver: 7u64,
                owner: 9u64,
                retired: false
            }
    );
}

#[test]
fn confirmation_install_contract() {
    let fresh = confirmation_install(ConfirmMode::Fresh, 7u64, true);
    let renewal = confirmation_install(ConfirmMode::Renewal, 9u64, true);
    assert!(fresh == (Some(7u64), false) && renewal == (Some(9u64), true));
}

#[test]
fn confirmation_expiry_contract() {
    let fresh = confirmation_expiry(Some(1), None, ConfirmMode::Fresh);
    let renewal = confirmation_expiry(Some(1), Some(1), ConfirmMode::Renewal);
    let expired_prior = confirmation_expiry(Some(1), None, ConfirmMode::Renewal);
    let expired_challenge = confirmation_expiry(Some(0), Some(1), ConfirmMode::Renewal);
    assert!(!fresh && !renewal && expired_prior && expired_challenge);
}

#[test]
fn confirmation_challenge_receipt_contract() {
    let receipt = confirmation_challenge_receipt(7u64, 9);
    assert!(receipt == (7u64, 9u64));
}

#[test]
fn confirmation_prior_lease_contract() {
    let held = confirmation_prior_lease(&Some(7u64));
    let missing = confirmation_prior_lease(&None::<u64>);
    assert!(held && !missing);
}

#[test]
fn confirmation_marker_effects_contract() {
    let writes = confirmation_marker_effects(7u64);
    assert!(
        writes
            == [
                FloorMarkerEffect::Write {
                    path: 7u64,
                    bytes: b"cma-desktop-owner-v1\n"
                },
                FloorMarkerEffect::SyncParent(7u64)
            ]
    );
}

#[test]
fn confirmation_floor_effects_contract() {
    let effects = confirmation_floor_effects(b"record", 7u64, 9u64);
    assert!(
        effects
            == [
                FloorSaveEffect::Write(b"record"),
                FloorSaveEffect::SyncFile,
                FloorSaveEffect::Rename {
                    from: 7u64,
                    to: 9u64
                }
            ]
    );
}

#[test]
fn confirmation_floor_paths_contract() {
    let paths = confirmation_floor_paths();
    assert!(paths == ("activated", "floor.json"));
}

#[test]
fn confirmation_prior_clock_contract() {
    let renew = confirmation_prior_clock(Some(1), ConfirmMode::Renewal);
    let expired = confirmation_prior_clock(Some(0), ConfirmMode::Renewal);
    let fresh = confirmation_prior_clock(Some(1), ConfirmMode::Fresh);
    assert!(renew && !expired && !fresh);
}

#[test]
fn confirmation_removed_nonce_contract() {
    let present = confirmation_removed_nonce(Some(7u64));
    let absent = confirmation_removed_nonce(None::<u64>);
    assert!(present == Ok(7u64) && absent.is_err());
}
