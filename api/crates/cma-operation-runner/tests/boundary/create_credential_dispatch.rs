use cma_operation_runner::fenced_timeout::create_credential_dispatch::{
    create_credential_dispatch, CreateCredentialAction as Action,
    CreateCredentialObservation as Observation, CreateCredentialSource as Source,
};
use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_types::SandboxId;

fn operation(kind: MajorOpKind, sandbox: &SandboxId) -> OperationContext {
    OperationContext {
        sandbox_id: sandbox.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(None, "create".into(), kind, "worker".into(), 1_000)
            .unwrap(),
        owner_epoch: 1,
        runtime_generation: 3,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "original".into(),
            claim: None,
            controller: None,
        },
    }
}

#[test]
fn create_credentials_keep_admission_and_exact_effect_inputs() {
    let sandbox = SandboxId("sbx_original".into());
    let other = SandboxId("sbx_foreign".into());
    let cold = operation(MajorOpKind::ProvisionSandbox, &sandbox);
    let prepared = operation(MajorOpKind::ClaimPreparedSandbox, &sandbox);
    let revive = operation(MajorOpKind::ReviveSandbox, &sandbox);
    let mut rollback = prepared.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;

    let step = create_credential_dispatch::<u8, &'static str, &'static str, &'static str, u64>;
    for context in [&cold, &prepared] {
        assert_eq!(
            step(Observation::Admission(&sandbox, context)),
            Action::Validate
        );
    }
    for (id, context) in [(&other, &cold), (&sandbox, &revive), (&sandbox, &rollback)] {
        assert_eq!(
            step(Observation::Admission(id, context)),
            Action::InvalidAdmission
        );
    }
    assert_eq!(step(Observation::Validated(Ok(()))), Action::ReadSource);
    assert_eq!(
        step(Observation::Validated(Err("invalid Sandbox"))),
        Action::InvalidAdmission
    );

    for source in [Source::Provided, Source::Binding] {
        match step(Observation::Source(source, &sandbox, 7)) {
            Action::ReadSupplied(id, 7) => assert!(std::ptr::eq(id, &sandbox)),
            other => panic!("expected saved custody, got {other:?}"),
        }
    }
    for source in [Source::Managed, Source::ManagedConnection] {
        assert_eq!(
            step(Observation::Source(source, &sandbox, 0)),
            Action::CheckManaged
        );
    }
    match step(Observation::Managed(None, 0, &prepared, 23_456)) {
        Action::IssueManaged(context, 1, 23_456) => assert!(std::ptr::eq(context, &prepared)),
        other => panic!("expected the original Create grant, got {other:?}"),
    }
    let pending = 8;
    for (pending, generation) in [(Some(&pending), 0), (None, 1), (None, u64::MAX)] {
        assert_eq!(
            step(Observation::Managed(pending, generation, &cold, 23_456)),
            Action::Uncertain
        );
    }

    assert_eq!(
        step(Observation::Supplied(Ok(Some("original material")))),
        Action::QualifySupplied("original material"),
    );
    assert_eq!(step(Observation::Supplied(Ok(None))), Action::Uncertain);
    assert_eq!(
        step(Observation::Supplied(Err("original Store error"))),
        Action::StoreFailure("original Store error"),
    );
}
