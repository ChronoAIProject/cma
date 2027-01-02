use cma_sandbox_domain::lease::{
    startup_custody::{
        custody_request, same_lease, same_start, start_is_live, startup_custody, CustodyRequest,
        StartupCustody,
    },
    ActiveOpLease,
};
use serde_json::{from_value, json, Value};

fn stored() -> Value {
    json!({
        "op_id": "start-1", "op_kind": "start_agent", "op_fence": 7, "admitted_fence": 3,
        "owner_member": "member-a", "lease_until_ms": 200, "deadline_at_ms": 1_000,
        "phase": "executing",
    })
}

fn with(field: &str, value: Value) -> ActiveOpLease {
    let mut lease = stored();
    lease[field] = value;
    from_value(lease).unwrap()
}

fn lease() -> ActiveOpLease {
    from_value(stored()).unwrap()
}

#[test]
fn only_the_exact_incumbent_renews_a_live_start() {
    use CustodyRequest::{Read, Recover, Renew};
    let held = lease();
    let ask = |request: CustodyRequest<'_>, now| startup_custody(&held, Some(&held), request, now);
    assert_eq!(ask(Read, 199), StartupCustody::Held);
    assert_eq!(
        ask(Renew(&held), 199),
        StartupCustody::Renewed(with("lease_until_ms", json!(5_199)))
    );
    // A copy from before or after another renewal is not the incumbent.
    for until in [150, 201] {
        let other = with("lease_until_ms", json!(until));
        assert!(!same_lease(&other, &held));
        assert_eq!(
            startup_custody(&held, Some(&held), Renew(&other), 100),
            StartupCustody::Refused,
        );
    }
    // The stored form of the original fence counts for the incumbent.
    let first = with("admitted_fence", json!(7));
    let mut plain = stored();
    plain.as_object_mut().unwrap().remove("admitted_fence");
    let plain: ActiveOpLease = from_value(plain).unwrap();
    assert!(same_start(&first, &plain) && !same_lease(&first, &plain));
    assert_eq!(
        startup_custody(&first, Some(&plain), Read, 100),
        StartupCustody::Held
    );
    assert_eq!(
        startup_custody(&first, Some(&plain), Renew(&first), 100),
        StartupCustody::Refused
    );
    for request in [Read, Recover, Renew(&held)] {
        assert_eq!(
            startup_custody(&held, None, request, 100),
            StartupCustody::Refused
        );
    }
    // A renewal never shortens the lease.
    let long = with("lease_until_ms", json!(5_101));
    assert_eq!(
        startup_custody(&long, Some(&long), Renew(&long), 100),
        StartupCustody::Refused
    );
}

#[test]
fn a_renewal_is_never_a_recovery() {
    let held = lease();
    for recovery in [false, true] {
        let request = custody_request(Some(&held), recovery);
        assert!(matches!(request, CustodyRequest::Renew(incumbent) if incumbent == &held));
    }
    assert!(matches!(
        custody_request(None, true),
        CustodyRequest::Recover
    ));
    assert!(matches!(custody_request(None, false), CustodyRequest::Read));
}

#[test]
fn every_field_but_the_end_belongs_to_the_claim() {
    let claimed = lease();
    assert!(same_start(&claimed, &with("lease_until_ms", json!(900))));
    for (field, value) in [
        ("op_id", json!("start-2")),
        ("op_kind", json!("restart_agent")),
        ("op_fence", json!(8)),
        ("admitted_fence", json!(4)),
        ("owner_member", json!("member-b")),
        ("deadline_at_ms", json!(1_001)),
        ("phase", json!("fencing_rollback")),
    ] {
        let other = with(field, value);
        assert!(!same_start(&claimed, &other), "{field}");
        assert_eq!(
            startup_custody(&claimed, Some(&other), CustodyRequest::Recover, 100),
            StartupCustody::Refused,
            "{field}"
        );
    }
    let stop = with("op_kind", json!("stop_agent"));
    assert!(!same_start(&stop, &stop));
}

#[test]
fn an_end_equal_to_now_is_too_late() {
    let held = lease();
    assert!(start_is_live(&held, false, 199) && start_is_live(&held, true, 199));
    assert!(!start_is_live(&held, false, 200) && !start_is_live(&held, true, 200));
    let late = with("lease_until_ms", json!(2_000));
    assert!(start_is_live(&late, false, 999) && !start_is_live(&late, false, 1_000));
    assert_eq!(
        startup_custody(&late, Some(&late), CustodyRequest::Recover, 1_000),
        StartupCustody::Held
    );
    for request in [CustodyRequest::Read, CustodyRequest::Renew(&late)] {
        assert_eq!(
            startup_custody(&late, Some(&late), request, 1_000),
            StartupCustody::Refused
        );
    }
    let rollback = with("phase", json!("fencing_rollback"));
    assert!(!start_is_live(&rollback, false, 100) && start_is_live(&rollback, true, 100));
}
