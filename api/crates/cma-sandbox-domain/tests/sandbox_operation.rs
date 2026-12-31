use cma_sandbox_domain::lease::MajorOpKind::*;
use cma_sandbox_domain::sandbox_operation::operation_owns_work;
use cma_sandbox_domain::status::SandboxStatus::*;

#[test]
fn only_current_lifecycle_keeps_the_matching_operation() {
    let statuses = [
        Provisioning,
        Active,
        Pausing,
        Paused,
        Reviving,
        Rotating,
        Retiring,
        Failed,
        Retired,
    ];
    let kinds = [
        ClaimPreparedSandbox,
        ProvisionSandbox,
        CreateWorkspace,
        RemoveWorkspace,
        StartAgent,
        Turn,
        StopAgent,
        RestartAgent,
        DeleteAgent,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ];
    let accepted = [
        (Provisioning, ClaimPreparedSandbox),
        (Provisioning, ProvisionSandbox),
        (Pausing, PauseSandbox),
        (Reviving, ReviveSandbox),
        (Rotating, UpdateSandboxImage),
        (Retiring, RetireSandbox),
    ];
    for status in statuses {
        for kind in kinds {
            assert_eq!(
                operation_owns_work(status, kind),
                accepted.contains(&(status, kind))
            );
        }
    }
}

#[test]
fn retained_custody_checks_the_actual_lease() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::status::SandboxStatus;
    use cma_sandbox_domain::sandbox_operation::{
        hydrate_operation, in_flight_lease, lifecycle_authorizes, lifecycle_claim,
    };
    let lease = ActiveOpLease::successor(None, "pause".into(), MajorOpKind::PauseSandbox, "member".into(), 100).unwrap();
    assert_eq!(in_flight_lease(SandboxStatus::Pausing, Some(&lease)), Some(&lease));
    assert_eq!(in_flight_lease(SandboxStatus::Paused, Some(&lease)), None);
    assert_eq!(lifecycle_claim(SandboxStatus::Pausing, Some(&lease)), Some(&lease));
    assert!(lifecycle_authorizes(SandboxStatus::Pausing, Some(&lease), "member", 1));
    assert!(!lifecycle_authorizes(SandboxStatus::Pausing, Some(&lease), "other", 1));
    assert!(!lifecycle_authorizes(SandboxStatus::Pausing, Some(&lease), "member", 2));
    let fault = Some((2, "fault"));
    assert_eq!(hydrate_operation(Some(&lease), Some(lease.clone()), fault), (Some(lease.clone()), fault));
    let mut changed = lease.clone();
    changed.lease_until_ms += 1;
    assert_eq!(hydrate_operation(Some(&lease), Some(changed.clone()), fault), (Some(changed), None));
    assert_eq!(hydrate_operation(Some(&lease), None, fault), (None, None));
}

#[test]
fn numbered_lifecycle_requires_retained_home() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::sandbox_operation::{numbered_home_ready, numbered_lease_header_valid};

    let mut lease = ActiveOpLease::successor(None, "pause".into(), MajorOpKind::PauseSandbox, "member".into(), 100).unwrap();
    assert!(numbered_lease_header_valid(&lease));
    lease.op_id = " a ".into();
    assert!(numbered_lease_header_valid(&lease));
    lease.op_id = "a".repeat(257);
    assert!(!numbered_lease_header_valid(&lease));
    lease.op_id = "a".into();
    lease.owner_member = " ".into();
    assert!(!numbered_lease_header_valid(&lease));
    assert!(!numbered_home_ready::<u64, u64>(Reviving, Some(&1), None));
    assert!(numbered_home_ready::<u64, u64>(Reviving, Some(&1), Some(&2)));
    assert!(numbered_home_ready::<u64, u64>(Rotating, Some(&1), None));
    assert!(!numbered_home_ready::<u64, u64>(Rotating, None, None));
}

#[test]
fn lifecycle_binding_and_retry_keep_original_authority() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::runtime_binding::RuntimeBinding;
    use cma_sandbox_domain::sandbox_operation::{lifecycle_binding_matches, plan_lifecycle_retry};

    let at = "2026-11-16T00:00:00Z";
    let ready = "2026-11-16T00:00:01Z";
    let mut binding = RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "version".into(),
        bound_at: at.into(),
        provision_generation: None,
        boot_id: None,
    };
    assert!(lifecycle_binding_matches(&binding, at));
    assert!(!lifecycle_binding_matches(&binding, ready));
    binding.runtime_version.push(' ');
    assert!(!lifecycle_binding_matches(&binding, at));

    let lease = ActiveOpLease::successor(None, "pause".into(), MajorOpKind::PauseSandbox, "member".into(), 100).unwrap();
    let plan = |fence, attempts, revision| plan_lifecycle_retry(
        Pausing, Some(&lease), "member", fence, ready.into(), at.into(), attempts, revision,
    );
    let retry = plan(1, 7, 9).unwrap();
    assert_eq!(retry.attempts, 8);
    assert_eq!(retry.revision, 10);
    assert_eq!(retry.ready_at, ready);
    assert_eq!(retry.updated_at, at);
    assert!(retry.worker.is_none());
    assert!(plan(2, 7, 9).is_none());
    assert!(plan(1, u32::MAX, 9).is_none());
    assert!(plan(1, 7, u64::MAX).is_none());
}

#[test]
fn lifecycle_write_refuses_changed_custody_and_revision() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::sandbox_operation::{
        begin_lifecycle_write, finish_lifecycle_write, LifecycleSchedule,
    };

    let at = "2026-11-16T00:00:00Z";
    let ready = "2026-11-16T00:00:01Z";
    let lease = ActiveOpLease::successor(None, "pause".into(), MajorOpKind::PauseSandbox, "member".into(), 100).unwrap();
    let start = || begin_lifecycle_write(Pausing, Some(&lease), "member", 1, 9, ready.into(), at.into()).unwrap();

    let keep = finish_lifecycle_write(start(), Pausing, Some(&lease), 9).unwrap();
    assert_eq!(keep.revision, 10);
    assert_eq!(keep.updated_at, at);
    assert!(matches!(keep.schedule, LifecycleSchedule::Reset(value) if value == ready));
    let complete = finish_lifecycle_write(start(), Paused, Some(&lease), 10).unwrap();
    assert_eq!(complete.revision, 10);
    assert!(matches!(complete.schedule, LifecycleSchedule::Settle(value) if value == ready));
    assert!(finish_lifecycle_write(start(), Paused, Some(&lease), 11).is_none());
    let mut changed = lease.clone();
    changed.lease_until_ms += 1;
    assert!(finish_lifecycle_write(start(), Pausing, Some(&changed), 9).is_none());
    assert!(begin_lifecycle_write(Pausing, Some(&lease), "member", 2, 9, ready.into(), at.into()).is_none());
}

#[test]
fn cancellation_clears_exact_lifecycle_fields() {
    let mut failed = Some(1u64);
    let mut unpublished = Some(2u64);
    let mut attempted = true;
    let mut recovery = Some(3u64);
    let mut provision = Some(4u64);
    let mut notice = Some(String::from("paused"));
    cma_sandbox_domain::sandbox_operation::cancel_retained_operation(
        &mut failed, &mut unpublished, &mut attempted, &mut recovery, &mut provision, &mut notice,
    );
    assert!(!attempted);
    assert_eq!((failed, unpublished, recovery, provision, notice), (None, None, None, None, None));
}
