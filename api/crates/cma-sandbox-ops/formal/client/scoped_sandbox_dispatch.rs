use cma_operation_runner::fenced_timeout::Confirmed;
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

pub fn check_publication_is_applied_rule(confirmation: Option<Confirmed<()>>) {
    let trace = publication_is_applied(confirmation);
    assert(trace <==> (confirmation matches Some(confirmed) && confirmed is Applied)); // checks publication_is_applied_rule with check_publication_is_applied_rule in scoped_sandbox_dispatch::numbered_publication_traces_only_applied
}

pub fn check_publication_signed_millis_rule(elapsed: Option<u128>) {
    let result = publication_signed_millis(elapsed);
    assert(result.is_some() <==> (elapsed matches Some(ms) && ms <= i64::MAX as u128)); // checks publication_signed_millis_rule with check_publication_signed_millis_rule in scoped_sandbox_dispatch::numbered_publication_traces_only_applied
    let limit = publication_signed_millis(Some(i64::MAX as u128));
    assert(limit == Some(i64::MAX));
}

pub fn check_supports_numbered_sandbox_rule(kind: MajorOpKind) {
    let supported = supports_numbered_sandbox(kind);
    assert(supported <==> (kind is ProvisionSandbox || kind is ClaimPreparedSandbox || kind is PauseSandbox || kind is ReviveSandbox || kind is UpdateSandboxImage)); // checks supports_numbered_sandbox_rule with check_supports_numbered_sandbox_rule in scoped_sandbox_dispatch::numbered_dispatch_preserves_prepared_and_cold_separation
    let prepared = supports_numbered_sandbox(MajorOpKind::ClaimPreparedSandbox);
    assert(prepared);
    let retirement = supports_numbered_sandbox(MajorOpKind::RetireSandbox);
    assert(!retirement);
}

pub fn check_image_update_sandbox_rule(original: u64, target: u64) {
    let found = image_update_sandbox::<_, _, ()>(Ok(Some((original, target))));
    assert(found == Some(original)); // checks image_update_sandbox_rule with check_image_update_sandbox_rule in scoped_sandbox_dispatch::image_update_read_preserves_the_original_sandbox
    let missing = image_update_sandbox::<u64, u64, ()>(Ok(None));
    assert(missing is None);
    let failed = image_update_sandbox::<u64, u64, ()>(Err(()));
    assert(failed is None);
}
}
