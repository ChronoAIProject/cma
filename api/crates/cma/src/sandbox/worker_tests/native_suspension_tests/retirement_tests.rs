use super::*;

pub(super) fn retirement_fixture_lease(
    sandbox: &Sandbox,
    kind: MajorOpKind,
    member: &str,
    at_ms: i64,
) -> ActiveOpLease {
    ActiveOpLease::successor(
        sandbox.operation_lease(),
        format!("fixture:{}:{kind:?}", sandbox.id),
        kind,
        member.into(),
        at_ms,
    )
    .unwrap()
}

pub(super) fn seed_retained_retirement_predecessor(
    sandbox: &mut Sandbox,
    status: SandboxStatus,
    member: &str,
    at_ms: i64,
) {
    use layer2_core::sandbox::{
        RuntimeBinding, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState,
    };

    let at = sandbox.created_at.clone();
    sandbox.status = SandboxStatus::Active;
    settle_fixture_sandbox_work(at.clone(), sandbox);
    if sandbox.lifecycle.home.is_none() {
        sandbox.lifecycle.home = Some(super::retirement_retry_tests::confirmed_home(
            &sandbox.id,
            "fixture-retained-home",
        ));
    }
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: format!("fixture-runtime-{}", sandbox.id),
        runtime_version: runtime_image(),
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(1),
        bound_at: at.clone(),
    });

    if status == SandboxStatus::Rotating {
        let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
            checked_at: at.clone(),
            observed_version: target.clone(),
            request: Some(SandboxRuntimeUpdateRequest {
                target_version: target.clone(),
                requested_at: at.clone(),
                automatic: false,
                started_at: None,
                completed_at: None,
                failure: None,
                retained_transition: None,
            }),
        });
        let lease =
            retirement_fixture_lease(sandbox, MajorOpKind::UpdateSandboxImage, member, at_ms);
        sandbox
            .begin_image_rotation(target.clone(), at, lease)
            .unwrap();
        assert_eq!(
            sandbox.admitted_runtime_update_target(),
            Some(target.as_str())
        );
        return;
    }

    let pause = retirement_fixture_lease(sandbox, MajorOpKind::PauseSandbox, member, at_ms);
    sandbox
        .begin_pause(at.clone(), None, pause.clone())
        .unwrap();
    if status != SandboxStatus::Pausing {
        sandbox
            .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, at.clone())
            .unwrap();
    }
    if status == SandboxStatus::Reviving {
        let revive = retirement_fixture_lease(sandbox, MajorOpKind::ReviveSandbox, member, at_ms);
        sandbox
            .begin_revive(SandboxReviveCause::ExplicitRequest, at, revive)
            .unwrap();
    }
}

pub(super) async fn assert_seal_rollback(
    database: &mongodb::Database,
    store: &crate::store::MongoSandboxStore,
    parent: &Sandbox,
    request: &crate::sandbox::native_retire::RetireRequest<'_>,
) {
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use mongodb::bson::doc;

    let before = retirement_snapshot(database, parent).await;
    // The seal field is written after the parent, children, commands and debts.
    database
        .run_command(doc! {
            "collMod": "sandboxes",
            "validator": { "retirement_seal": { "$exists": false } }
        })
        .await
        .unwrap();
    let error = store
        .seal_retirement_with_wake(request, |_, _| panic!("aborted seal woke outbox"))
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("Document failed validation"),
        "{error}"
    );
    assert_eq!(retirement_snapshot(database, parent).await, before);
    database
        .run_command(doc! { "collMod": "sandboxes", "validator": {} })
        .await
        .unwrap();
}

#[cfg(test)]
#[path = "retirement_tests/mongo_contracts.rs"]
mod b5_mongo_contracts;
