use cma_runtime::desktop_admission::{DesktopReceiverIdentity, DesktopSession};
use cma_runtime::desktop_custody::*;

const FLOOR: DesktopFloor<'static> = DesktopFloor {
    format: 1,
    receiver: DesktopReceiverIdentity {
        sandbox: "sandbox",
        generation: 2,
        home: None,
        boot: "boot",
    },
    owner: DesktopSession {
        sandbox: "sandbox",
        runtime: "runtime",
        boot: Some("boot"),
        session: "session",
        epoch: 7,
    },
    issued_ms: 100,
    expires_ms: 200,
    retired: false,
};

#[test]
fn desktop_initial_contract() {
    assert_eq!(
        desktop_initial_custody::<u64>(Ok(None)),
        InitialDesktopFloor {
            record: None,
            poisoned: false,
            legacy_closed: false
        }
    );
    assert_eq!(
        desktop_initial_custody(Ok(Some(7u64))),
        InitialDesktopFloor {
            record: Some(7),
            poisoned: false,
            legacy_closed: true
        }
    );
    assert_eq!(
        desktop_initial_custody::<u64>(Err(())),
        InitialDesktopFloor {
            record: None,
            poisoned: true,
            legacy_closed: true
        }
    );
}

#[test]
fn desktop_equality_contract() {
    assert!(desktop_floor_equal(FLOOR, FLOOR));
    for changed in [
        DesktopFloor { format: 2, ..FLOOR },
        DesktopFloor {
            expires_ms: 201,
            ..FLOOR
        },
        DesktopFloor {
            issued_ms: 101,
            ..FLOOR
        },
        DesktopFloor {
            retired: true,
            ..FLOOR
        },
        DesktopFloor {
            receiver: DesktopReceiverIdentity {
                home: Some("other"),
                ..FLOOR.receiver
            },
            ..FLOOR
        },
        DesktopFloor {
            owner: DesktopSession {
                epoch: 8,
                ..FLOOR.owner
            },
            ..FLOOR
        },
    ] {
        assert!(!desktop_floor_equal(FLOOR, changed));
    }
}

#[test]
fn desktop_retained_contract() {
    assert!(desktop_retained_custody(Some(FLOOR), Ok(Some(FLOOR))));
    assert!(desktop_retained_custody(None, Ok(None)));
    assert!(!desktop_retained_custody(Some(FLOOR), Ok(None)));
    assert!(!desktop_retained_custody(None, Ok(Some(FLOOR))));
    assert!(!desktop_retained_custody(None, Err(())));
}

#[test]
fn desktop_write_contract() {
    assert!(desktop_floor_write_required(None, FLOOR));
    assert!(!desktop_floor_write_required(Some(FLOOR), FLOOR));
    assert!(desktop_floor_write_required(
        Some(FLOOR),
        DesktopFloor {
            retired: true,
            ..FLOOR
        }
    ));
}

#[test]
fn desktop_namespace_contract() {
    assert!(desktop_floor_namespace(true, false));
    assert!(!desktop_floor_namespace(true, true));
    assert!(!desktop_floor_namespace(false, false));
}

#[test]
fn desktop_marker_contract() {
    assert!(desktop_floor_marker_matches(b"cma-desktop-owner-v1\n"));
    assert!(!desktop_floor_marker_matches(b"cma-desktop-owner-v1"));
    assert!(!desktop_floor_marker_matches(b"cma-desktop-owner-v2\n"));
}

#[test]
fn desktop_format_contract() {
    assert!(desktop_floor_format(1));
    assert!(!desktop_floor_format(0));
    assert!(!desktop_floor_format(2));
}

#[test]
fn desktop_floor_owner_contract() {
    assert!(desktop_floor_owner(FLOOR.receiver, FLOOR.owner));
    assert!(!desktop_floor_owner(
        DesktopReceiverIdentity {
            generation: 0,
            ..FLOOR.receiver
        },
        FLOOR.owner
    ));
    assert!(!desktop_floor_owner(
        DesktopReceiverIdentity {
            boot: "other",
            ..FLOOR.receiver
        },
        FLOOR.owner
    ));
    assert!(!desktop_floor_owner(
        DesktopReceiverIdentity {
            boot: "",
            ..FLOOR.receiver
        },
        DesktopSession {
            boot: None,
            ..FLOOR.owner
        }
    ));
}

#[test]
fn desktop_size_contract() {
    assert!(desktop_floor_size(8192));
    assert!(!desktop_floor_size(8193));
    assert!(!desktop_floor_size(u64::MAX));
}

#[test]
fn desktop_create_contract() {
    assert_eq!(
        desktop_floor_create(FloorCreateObservation::Created(17u64)),
        FloorCreateStep::Use(17)
    );
    assert_eq!(
        desktop_floor_create::<u64>(FloorCreateObservation::Occupied),
        FloorCreateStep::Retry
    );
    assert_eq!(
        desktop_floor_create::<u64>(FloorCreateObservation::Unavailable),
        FloorCreateStep::Refuse
    );
}

#[test]
fn desktop_session_contract() {
    assert_eq!(
        desktop_session_step(false, 7, 7, true, Some(17u64)),
        DesktopSessionStep::CheckOwner(17)
    );
    assert_eq!(
        desktop_session_step(false, 8, 7, false, Some(17u64)),
        DesktopSessionStep::Refuse
    );
    assert_eq!(
        desktop_session_step(true, 7, 7, false, Some(17u64)),
        DesktopSessionStep::Refuse
    );
    assert_eq!(
        desktop_session_step::<u64>(false, 7, 7, false, None),
        DesktopSessionStep::Legacy
    );
    assert_eq!(
        desktop_session_step::<u64>(false, 7, 7, true, None),
        DesktopSessionStep::Refuse
    );
}

#[test]
fn desktop_finish_contract() {
    assert!(desktop_finish_revision(7, 7));
    assert!(!desktop_finish_revision(8, 7));
}

#[test]
fn desktop_revision_contract() {
    assert_eq!(desktop_next_revision(7), Some(8));
    assert_eq!(desktop_next_revision(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(desktop_next_revision(u64::MAX), None);
}

#[test]
fn desktop_retire_contract() {
    assert_eq!(desktop_retire_floor(Some(7u64)), Some((7, true)));
    assert_eq!(desktop_retire_floor::<u64>(None), None);
}

#[test]
fn desktop_observe_contract() {
    assert!(desktop_observe_custody(false));
    assert!(!desktop_observe_custody(true));
}
