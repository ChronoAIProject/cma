use std::time::Duration;

use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use serde_json::{from_value, json, to_value, Value};

fn admit(
    previous: Option<&ActiveOpLease>,
    op: &str,
    member: &str,
    at: i64,
    kind: MajorOpKind,
) -> Option<ActiveOpLease> {
    ActiveOpLease::successor(previous, op.into(), kind, member.into(), at)
}

fn retained() -> Value {
    json!({
        "op_id": " Operation ",
        "op_kind": "create_workspace",
        "op_fence": 7,
        "admitted_fence": 3,
        "owner_member": " Member ",
        "lease_until_ms": 10_000,
        "deadline_at_ms": 8_000,
        "phase": "fencing_rollback",
    })
}

#[test]
fn operation_budgets_and_tags_match_retained_contract() {
    use MajorOpKind::*;

    const TURN: Duration = Turn.hard_deadline();
    assert_eq!(TURN, Duration::from_secs(5));
    assert_eq!(ActiveOpLease::LEASE_DURATION, Duration::from_secs(5));
    assert_eq!(ActiveOpLease::RENEWAL_INTERVAL, Duration::from_secs(1));

    for (index, (kind, tag, seconds)) in [
        (ClaimPreparedSandbox, "claim_prepared_sandbox", 30),
        (ProvisionSandbox, "provision_sandbox", 120),
        (CreateWorkspace, "create_workspace", 180),
        (RemoveWorkspace, "remove_workspace", 180),
        (StartAgent, "start_agent", 60),
        (Turn, "turn", 5),
        (StopAgent, "stop_agent", 45),
        (RestartAgent, "restart_agent", 45),
        (DeleteAgent, "delete_agent", 45),
        (PauseSandbox, "pause_sandbox", 30),
        (ReviveSandbox, "revive_sandbox", 480),
        (UpdateSandboxImage, "update_sandbox_image", 120),
        (RetireSandbox, "retire_sandbox", 30),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(kind.hard_deadline(), Duration::from_secs(seconds));
        assert_eq!(from_value::<MajorOpKind>(json!(tag)).unwrap(), kind);
        assert_eq!(to_value(kind).unwrap(), json!(tag));
        assert!(from_value::<MajorOpKind>(json!(tag.to_uppercase())).is_err());
        assert!(from_value::<MajorOpKind>(json!(format!(" {tag} "))).is_err());
        assert_eq!(
            <MajorOpKind as serde::Deserialize>::deserialize(serde::de::value::U32Deserializer::<
                serde::de::value::Error,
            >::new(index as u32),)
            .unwrap(),
            kind,
        );
    }
    assert!(
        <MajorOpKind as serde::Deserialize>::deserialize(serde::de::value::U32Deserializer::<
            serde::de::value::Error,
        >::new(13),)
        .is_err()
    );

    for (phase, tag, index) in [
        (OpExecPhase::Executing, "executing", 0),
        (OpExecPhase::FencingRollback, "fencing_rollback", 1),
    ] {
        assert_eq!(to_value(phase).unwrap(), json!(tag));
        assert_eq!(from_value::<OpExecPhase>(json!(tag)).unwrap(), phase);
        assert!(from_value::<OpExecPhase>(json!(tag.to_uppercase())).is_err());
        assert!(from_value::<OpExecPhase>(json!(format!(" {tag} "))).is_err());
        assert_eq!(
            <OpExecPhase as serde::Deserialize>::deserialize(serde::de::value::U32Deserializer::<
                serde::de::value::Error,
            >::new(index),)
            .unwrap(),
            phase,
        );
    }
    assert!(
        <OpExecPhase as serde::Deserialize>::deserialize(serde::de::value::U32Deserializer::<
            serde::de::value::Error,
        >::new(2),)
        .is_err()
    );
}

#[test]
fn admission_uses_the_next_signed_fence_and_rejects_overflow() {
    let old: ActiveOpLease = from_value(retained()).unwrap();
    let first = admit(None, " Operation ", " Member ", i64::MIN, MajorOpKind::Turn).unwrap();
    assert_eq!(
        to_value(first).unwrap(),
        json!({
            "op_id": " Operation ",
            "op_kind": "turn",
            "op_fence": 1,
            "owner_member": " Member ",
            "lease_until_ms": i64::MIN + 5_000,
            "deadline_at_ms": i64::MIN + 5_000,
            "phase": "executing",
        }),
    );
    for (op, member) in [("", " Member "), ("next", ""), (" Operation ", "next")] {
        assert_eq!(admit(Some(&old), op, member, 0, MajorOpKind::Turn), None);
    }

    let mut previous = old;
    previous.op_fence = i64::MAX as u64 - 1;
    let last = admit(
        Some(&previous),
        " operation ",
        " ",
        i64::MAX - 180_000,
        MajorOpKind::CreateWorkspace,
    )
    .unwrap();
    assert_eq!(
        to_value(&last).unwrap(),
        json!({
            "op_id": " operation ",
            "op_kind": "create_workspace",
            "op_fence": i64::MAX as u64,
            "owner_member": " ",
            "lease_until_ms": i64::MAX - 175_000,
            "deadline_at_ms": i64::MAX,
            "phase": "executing",
        }),
    );
    assert_eq!(last.originating_fence(), i64::MAX as u64);
    for fence in [i64::MAX as u64, i64::MAX as u64 + 1, u64::MAX] {
        previous.op_fence = fence;
        assert_eq!(
            admit(Some(&previous), "next", "worker", 0, MajorOpKind::Turn),
            None,
        );
    }
    assert_eq!(
        admit(
            None,
            "next",
            "worker",
            i64::MAX - 179_999,
            MajorOpKind::CreateWorkspace,
        ),
        None,
    );
    assert_eq!(
        admit(None, "next", "worker", i64::MAX - 4_999, MajorOpKind::Turn),
        None,
    );
}

#[test]
fn renewal_keeps_the_numbered_identity_and_checks_both_clock_edges() {
    for (until, sample, expected) in [
        (10_000, 4_999, None),
        (10_000, 5_000, Some(10_000)),
        (10_000, 9_999, Some(14_999)),
        (10_000, 10_000, None),
        (10_000, 10_001, None),
        (i64::MAX, i64::MAX - 5_000, Some(i64::MAX)),
        (i64::MAX, i64::MAX - 4_999, None),
        (i64::MIN + 5_000, i64::MIN, Some(i64::MIN + 5_000)),
    ] {
        let mut before = retained();
        before["lease_until_ms"] = json!(until);
        let lease: ActiveOpLease = from_value(before.clone()).unwrap();
        let wanted = expected.map(|next| {
            let mut row = before.clone();
            row["lease_until_ms"] = json!(next);
            row
        });
        assert_eq!(
            lease.renew(sample).map(|value| to_value(value).unwrap()),
            wanted,
        );
        assert_eq!(to_value(lease).unwrap(), before);
    }
}

#[test]
fn custody_advance_distinguishes_handoff_and_same_member_expiry() {
    let before = retained();
    let lease: ActiveOpLease = from_value(before.clone()).unwrap();

    assert_eq!(lease.take_over(" Member ".into(), 10_000), None);
    assert_eq!(lease.take_over(String::new(), 10_000), None);
    assert_eq!(lease.reacquire_expired(9_999), None);
    let mut blank = lease.clone();
    blank.owner_member.clear();
    assert_eq!(blank.reacquire_expired(10_000), None);

    let mut expected = before;
    expected["op_fence"] = json!(8);
    expected["lease_until_ms"] = json!(15_000);
    let reacquired = lease.reacquire_expired(10_000).unwrap();
    assert_eq!(to_value(&reacquired).unwrap(), expected);

    // The caller can establish a handoff independently of expiry.
    let taken = lease.take_over(" member ".into(), 9_999).unwrap();
    expected["lease_until_ms"] = json!(14_999);
    expected["owner_member"] = json!(" member ");
    assert_eq!(to_value(&taken).unwrap(), expected);
    for successor in [&reacquired, &taken] {
        assert_eq!(successor.originating_fence(), 3);
        assert_eq!(successor.deadline_at_ms, 8_000);
        assert_eq!(
            successor.effect_keys(" Workspace "),
            lease.effect_keys(" Workspace "),
        );
    }

    assert_eq!(lease.take_over("next".into(), i64::MAX - 4_999), None);
    assert_eq!(lease.reacquire_expired(i64::MAX - 4_999), None);
    assert_eq!(
        lease
            .reacquire_expired(i64::MAX - 5_000)
            .unwrap()
            .lease_until_ms,
        i64::MAX,
    );

    let mut exhausted = lease;
    exhausted.op_fence = i64::MAX as u64;
    assert_eq!(exhausted.take_over("next".into(), 10_000), None);
    assert_eq!(exhausted.reacquire_expired(10_000), None);
}

#[test]
fn renewal_equivalence_compares_every_field_except_a_longer_expiry() {
    let original = retained();
    let earlier: ActiveOpLease = from_value(original.clone()).unwrap();
    assert!(earlier.renews(&earlier));

    let mut later = original.clone();
    later["lease_until_ms"] = json!(10_001);
    let renewed: ActiveOpLease = from_value(later.clone()).unwrap();
    assert!(renewed.renews(&earlier));
    assert!(!earlier.renews(&renewed));
    for (field, other) in [
        ("op_id", json!(" operation ")),
        ("op_kind", json!("remove_workspace")),
        ("op_fence", json!(8)),
        ("admitted_fence", json!(null)),
        ("admitted_fence", json!(4)),
        ("owner_member", json!(" member ")),
        ("deadline_at_ms", json!(8_001)),
        ("phase", json!("executing")),
    ] {
        let mut changed = later.clone();
        changed[field] = other;
        let candidate: ActiveOpLease = from_value(changed).unwrap();
        assert!(!candidate.renews(&earlier), "{field}");
    }

    // A legacy row and an explicit origin can yield the same effect key.
    let mut legacy = original;
    legacy.as_object_mut().unwrap().remove("admitted_fence");
    let legacy: ActiveOpLease = from_value(legacy).unwrap();
    later["admitted_fence"] = json!(7);
    let explicit_origin: ActiveOpLease = from_value(later).unwrap();
    assert_eq!(legacy.originating_fence(), 7);
    assert_eq!(explicit_origin.originating_fence(), 7);
    assert!(!explicit_origin.renews(&legacy));
}

#[test]
fn rollback_confirmation_keeps_the_original_raw_fence() {
    let mut stored = retained();
    stored.as_object_mut().unwrap().remove("admitted_fence");
    stored["phase"] = json!("executing");
    let executing: ActiveOpLease = from_value(stored.clone()).unwrap();

    stored["phase"] = json!("fencing_rollback");
    let rollback: ActiveOpLease = from_value(stored.clone()).unwrap();
    assert!(rollback.confirms_rollback_of(&executing));
    assert!(!executing.confirms_rollback_of(&executing));
    assert!(!rollback.confirms_rollback_of(&rollback));
    stored["admitted_fence"] = json!(executing.op_fence);
    let explicit: ActiveOpLease = from_value(stored).unwrap();
    assert_eq!(explicit.originating_fence(), executing.originating_fence());
    assert!(!explicit.confirms_rollback_of(&executing));
    let mut shorter = rollback;
    shorter.lease_until_ms -= 1;
    assert!(!shorter.confirms_rollback_of(&executing));
}

#[test]
fn lease_codec_keeps_required_fields_and_optional_origin() {
    let original = retained();
    let lease: ActiveOpLease = from_value(original.clone()).unwrap();
    assert_eq!(to_value(&lease).unwrap(), original);
    assert_eq!(lease.originating_fence(), 3);
    assert_eq!(lease.clone(), lease);

    for key in [
        "op_id",
        "op_kind",
        "op_fence",
        "owner_member",
        "lease_until_ms",
        "deadline_at_ms",
        "phase",
    ] {
        let mut missing = original.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(from_value::<ActiveOpLease>(missing).is_err(), "{key}");
    }
    let mut absent = original.clone();
    absent.as_object_mut().unwrap().remove("admitted_fence");
    let mut null = absent.clone();
    null["admitted_fence"] = json!(null);
    for row in [absent.clone(), null] {
        let decoded: ActiveOpLease = from_value(row).unwrap();
        assert_eq!(decoded.originating_fence(), 7);
        assert_eq!(to_value(&decoded).unwrap(), absent);
        let taken = decoded.take_over("next".into(), 10_000).unwrap();
        assert_eq!(taken.originating_fence(), 7);
        assert_eq!(
            taken.effect_keys("workspace"),
            decoded.effect_keys("workspace"),
        );
    }

    let mut extra = original;
    extra["lease_until"] = json!(10_000);
    assert!(from_value::<ActiveOpLease>(extra).is_err());
}

#[test]
fn effect_keys_use_the_exact_resource_operation_and_original_fence() {
    use cma_types::operation_keys::DeterministicKeyTree;

    let persisted: ActiveOpLease = from_value(retained()).unwrap();
    let renewed = persisted.renew(5_001).unwrap();
    let taken = renewed.take_over("next".into(), 10_001).unwrap();
    for lease in [&persisted, &renewed, &taken] {
        for resource in [" Workspace ", " workspace "] {
            assert_eq!(
                lease.effect_keys(resource),
                DeterministicKeyTree::new(resource, " Operation ", 3),
            );
        }
    }

    let mut older_row = retained();
    older_row.as_object_mut().unwrap().remove("admitted_fence");
    let older: ActiveOpLease = from_value(older_row).unwrap();
    assert_eq!(
        older.effect_keys(" Workspace "),
        DeterministicKeyTree::new(" Workspace ", " Operation ", 7),
    );
}

#[test]
fn lease_observation_projects_the_claim_fields() {
    let lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::CreateWorkspace,
        "first".into(),
        700,
    )
    .unwrap()
    .take_over("second".into(), 900)
    .unwrap();
    let observed = lease.observe();
    assert_eq!(observed.id, "operation");
    assert_eq!(observed.kind, MajorOpKind::CreateWorkspace);
    assert_eq!(observed.fence, 2);
    assert_eq!(observed.owner, "second");
    assert_eq!(observed.until_ms, 5_900);
    assert_eq!(observed.deadline_ms, 180_700);
    assert_eq!(observed.phase, OpExecPhase::Executing);
    assert_eq!(observed.origin, 1);
}

#[test]
fn removal_custody_uses_the_admitted_revision_and_original_fence() {
    use cma_sandbox_domain::lease::{valid_removal, RemovalIdentity};
    use cma_sandbox_domain::status::WorkspaceStatus;
    let original = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::RemoveWorkspace,
        "first".into(),
        0,
    )
    .unwrap();
    let restarted = ActiveOpLease::successor(
        Some(&original),
        "restarted".into(),
        MajorOpKind::RemoveWorkspace,
        "second".into(),
        180_000,
    )
    .unwrap();
    let taken = restarted.take_over("third".into(), 185_000).unwrap();
    assert!(valid_removal(
        WorkspaceStatus::Removing,
        7,
        &taken,
        Some(RemovalIdentity::Revision(7))
    ));
    assert!(!valid_removal(
        WorkspaceStatus::Removing,
        7,
        &taken,
        Some(RemovalIdentity::Revision(8))
    ));
    assert!(valid_removal(
        WorkspaceStatus::Removing,
        7,
        &taken,
        Some(RemovalIdentity::PredecessorFence(1))
    ));
    assert!(!valid_removal(
        WorkspaceStatus::Removing,
        7,
        &taken,
        Some(RemovalIdentity::PredecessorFence(2))
    ));
    assert!(!valid_removal(
        WorkspaceStatus::Removing,
        7,
        &taken,
        Some(RemovalIdentity::PredecessorFence(u64::MAX))
    ));
    assert!(!valid_removal(
        WorkspaceStatus::Removed,
        7,
        &taken,
        Some(RemovalIdentity::Revision(7))
    ));
    assert!(!valid_removal(WorkspaceStatus::Removing, 7, &taken, None));
}

#[test]
fn removal_id_parts_preserve_canonical_suffix_and_tag() {
    use cma_sandbox_domain::lease::{removal_parts, RemovalIdentity};
    assert!(matches!(
        removal_parts("remove", b"12", Some(12)),
        Some(RemovalIdentity::Revision(12))
    ));
    assert!(matches!(
        removal_parts("remove-after", b"21", Some(21)),
        Some(RemovalIdentity::PredecessorFence(21))
    ));
    assert!(removal_parts("remove", b"012", Some(12)).is_none());
    assert!(removal_parts("remove-after", b"+12", Some(12)).is_none());
    assert!(removal_parts("remove-after", b"18446744073709551616", None).is_none());
    assert!(removal_parts("different-kind", b"12", Some(12)).is_none());
}

#[test]
fn admission_compares_the_exact_first_write_lease() {
    use MajorOpKind::{PauseSandbox, RetireSandbox};

    let first = admit(None, "pause", "member", 0, PauseSandbox).unwrap();
    assert!(first.is_admission_successor(None, PauseSandbox));
    assert!(!first.is_admission_successor(None, RetireSandbox));
    assert!(!first.is_admission_successor(Some(&first), PauseSandbox));
    let mut changed = first.clone();
    changed.deadline_at_ms += 1;
    assert!(!changed.is_admission_successor(None, PauseSandbox));
    changed = first.clone();
    changed.lease_until_ms = 4_999;
    changed.deadline_at_ms = 29_999;
    assert!(!changed.is_admission_successor(None, PauseSandbox));
    changed = first.clone();
    changed.phase = OpExecPhase::FencingRollback;
    assert!(!changed.is_admission_successor(None, PauseSandbox));
    let second = admit(Some(&first), "second", "member", 5_000, PauseSandbox).unwrap();
    assert!(second.is_admission_successor(Some(&first), PauseSandbox));
    let mut explicit_origin = to_value(&second).unwrap();
    explicit_origin["admitted_fence"] = json!(second.op_fence);
    let explicit_origin: ActiveOpLease = from_value(explicit_origin).unwrap();
    assert!(!explicit_origin.is_admission_successor(Some(&first), PauseSandbox));
}

#[test]
fn runtime_loss_revive_requires_exact_sandbox_and_canonical_revision() {
    use cma_sandbox_domain::lease::runtime_loss::runtime_loss_revive;

    let sandbox = "sbx_:家";
    let accepted = |kind, operation: &str, current| {
        runtime_loss_revive(kind, sandbox.as_bytes(), operation.as_bytes(), current)
    };

    for revision in [0, 1, 7, u64::MAX] {
        let id = format!("runtime-loss:{sandbox}:{revision}");
        assert!(accepted(MajorOpKind::ReviveSandbox, &id, revision));
        assert!(!accepted(MajorOpKind::PauseSandbox, &id, revision));
        if revision > 0 {
            assert!(!accepted(MajorOpKind::ReviveSandbox, &id, revision - 1));
        }
        if revision < u64::MAX {
            assert!(accepted(MajorOpKind::ReviveSandbox, &id, revision + 1));
        }
    }

    for refused in [
        "runtime-loss:sbx_:other:7",
        "runtime-loss:sbx_:家7",
        "runtime-loss:sbx_:家:",
        "runtime-loss:sbx_:家:00",
        "runtime-loss:sbx_:家:07",
        "runtime-loss:sbx_:家:+7",
        "runtime-loss:sbx_:家:-7",
        "runtime-loss:sbx_:家:７",
        "runtime-loss:sbx_:家:7 ",
        "runtime-loss:sbx_:家:7:0",
        "runtime-loss:sbx_:家:18446744073709551616",
        "runtime-loss:sbx_:家:184467440737095516150",
        "runtime-lost:sbx_:家:7",
    ] {
        assert!(!accepted(MajorOpKind::ReviveSandbox, refused, u64::MAX), "{refused}");
    }
}
