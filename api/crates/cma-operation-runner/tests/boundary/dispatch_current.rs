use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
    dispatch_current::dispatch_current_context,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_types::SandboxId;
use std::cell::RefCell;

#[test]
fn current_dispatch_reads_ports_in_order_and_changes_only_expiry() {
    let admitted = OperationContext {
        sandbox_id: SandboxId("sbx_current".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "original-operation".into(),
            MajorOpKind::PauseSandbox,
            "first-member".into(),
            80,
        )
        .unwrap(),
        owner_epoch: 9,
        runtime_generation: 3,
        attempt: 4,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            home_identity: "home".into(),
        },
    };
    let mut watched = admitted.lease.clone();
    watched.lease_until_ms -= 50;
    let mut expected = admitted.clone();
    expected.lease.lease_until_ms = watched.lease_until_ms;
    let mut foreign = watched.clone();
    foreign.deadline_at_ms += 1;

    for (port, tracker, ready, observation, now, result, calls) in [
        (
            None,
            Some(7),
            true,
            Some(watched.clone()),
            1,
            Some(admitted.clone()),
            &[][..],
        ),
        (
            Some(3),
            Some(7),
            false,
            Some(watched.clone()),
            1,
            None,
            &["ready"][..],
        ),
        (
            Some(3),
            None,
            true,
            Some(watched.clone()),
            1,
            None,
            &["ready"][..],
        ),
        (
            Some(3),
            Some(7),
            true,
            None,
            1,
            None,
            &["ready", "watch"][..],
        ),
        (
            Some(3),
            Some(7),
            true,
            Some(foreign),
            1,
            None,
            &["ready", "watch"][..],
        ),
        (
            Some(3),
            Some(7),
            true,
            Some(watched.clone()),
            watched.lease_until_ms,
            None,
            &["ready", "watch", "clock"][..],
        ),
        (
            Some(3),
            Some(7),
            true,
            Some(watched.clone()),
            watched.lease_until_ms - 1,
            Some(expected),
            &["ready", "watch", "clock"][..],
        ),
    ] {
        let events = RefCell::new(Vec::new());
        let actual = dispatch_current_context(
            admitted.clone(),
            port,
            tracker,
            |port| {
                assert_eq!(port, 3);
                events.borrow_mut().push("ready");
                ready
            },
            |tracker| {
                assert_eq!(tracker, 7);
                events.borrow_mut().push("watch");
                observation
            },
            || {
                events.borrow_mut().push("clock");
                now
            },
        );
        assert_eq!(actual, result);
        assert_eq!(events.into_inner(), calls);
    }
}
