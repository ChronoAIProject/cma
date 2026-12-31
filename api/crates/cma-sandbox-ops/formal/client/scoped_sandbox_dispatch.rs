use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_ops::scoped_sandbox_dispatch_rules::*;

verus! {
pub fn check_scoped_sandbox_route_rule(kind: MajorOpKind) {
    let route = scoped_sandbox_route(kind);
    assert(route is PreparedCreate <==> kind is ClaimPreparedSandbox); // checks scoped_sandbox_route_rule with check_scoped_sandbox_route_rule in scoped_sandbox_dispatch::numbered_dispatch_preserves_prepared_and_cold_separation
    assert(route is ColdCreate <==> kind is ProvisionSandbox);
    assert(route is Revive <==> kind is ReviveSandbox);
    assert(route is Pause <==> kind is PauseSandbox);
    assert(route is ImageUpdate <==> kind is UpdateSandboxImage);
    let cold = scoped_sandbox_route(MajorOpKind::ProvisionSandbox);
    assert(cold is ColdCreate);
    let claim = scoped_sandbox_route(MajorOpKind::ClaimPreparedSandbox);
    assert(claim is PreparedCreate);
    let retirement = scoped_sandbox_route(MajorOpKind::RetireSandbox);
    assert(retirement is Unsupported);
}

pub fn check_original_quiescence_required_rule<T>(receipt: &T) {
    let absent = original_quiescence_required::<T>(None);
    assert(!absent);
    let pending = original_quiescence_required::<T>(Some(None));
    assert(pending); // checks original_quiescence_required_rule with check_original_quiescence_required_rule in scoped_sandbox_dispatch::only_recovery_without_receipt_requires_original_quiescence
    let committed = original_quiescence_required(Some(Some(receipt)));
    assert(!committed);
}

pub fn check_scoped_publication_receipt_rule(payload: u64) {
    let result = scoped_publication_receipt(
        MajorOpKind::ClaimPreparedSandbox,
        ScopedSandboxReceipt::<u64, u64, (), (), ()>::ColdCreate(payload),
    );
    assert(result is None); // checks scoped_publication_receipt_rule with check_scoped_publication_receipt_rule in scoped_sandbox_dispatch::publication_carries_only_the_exact_typed_receipt
    let prepared = scoped_publication_receipt(
        MajorOpKind::ClaimPreparedSandbox,
        ScopedSandboxReceipt::<u64, u64, (), (), ()>::PreparedCreate(payload),
    );
    assert(prepared == Some(ScopedSandboxReceipt::PreparedCreate(payload)));
}

pub fn check_scoped_rollback_receipt_rule(payload: u64) {
    let result = scoped_rollback_receipt(
        MajorOpKind::ReviveSandbox,
        ScopedRollbackReceipt::<u64, (), ()>::Create(payload),
    );
    assert(result is None); // checks scoped_rollback_receipt_rule with check_scoped_rollback_receipt_rule in scoped_sandbox_dispatch::rollback_carries_only_the_exact_typed_receipt
    let cold = scoped_rollback_receipt(
        MajorOpKind::ProvisionSandbox,
        ScopedRollbackReceipt::<u64, (), ()>::Create(payload),
    );
    assert(cold == Some(ScopedRollbackReceipt::Create(payload)));
    let prepared = scoped_rollback_receipt(
        MajorOpKind::ClaimPreparedSandbox,
        ScopedRollbackReceipt::<u64, (), ()>::Create(payload),
    );
    assert(prepared == Some(ScopedRollbackReceipt::Create(payload)));
}
}
