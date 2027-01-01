use cma_runtime::desktop_admission::*;

const OWNER: DesktopSession<'static> = DesktopSession {
    sandbox: "sandbox",
    runtime: "runtime",
    boot: Some("boot"),
    session: "session",
    epoch: 7,
};
const RECEIVER: DesktopReceiverIdentity<'static> = DesktopReceiverIdentity {
    sandbox: "sandbox",
    generation: 2,
    home: Some("home"),
    boot: "boot",
};

#[test]
fn desktop_same_session_contract() {
    assert!(same_desktop_session(OWNER, OWNER));
    assert!(!same_desktop_session(
        OWNER,
        DesktopSession { epoch: 6, ..OWNER }
    ));
    assert!(!same_desktop_session(
        OWNER,
        DesktopSession {
            boot: None,
            ..OWNER
        }
    ));
    assert!(!same_desktop_session(
        OWNER,
        DesktopSession {
            session: "other",
            ..OWNER
        }
    ));
    assert!(!same_desktop_session(
        OWNER,
        DesktopSession {
            runtime: "other",
            ..OWNER
        }
    ));
    assert!(!same_desktop_session(
        OWNER,
        DesktopSession {
            sandbox: "other",
            ..OWNER
        }
    ));
}

#[test]
fn desktop_same_receiver_contract() {
    assert!(same_desktop_receiver(RECEIVER, RECEIVER));
    assert!(!same_desktop_receiver(
        RECEIVER,
        DesktopReceiverIdentity {
            generation: 3,
            ..RECEIVER
        }
    ));
    assert!(!same_desktop_receiver(
        RECEIVER,
        DesktopReceiverIdentity {
            home: None,
            ..RECEIVER
        }
    ));
    assert!(!same_desktop_receiver(
        RECEIVER,
        DesktopReceiverIdentity {
            boot: "other",
            ..RECEIVER
        }
    ));
    assert!(!same_desktop_receiver(
        RECEIVER,
        DesktopReceiverIdentity {
            sandbox: "other",
            ..RECEIVER
        }
    ));
}

#[test]
fn desktop_owner_scope_contract() {
    assert!(desktop_owner_scope(OWNER, RECEIVER));
    assert!(desktop_owner_scope(
        DesktopSession {
            boot: None,
            ..OWNER
        },
        RECEIVER
    ));
    assert!(!desktop_owner_scope(
        DesktopSession {
            boot: Some("other"),
            ..OWNER
        },
        RECEIVER
    ));
    assert!(!desktop_owner_scope(
        DesktopSession {
            sandbox: "other",
            ..OWNER
        },
        RECEIVER
    ));
}

#[test]
fn desktop_challenge_target_contract() {
    assert!(desktop_challenge_target("sandbox", "runtime", OWNER));
    assert!(!desktop_challenge_target("other", "runtime", OWNER));
    assert!(!desktop_challenge_target("sandbox", "other", OWNER));
}

#[test]
fn desktop_deadline_contract() {
    assert!(!desktop_deadline_current(None));
    assert!(!desktop_deadline_current(Some(0)));
    assert!(desktop_deadline_current(Some(1)));
}

#[test]
fn desktop_challenge_capacity_contract() {
    assert!(desktop_challenge_available(0));
    assert!(desktop_challenge_available(15));
    assert!(!desktop_challenge_available(16));
    assert!(!desktop_challenge_available(usize::MAX));
}

#[test]
fn desktop_new_epoch_contract() {
    assert!(desktop_new_epoch(None, 1));
    assert!(desktop_new_epoch(Some(7), 8));
    assert!(!desktop_new_epoch(Some(7), 7));
    assert!(!desktop_new_epoch(Some(7), 6));
}

#[test]
fn desktop_renewal_window_contract() {
    assert!(desktop_renewal_window(Some((40, 60)), (40, 60)));
    assert!(desktop_renewal_window(Some((40, 60)), (41, 61)));
    assert!(!desktop_renewal_window(Some((40, 60)), (41, 59)));
    assert!(!desktop_renewal_window(Some((40, 60)), (39, 61)));
    assert!(!desktop_renewal_window(None, (41, 61)));
}

#[test]
fn desktop_revoke_contract() {
    assert!(desktop_can_revoke(Some((RECEIVER, OWNER)), RECEIVER, OWNER));
    assert!(!desktop_can_revoke(None, RECEIVER, OWNER));
    assert!(!desktop_can_revoke(
        Some((RECEIVER, OWNER)),
        DesktopReceiverIdentity {
            boot: "other",
            ..RECEIVER
        },
        OWNER
    ));
    assert!(!desktop_can_revoke(
        Some((RECEIVER, OWNER)),
        RECEIVER,
        DesktopSession { epoch: 8, ..OWNER }
    ));
}

#[test]
fn desktop_retired_contract() {
    assert!(desktop_revocation_retained(Some((OWNER, true)), OWNER));
    assert!(!desktop_revocation_retained(Some((OWNER, false)), OWNER));
    assert!(!desktop_revocation_retained(None, OWNER));
    assert!(!desktop_revocation_retained(
        Some((OWNER, true)),
        DesktopSession { epoch: 8, ..OWNER }
    ));
}

#[test]
fn desktop_live_floor_contract() {
    assert!(desktop_live_floor(
        Some((RECEIVER, OWNER, false)),
        RECEIVER,
        OWNER
    ));
    assert!(!desktop_live_floor(
        Some((RECEIVER, OWNER, true)),
        RECEIVER,
        OWNER
    ));
    assert!(!desktop_live_floor(None, RECEIVER, OWNER));
    assert!(!desktop_live_floor(
        Some((RECEIVER, OWNER, false)),
        RECEIVER,
        DesktopSession { epoch: 8, ..OWNER }
    ));
}
