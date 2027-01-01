use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::mutation_guard::{
    custody_unchanged, lease_unchanged, same_record, SandboxCustody, SandboxMutationGuard,
};
use cma_sandbox_domain::status::SandboxStatus;
use serde_json::{from_value, json, to_value};
use std::cell::Cell;

fn admitted() -> ActiveOpLease {
    ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1_000,
    )
    .unwrap()
}

fn altered(lease: &ActiveOpLease, field: &str, value: serde_json::Value) -> ActiveOpLease {
    let mut stored = to_value(lease).unwrap();
    stored[field] = value;
    from_value(stored).unwrap()
}

#[test]
fn a_lease_may_only_be_extended() {
    let first = admitted();
    let renewed = first.renew(2_000).unwrap();
    assert!(renewed.lease_until_ms > first.lease_until_ms);
    assert!(lease_unchanged(None, None));
    assert!(lease_unchanged(Some(&first), Some(&first)));
    assert!(lease_unchanged(Some(&first), Some(&renewed)));
    assert!(!lease_unchanged(Some(&renewed), Some(&first)));
    assert!(!lease_unchanged(Some(&first), None));
    assert!(!lease_unchanged(None, Some(&first)));

    let mut leases = vec![
        first.clone(),
        renewed.clone(),
        first.take_over("successor".into(), 2_000).unwrap(),
    ];
    for (field, value) in [
        ("op_id", json!("other")),
        ("op_kind", json!("update_sandbox_image")),
        ("op_fence", json!(2)),
        ("admitted_fence", json!(1)),
        ("owner_member", json!("other")),
        ("deadline_at_ms", json!(first.deadline_at_ms + 1)),
        ("phase", json!("fencing_rollback")),
    ] {
        let changed = altered(&renewed, field, value);
        assert!(!lease_unchanged(Some(&first), Some(&changed)), "{field}");
        leases.push(changed);
    }
    leases.push(altered(
        &first,
        "lease_until_ms",
        json!(first.lease_until_ms - 1),
    ));

    // The comparison that the store used before: equal once the later expiry is copied over.
    for captured in &leases {
        for current in &leases {
            let mut extended = captured.clone();
            extended.lease_until_ms = current.lease_until_ms;
            let expected =
                current.lease_until_ms >= captured.lease_until_ms && extended == *current;
            assert_eq!(lease_unchanged(Some(captured), Some(current)), expected);
        }
    }
}

type Custody<'a> = SandboxCustody<'a, String, Vec<u8>>;

fn unchanged(captured: &Custody<'_>, current: &Custody<'_>) -> bool {
    custody_unchanged(captured, current, String::eq, Vec::eq)
}

#[test]
fn every_captured_value_must_still_be_stored() {
    let (first, runtime, checkpoint) = (admitted(), "runtime".to_owned(), vec![1]);
    let renewed = first.renew(2_000).unwrap();
    let taken = first.take_over("successor".into(), 2_000).unwrap();
    let (other_runtime, other_checkpoint) = ("other".to_owned(), vec![2]);
    let stored = || Custody {
        id: "box",
        owner: "person",
        revision: 4,
        status: SandboxStatus::Reviving,
        lease: Some(&first),
        runtime: Some(&runtime),
        background_checkpoint: Some(&checkpoint),
        checkpoint_high_water: 2,
    };
    assert!(unchanged(&stored(), &stored()));
    let extended = Custody {
        lease: Some(&renewed),
        ..stored()
    };
    assert!(unchanged(&stored(), &extended));
    assert!(!unchanged(&extended, &stored()));

    let edits: [&dyn Fn(&mut Custody<'_>); 12] = [
        &|now| now.id = "other",
        &|now| now.owner = "other",
        &|now| now.revision = 5,
        &|now| now.revision = 3,
        &|now| now.status = SandboxStatus::Active,
        &|now| now.lease = None,
        &|now| now.runtime = None,
        &|now| now.background_checkpoint = None,
        &|now| now.checkpoint_high_water = 3,
        &|now| now.checkpoint_high_water = 1,
        &|now| now.id = "",
        &|now| now.owner = "",
    ];
    for (index, edit) in edits.iter().enumerate() {
        let mut current = stored();
        edit(&mut current);
        assert!(!unchanged(&stored(), &current), "edit {index}");
        assert!(!unchanged(&current, &stored()), "edit {index}");
    }
    for current in [
        Custody {
            lease: Some(&taken),
            ..stored()
        },
        Custody {
            runtime: Some(&other_runtime),
            ..stored()
        },
        Custody {
            background_checkpoint: Some(&other_checkpoint),
            ..stored()
        },
    ] {
        assert!(!unchanged(&stored(), &current));
    }
    assert!(same_record(None, None, String::eq));
    assert!(same_record(
        Some(&runtime),
        Some(&"runtime".to_owned()),
        String::eq
    ));
    assert!(!same_record(
        Some(&runtime),
        Some(&other_runtime),
        String::eq
    ));
    assert!(!same_record(Some(&runtime), None, String::eq));
    assert!(!same_record(None, Some(&runtime), String::eq));
}

#[test]
fn the_owned_guard_keeps_the_exact_capture() {
    struct Stored<'a>(Custody<'a>);

    impl<'a> From<&Stored<'a>> for Custody<'a> {
        fn from(stored: &Stored<'a>) -> Self {
            Custody { ..stored.0 }
        }
    }

    let (lease, runtime, checkpoint) = (admitted(), "runtime".to_owned(), vec![1, 2]);
    let renewed = lease.renew(2_000).unwrap();
    let stored = || Custody {
        id: "box",
        owner: "person",
        revision: 4,
        status: SandboxStatus::Reviving,
        lease: Some(&lease),
        runtime: Some(&runtime),
        background_checkpoint: Some(&checkpoint),
        checkpoint_high_water: 2,
    };
    let mut source = Stored(stored());
    let guard = SandboxMutationGuard::capture(&mut source);
    assert_eq!(guard.sandbox_id.as_str(), "box");
    assert_eq!(guard.owner.as_str(), "person");
    assert_eq!(guard.expected_revision, 4);
    assert_eq!(guard.status, SandboxStatus::Reviving);
    assert_eq!(guard.op_lease.as_ref(), Some(&lease));
    assert_eq!(guard.runtime.as_ref(), Some(&runtime));
    assert_eq!(guard.background_checkpoint.as_deref(), Some(&checkpoint));
    assert_eq!(guard.checkpoint_epoch_high_water, 2);
    assert!(guard.matches(&source));
    assert!(guard.matches(&Stored(Custody {
        lease: Some(&renewed),
        ..stored()
    })));
    assert!(!guard.matches(&Stored(Custody {
        background_checkpoint: Some(&vec![1, 3]),
        ..stored()
    })));
}

#[test]
fn the_records_are_compared_once_and_only_after_the_cheaper_values() {
    let (runtime, other, checkpoint) = ("runtime".to_owned(), "other".to_owned(), vec![1]);
    let stored = Custody {
        id: "box",
        owner: "person",
        revision: 4,
        status: SandboxStatus::Active,
        lease: None,
        runtime: Some(&runtime),
        background_checkpoint: Some(&checkpoint),
        checkpoint_high_water: 2,
    };
    let compared = |current: &Custody<'_>| {
        let (runtimes, checkpoints) = (Cell::new(0), Cell::new(0));
        let same = custody_unchanged(
            &stored,
            current,
            |left, right| {
                runtimes.set(runtimes.get() + 1);
                left == right
            },
            |left, right| {
                checkpoints.set(checkpoints.get() + 1);
                left == right
            },
        );
        (same, runtimes.get(), checkpoints.get())
    };
    assert_eq!(compared(&stored), (true, 1, 1));
    let rebooted = Custody {
        runtime: Some(&other),
        ..stored
    };
    assert_eq!(compared(&rebooted), (false, 1, 0));
    let foreign = Custody {
        owner: "other",
        ..stored
    };
    assert_eq!(compared(&foreign), (false, 0, 0));
}
