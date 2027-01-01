use super::home_dispatch::unbound_home;
use super::retained_decisions::sandbox;
use super::retained_revive_readback::unreachable_session;
use cma_core_store::sandbox_transactions::operator_recovery::{
    admission_event_filter, proved_admission, recovered_parent, OperatorRecoveryCalls,
};
use cma_core_store::sandbox_transactions::operator_recovery_rules::{
    admission_event_is_proved, operator_admission_is_proved, operator_recovery_step,
    original_lease_is_restored, OperatorAdmission, RecoveryStep,
};
use cma_core_store::sandbox_transactions::retirement_seal::RetirementParent;
use cma_core_store::sandbox_transactions::ApplyError;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, SandboxStatus};
use layer2_core::sandbox::store::{operator_retirement_operation_id, SandboxStoreError};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, serialize_to_document, Bson, Document};

const ACCEPTED: i64 = 1_790_000_000_000;
pub(super) const AT: &str = "2026-10-01T00:00:00Z";
const UNPROVEN: &str = "unproven operator retirement admission";

/// The Sandbox before the operator retired it.
fn predecessor() -> Sandbox {
    let mut sandbox = sandbox();
    sandbox.status = SandboxStatus::Paused;
    sandbox
}

/// The parent as the first step of the old admission left it.
pub(super) fn retiring() -> RetirementParent {
    let original = predecessor();
    let operation = operator_retirement_operation_id(&original);
    let lease = ActiveOpLease::successor(
        None,
        operation.clone(),
        MajorOpKind::RetireSandbox,
        "member-a".into(),
        ACCEPTED,
    )
    .unwrap();
    let mut aggregate = original.clone();
    aggregate.status = SandboxStatus::Retiring;
    aggregate.revision += 1;
    aggregate.updated_at = AT.into();
    aggregate.hydrate_operation_lease(Some(lease.clone()));
    let revision = i64::try_from(aggregate.revision).unwrap();
    let row = doc! {
        "_id": original.id.as_str(),
        "status": "retiring",
        "revision": revision,
        "last_seq": 4_i64,
        "op_lease": serialize_to_document(&lease).unwrap(),
        "record": {"status": "retiring", "name": "kept"},
        "operator_retirement_admission": {
            "op_id": operation,
            "op_fence": 1_i64,
            "predecessor": {
                "status": "paused",
                "revision": i64::try_from(original.revision).unwrap(),
                "op_lease": Bson::Null,
            },
        },
    };
    RetirementParent {
        status: SandboxStatus::Retiring,
        revision,
        lease: Some(lease),
        row,
        aggregate,
    }
}

fn calls() -> OperatorRecoveryCalls {
    OperatorRecoveryCalls {
        admitted_lease: |request, status, previous| {
            assert_eq!(status, SandboxStatus::Paused);
            ActiveOpLease::successor(
                previous,
                request.op_id.to_owned(),
                MajorOpKind::RetireSandbox,
                request.member.to_owned(),
                request.now_ms,
            )
        },
        slot_release_origin: |row, receipt| {
            assert_eq!(row.get_str("status").unwrap(), "retiring");
            Ok(doc! {"op_id": &receipt.op_id})
        },
        unbound_home: |_, original| {
            assert_eq!(original.status, SandboxStatus::Paused);
            Ok(None)
        },
    }
}

/// No step of another owner may run.
fn unread() -> OperatorRecoveryCalls {
    OperatorRecoveryCalls {
        admitted_lease: |_, _, _| panic!("the request was admitted again"),
        slot_release_origin: |_, _| panic!("the owner slot was read"),
        unbound_home: |_, _| panic!("the Home was read"),
    }
}

fn corrupt_text<T>(result: Result<T, ApplyError>) -> String {
    match result {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(text))) => text,
        Err(other) => panic!("another refusal: {other:?}"),
        Ok(_) => panic!("the admission was accepted"),
    }
}

fn admission(row: &mut Document) -> &mut Document {
    row.get_document_mut("operator_retirement_admission")
        .unwrap()
}

#[test]
fn only_the_own_retirement_is_replayed_or_prepared() {
    let step = |lease, sealed| operator_recovery_step(lease, "retire", 3, sealed);
    let own = (MajorOpKind::RetireSandbox, "retire", 3);
    assert_eq!(step(Some(own), true), RecoveryStep::Replay);
    assert_eq!(step(Some(own), false), RecoveryStep::Prepare);
    for lease in [
        None,
        Some((MajorOpKind::PauseSandbox, "retire", 3)),
        Some((MajorOpKind::RetireSandbox, "retire ", 3)),
        Some((MajorOpKind::RetireSandbox, "retire", 2)),
        Some((MajorOpKind::RetireSandbox, "retire", 4)),
    ] {
        for sealed in [false, true] {
            assert_eq!(step(lease, sealed), RecoveryStep::Conflict);
        }
    }
}

#[test]
fn every_part_of_an_admission_is_needed() {
    let facts = || OperatorAdmission {
        status: SandboxStatus::Retiring,
        revision: 8,
        predecessor_revision: 7,
        derived_operation: "retire",
        admitted_operation: "retire",
        admitted_fence: 3,
        lease_operation: "retire",
        lease_fence: 3,
        expected_debts: false,
        no_effect_proofs: false,
    };
    assert!(operator_admission_is_proved(&facts()));
    let changes: [fn(&mut OperatorAdmission<'_>); 10] = [
        |facts| facts.status = SandboxStatus::Retired,
        |facts| facts.revision = 7,
        |facts| facts.revision = 9,
        |facts| (facts.predecessor_revision, facts.revision) = (u64::MAX, 0),
        |facts| facts.derived_operation = "other",
        |facts| facts.admitted_operation = "other",
        |facts| facts.lease_operation = "other",
        |facts| facts.admitted_fence = 4,
        |facts| facts.expected_debts = true,
        |facts| facts.no_effect_proofs = true,
    ];
    for change in changes {
        let mut changed = facts();
        change(&mut changed);
        assert!(!operator_admission_is_proved(&changed));
    }
}

#[test]
fn a_request_without_a_lease_is_compared_with_nothing() {
    assert!(original_lease_is_restored(Some(&3), &3, |a, b| a == b));
    assert!(!original_lease_is_restored(Some(&2), &3, |a, b| a == b));
    assert!(!original_lease_is_restored(None, &3, |_, _| panic!(
        "nothing is compared"
    )));
}

#[test]
fn only_the_recorded_change_of_status_proves_an_admission() {
    use SandboxStatus::{Active, Paused, Retired, Retiring};
    let proved = |event, change| admission_event_is_proved(event, change, "sbx_lifecycle", Paused);
    assert!(proved("sbx_lifecycle", Some((Paused, Retiring))));
    assert!(!proved("sbx_other", Some((Paused, Retiring))));
    assert!(!proved("sbx_lifecycle", Some((Active, Retiring))));
    assert!(!proved("sbx_lifecycle", Some((Paused, Retired))));
    assert!(!proved("sbx_lifecycle", None));
}

#[test]
fn a_changed_admission_is_never_completed() {
    let proved = proved_admission(&retiring(), &calls()).unwrap();
    assert_eq!(proved.receipt.accepted_at_ms, ACCEPTED);
    assert_eq!(proved.receipt.op_fence, 1);
    assert_eq!(proved.previous_lease, Bson::Null);
    assert_eq!(proved.predecessor.revision, predecessor().revision);
    assert_eq!(proved.predecessor.status, SandboxStatus::Paused);
    assert_eq!(proved.predecessor.operation_lease(), None);

    // A changed record is refused before the request is admitted again.
    let changes: [fn(&mut RetirementParent); 9] = [
        |parent| parent.lease = None,
        |parent| parent.status = SandboxStatus::Retired,
        |parent| parent.aggregate.revision += 1,
        |parent| {
            admission(&mut parent.row).insert("op_id", "other");
        },
        |parent| {
            admission(&mut parent.row).insert("op_fence", 2_i64);
        },
        |parent| {
            let stored = admission(&mut parent.row)
                .get_document_mut("predecessor")
                .unwrap();
            stored.insert("revision", 3_i64);
        },
        |parent| {
            let stored = admission(&mut parent.row)
                .get_document_mut("predecessor")
                .unwrap();
            stored.remove("op_lease");
        },
        |parent| {
            parent
                .row
                .insert("retirement_expected_debt_groups", Bson::Null);
        },
        |parent| {
            parent.row.insert("retirement_no_effect_proofs", Bson::Null);
        },
    ];
    for change in changes {
        let mut parent = retiring();
        change(&mut parent);
        assert_eq!(corrupt_text(proved_admission(&parent, &unread())), UNPROVEN);
    }

    // A lease that the original request does not give again is refused as well.
    let leases: [fn(&mut ActiveOpLease); 4] = [
        |lease| lease.lease_until_ms += 1,
        |lease| lease.deadline_at_ms += 1,
        |lease| lease.deadline_at_ms = i64::MIN,
        |lease| lease.owner_member = "member-b".into(),
    ];
    for change in leases {
        let mut parent = retiring();
        change(parent.lease.as_mut().unwrap());
        let refusing = OperatorRecoveryCalls {
            admitted_lease: |request, _, _| {
                let mut lease = retiring().lease.unwrap();
                assert_ne!(request.now_ms, i64::MIN);
                lease.op_id = request.op_id.to_owned();
                Some(lease)
            },
            ..unread()
        };
        assert_eq!(corrupt_text(proved_admission(&parent, &refusing)), UNPROVEN);
    }
    let refused = OperatorRecoveryCalls {
        admitted_lease: |_, _, _| None,
        ..unread()
    };
    assert_eq!(
        corrupt_text(proved_admission(&retiring(), &refused)),
        UNPROVEN
    );

    // A record that cannot be read keeps the decoder's own text.
    let mut unreadable = retiring();
    unreadable.row.remove("operator_retirement_admission");
    assert_ne!(
        corrupt_text(proved_admission(&unreadable, &unread())),
        UNPROVEN
    );
}

#[test]
fn the_event_of_an_admission_is_named_exactly() {
    let mut parent = retiring();
    assert_eq!(
        admission_event_filter(&parent, &predecessor()).unwrap(),
        doc! {
            "sandbox_id": "sbx_lifecycle",
            "record.kind": {"type": "status_changed", "from": "paused", "to": "retiring"},
            "record.appended_at": AT,
            "seq": {"$lte": 4_i64},
        }
    );
    parent.row.remove("last_seq");
    corrupt_text(admission_event_filter(&parent, &predecessor()));
}

#[test]
fn a_proved_admission_keeps_its_original_lease() {
    let parent = retiring();
    let lease = parent.row.get_document("op_lease").unwrap().clone();
    let marker = parent
        .row
        .get_document("operator_retirement_admission")
        .unwrap()
        .clone();
    let operation = lease.get_str("op_id").unwrap().to_owned();
    let revision = parent.revision;
    let recover = |calls: &OperatorRecoveryCalls| {
        let parent = retiring();
        let proved = proved_admission(&parent, calls).unwrap();
        recovered_parent(parent, proved, calls)
    };
    let recovered = recover(&calls()).unwrap();
    let write = &recovered.deferred_parent;
    assert_eq!(
        write.admission_guard,
        doc! {
            "owner": "owner",
            "revision": revision,
            "op_lease": &lease,
            "operator_retirement_admission": marker,
            "retirement_seal": {"$exists": false},
        }
    );
    let fields = doc! {
        "owner_slot_released": true,
        "owner_slot_release_origin": {"op_id": &operation},
        "work_pending": false,
        "work_lease_expires_at": Bson::Null,
    };
    assert_eq!(write.set_fields, fields);
    assert!(write.unset_fields.is_empty());
    assert_eq!(write.previous_status, SandboxStatus::Retiring);
    assert_eq!((write.current_fence, write.previous_seq), (Some(1), 4));
    assert!(write.retiring_sandbox.lifecycle.owner_slot_released);
    assert_eq!(write.retiring_sandbox.status, SandboxStatus::Retiring);
    assert_eq!(write.retiring_sandbox.lifecycle.home, None);

    // The inventory reads the predecessor, the parent write the retiring row.
    let mut previous = retiring().row;
    previous.insert("op_lease", Bson::Null);
    previous.insert("status", "paused");
    previous.insert("record", doc! {"status": "paused", "name": "kept"});
    assert_eq!(recovered.previous, previous);
    let mut released = retiring().row;
    released.insert("owner_slot_released", true);
    assert_eq!(recovered.retiring_parent, released);

    let with_home = OperatorRecoveryCalls {
        unbound_home: |_, _| Ok(Some(unbound_home())),
        ..calls()
    };
    let write = recover(&with_home).unwrap().deferred_parent;
    let mut expected = fields;
    expected.insert(
        "record.lifecycle.home",
        serialize_to_document(&unbound_home()).unwrap(),
    );
    assert_eq!(write.set_fields, expected);
    assert_eq!(
        write.retiring_sandbox.lifecycle.home.as_deref(),
        Some(&unbound_home())
    );

    // The owner slot is read first, so its refusal wins over the Home.
    let refused = OperatorRecoveryCalls {
        slot_release_origin: |_, _| Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        unbound_home: |_, _| panic!("the Home was read"),
        ..calls()
    };
    assert!(matches!(
        recover(&refused),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}

#[tokio::test]
async fn an_unproved_admission_reads_no_event() {
    let (_, store, mut session) = unreachable_session().await;
    let mut unproved = retiring();
    unproved.status = SandboxStatus::Retired;
    let refused = store
        .recover_operator_retirement(&mut session, unproved, &unread())
        .await;
    assert_eq!(corrupt_text(refused), UNPROVEN);
    // A proved admission still needs its event before any owner is asked.
    let unanswered = store
        .recover_operator_retirement(
            &mut session,
            retiring(),
            &OperatorRecoveryCalls {
                admitted_lease: calls().admitted_lease,
                ..unread()
            },
        )
        .await;
    assert!(matches!(unanswered, Err(ApplyError::Driver(_))));
}
