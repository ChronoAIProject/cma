use super::{retirement_lease, sandbox_waits, Error};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    SandboxStatus, SandboxWorkLease,
};
use mongodb::bson::{doc, serialize_to_document, Bson};

#[test]
fn retirement_lease_checks_each_retained_bson_field() {
    let make =
        |kind| ActiveOpLease::successor(None, "fixture".into(), kind, "member".into(), 0).unwrap();
    let retirement = make(MajorOpKind::RetireSandbox);
    let other = make(MajorOpKind::PauseSandbox);
    assert!(
        retirement_lease(&doc! {"status": "retired", "op_lease": Bson::Null})
            .unwrap()
            .is_none()
    );
    assert_eq!(
        retirement_lease(&doc! {
            "status": "retired",
            "op_lease": serialize_to_document(&retirement).unwrap(),
            "retirement_seal": Bson::Null,
        })
        .unwrap(),
        Some(retirement),
    );
    let mut foreign = doc! {"op_lease": serialize_to_document(&other).unwrap()};
    assert!(retirement_lease(&foreign).unwrap().is_none());
    foreign.insert("status", "retired");
    assert!(matches!(
        retirement_lease(&foreign),
        Err(Error::InvalidRecord("retirement lease"))
    ));

    for field in [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "retirement_no_effect_proofs",
        "retirement_preemption",
    ] {
        let mut row = doc! {"status": "retired"};
        row.insert(field, Bson::Null);
        assert!(
            matches!(
                retirement_lease(&row),
                Err(Error::InvalidRecord("retirement lease"))
            ),
            "{field}"
        );
    }
    assert!(matches!(
        retirement_lease(
            &doc! {"status": "retired", "op_lease": "invalid", "retirement_seal": true}
        ),
        Err(Error::InvalidRecord("sandbox operation lease"))
    ));
}

#[test]
fn work_lease_uses_instant_equality_and_preserves_absence() {
    let mut sandbox = crate::store::sandbox_mongo_integration_tests::sandbox("erasure-expiry");
    sandbox.status = SandboxStatus::Retired;
    sandbox.work.lease = None;
    assert!(!sandbox_waits(&sandbox, "invalid"));
    sandbox.work.lease = Some(SandboxWorkLease {
        holder: "member".into(),
        fence: 1,
        expires_at: "2026-12-01T01:00:00+01:00".into(),
    });
    assert!(!sandbox_waits(&sandbox, "2026-12-01T00:00:00.000Z"));
    assert!(sandbox_waits(&sandbox, "2026-11-30T23:59:59.999Z"));
    assert!(sandbox_waits(&sandbox, "invalid"));
    sandbox.work.lease.as_mut().unwrap().expires_at = "invalid".into();
    assert!(sandbox_waits(&sandbox, "2026-12-01T00:00:00.000Z"));
}

#[test]
fn sandbox_waits_for_retirement_and_work_expiry() {
    let mut sandbox = crate::store::sandbox_mongo_integration_tests::sandbox("erasure-waits");
    sandbox.work.lease = None;
    sandbox.status = SandboxStatus::Active;
    assert!(sandbox_waits(&sandbox, "2026-12-01T00:00:00Z"));
    sandbox.status = SandboxStatus::Retired;
    assert!(!sandbox_waits(&sandbox, "2026-12-01T00:00:00Z"));
    sandbox.work.lease = Some(SandboxWorkLease {
        holder: "member".into(),
        fence: 1,
        expires_at: "2026-12-01T00:00:01Z".into(),
    });
    assert!(sandbox_waits(&sandbox, "2026-12-01T00:00:00Z"));
}

#[test]
fn the_parent_fence_keeps_the_exact_stored_revision_and_signed_expected_revision() {
    use super::lease_rules::retirement_parent_revision;
    assert_eq!(retirement_parent_revision(Some(38_u8), 49), Some((38, 49)));
    assert_eq!(retirement_parent_revision::<u8>(None, 49), None);
    assert_eq!(
        retirement_parent_revision(Some(38_u8), i64::MAX as u64),
        Some((38, i64::MAX))
    );
    assert_eq!(
        retirement_parent_revision(Some(38_u8), i64::MAX as u64 + 1),
        None
    );
}
