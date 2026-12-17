use super::*;
use crate::sandbox::lifecycle_test_support::{checkpoint, NOW};
use crate::sandbox::SandboxReviveCause;

use super::super::launch_command_tests::admit_failed;
use super::super::lifecycle_command_tests::stored_sandbox;

const REQUEST_TIMES: [&str; 2] = ["2026-09-06T00:00:00Z", "2099-01-01T00:00:00Z"];

fn paused() -> Sandbox {
    let mut sandbox = stored_sandbox();
    sandbox.status = SandboxStatus::Paused;
    sandbox.runtime = None;
    sandbox.lifecycle.checkpoints.latest = Some(checkpoint(9, "2026-09-05T00:29:00Z"));
    sandbox
}

#[tokio::test]
async fn guarded_lifecycle_command_checks_current_parent_for_every_disposition() {
    let store = InMemorySandboxStore::default();
    let parent = paused();
    let pause =
        SandboxLifecycleCommand::pause(parent.id.clone(), parent.owner.clone(), NOW.into(), None);
    let revive = SandboxLifecycleCommand::revive(
        parent.id.clone(),
        parent.owner.clone(),
        NOW.into(),
        SandboxReviveCause::ExplicitRequest,
    );

    assert_eq!(
        store
            .commit_sandbox_lifecycle_command(&parent, &pause)
            .await,
        Err(SandboxStoreError::NotFound)
    );
    store.create_sandbox(parent.clone()).await.unwrap();
    assert_eq!(
        store
            .commit_sandbox_lifecycle_command(&parent, &pause)
            .await
            .unwrap(),
        SandboxLifecycleCommandResult::Accepted(SandboxLifecycleCommandOutcome {
            sandbox: parent.clone(),
            disposition: SandboxLifecycleCommandDisposition::AlreadySatisfied,
        })
    );
    let SandboxLifecycleCommandResult::Accepted(admitted) = store
        .commit_sandbox_lifecycle_command(&parent, &revive)
        .await
        .unwrap()
    else {
        panic!("eligible Revive was refused");
    };
    assert_eq!(
        admitted.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(admitted.sandbox.status, SandboxStatus::Reviving);

    assert_eq!(
        store
            .commit_sandbox_lifecycle_command(&parent, &pause)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    let mut stale_lease = admitted.sandbox.clone();
    let mut old_lease = stale_lease.operation_lease().unwrap().clone();
    old_lease.lease_until_ms -= 1;
    stale_lease.hydrate_operation_lease(Some(old_lease));
    assert_eq!(
        store
            .commit_sandbox_lifecycle_command(&stale_lease, &revive)
            .await,
        Err(SandboxStoreError::Conflict)
    );

    assert_eq!(
        store
            .commit_sandbox_lifecycle_command(&admitted.sandbox, &revive)
            .await
            .unwrap(),
        SandboxLifecycleCommandResult::Accepted(SandboxLifecycleCommandOutcome {
            sandbox: admitted.sandbox.clone(),
            disposition: SandboxLifecycleCommandDisposition::AlreadyScheduled,
        })
    );
    assert_eq!(
        store
            .commit_sandbox_lifecycle_command(&admitted.sandbox, &pause)
            .await
            .unwrap(),
        SandboxLifecycleCommandResult::NotEligible(admitted.sandbox.clone())
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(admitted.sandbox)
    );
    let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving
        }
    );
}

#[tokio::test]
async fn guarded_lifecycle_command_uses_store_time_for_pause_and_revive() {
    for requested_at in REQUEST_TIMES {
        for (parent, kind) in [
            (stored_sandbox(), MajorOpKind::PauseSandbox),
            (paused(), MajorOpKind::ReviveSandbox),
        ] {
            let store = InMemorySandboxStore::default();
            store.create_sandbox(parent.clone()).await.unwrap();
            let command = if kind == MajorOpKind::PauseSandbox {
                SandboxLifecycleCommand::pause(
                    parent.id.clone(),
                    parent.owner.clone(),
                    requested_at.into(),
                    None,
                )
            } else {
                SandboxLifecycleCommand::revive(
                    parent.id.clone(),
                    parent.owner.clone(),
                    requested_at.into(),
                    SandboxReviveCause::ExplicitRequest,
                )
            };
            let before = store_clock_ms().unwrap();
            let result = store.schedule_sandbox_lifecycle(command).await.unwrap();
            let after = store_clock_ms().unwrap();
            let SandboxLifecycleCommandResult::Accepted(outcome) = result else {
                panic!("{kind:?} was refused");
            };
            assert_eq!(
                outcome.disposition,
                SandboxLifecycleCommandDisposition::Scheduled
            );
            assert_store_clock(&outcome.sandbox, kind, before, after);
            assert_eq!(outcome.sandbox.updated_at, requested_at);
            let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].appended_at, requested_at);
        }
    }
}

#[tokio::test]
async fn launch_grant_repair_uses_store_time() {
    for requested_at in REQUEST_TIMES {
        let store = InMemorySandboxStore::default();
        let parent = admit_failed(&store, "clock", "launch-clock").await;
        let before = store_clock_ms().unwrap();
        let result = store
            .schedule_sandbox_launch_command(SandboxLaunchCommand::repair_service_grant(
                parent.id.clone(),
                parent.owner.clone(),
                "launch-clock".into(),
                requested_at.into(),
            ))
            .await
            .unwrap();
        let after = store_clock_ms().unwrap();
        let SandboxLaunchCommandResult::Accepted(outcome) = result else {
            panic!("eligible grant repair was refused");
        };
        assert_eq!(
            outcome.disposition,
            SandboxLaunchCommandDisposition::Scheduled
        );
        assert_store_clock(
            &outcome.sandbox,
            MajorOpKind::ProvisionSandbox,
            before,
            after,
        );
        assert_eq!(outcome.sandbox.updated_at, requested_at);
        let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].appended_at, requested_at);
    }
}

fn assert_store_clock(sandbox: &Sandbox, kind: MajorOpKind, before: i64, after: i64) {
    let lease = sandbox.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, kind);
    let duration_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).unwrap();
    let admission = lease.lease_until_ms - duration_ms;
    assert!((before..=after).contains(&admission));
    let budget_ms = i64::try_from(kind.hard_deadline().as_millis()).unwrap();
    assert_eq!(lease.deadline_at_ms, admission + budget_ms);
}
