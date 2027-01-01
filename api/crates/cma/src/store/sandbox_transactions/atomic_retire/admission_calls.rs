//! The steps that a retirement takes from the owners of its policy, its debts, its Pause and its Home.

use cma_core_store::operation_claims::folded_retirement::{FoldedClaim, FoldedClaimOutcome};
use cma_core_store::sandbox_transactions::retirement_admission::{
    AdmittedRetirement, PendingRetirement, RetirementAdmissionCalls,
};
use cma_core_store::sandbox_transactions::retirement_finish::SealedRetirement;

use super::finish_calls::finish_seal;
use super::*;
use crate::sandbox::native_retire::{admit_retirement, RetireRequest, RetirementOutcome};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::agent_receiver_pause::{RetirementPause, RetirementReplacement};
use crate::store::native_retirement_action::{
    advance_past_migrated_debt, seal_children_and_inventory,
};

pub(super) const CALLS: RetirementAdmissionCalls<MongoSandboxStore> = RetirementAdmissionCalls {
    load: |store, tx, request, claim| {
        Box::pin(load_for_seal(
            store,
            tx,
            request.sandbox_id,
            request.owner,
            claim,
        ))
    },
    admit: admit_retirement,
    sealed_receipt: |parent, request, lease| {
        Seal::read(&parent.row, request.sandbox_id, request.owner, lease).map(|seal| seal.receipt)
    },
    pass_older_debts: |store, tx, request, lease, (has_predecessor, debts)| {
        Box::pin(advance_past_migrated_debt(
            store,
            tx,
            request,
            lease,
            has_predecessor,
            Some(debts),
        ))
    },
    preceding: |parent, lease| {
        let pause = RetirementPause::capture(&parent.row, &parent.aggregate, lease);
        let replacement = RetirementReplacement::capture(&parent.row, &parent.aggregate, lease);
        (
            pause.map(|pause| encode(&pause)),
            replacement.map(|next| encode(&next)),
        )
    },
    time: |now_ms| retirement_time(now_ms, Duration::ZERO),
    recovery: operator_recovery::CALLS,
};

/// W44/W45. Keep authorization evidence, the numbered seal and all child
/// writes in the transaction started by the caller.
pub(in crate::store) async fn seal_in_transaction(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    request: &RetireRequest<'_>,
) -> Result<RetirementOutcome, ApplyError> {
    seal_in_transaction_with_sandbox(store, scope, request, false)
        .await
        .map(|(outcome, _)| outcome)
}

pub(in crate::store) async fn seal_in_transaction_with_sandbox(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    request: &RetireRequest<'_>,
    reject_retained_transition: bool,
) -> Result<(RetirementOutcome, Sandbox), ApplyError> {
    let keep = reject_retained_transition;
    let admitted = store
        .core()
        .admit_retirement(store, scope.session(), request, keep, None, &CALLS)
        .await?;
    match admitted {
        AdmittedRetirement::Pending(pending) => {
            let (now_ms, member) = (request.now_ms, request.member);
            let sealed = seal_pending(store, scope, *pending, now_ms, member, None).await?;
            Ok((sealed.outcome, sealed.sandbox))
        }
        AdmittedRetirement::Replayed { outcome, sandbox } => Ok((outcome, *sandbox)),
        AdmittedRetirement::Answered(_) => Err(corrupt("unexpected claim early return")),
    }
}

pub(in crate::store) async fn seal_in_transaction_with_claim(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    request: &RetireRequest<'_>,
    reject_retained_transition: bool,
    folded_claim: FoldedClaim<'_>,
) -> Result<FoldedClaimOutcome<RetirementOutcome>, ApplyError> {
    let (keep, claim) = (reject_retained_transition, Some(&folded_claim));
    let admitted = store
        .core()
        .admit_retirement(store, scope.session(), request, keep, claim, &CALLS)
        .await?;
    let pending = match admitted {
        AdmittedRetirement::Pending(pending) => *pending,
        AdmittedRetirement::Answered(outcome) => return Ok(outcome),
        AdmittedRetirement::Replayed { .. } => {
            return Err(corrupt("claim seal missed replay encoding"));
        }
    };
    let (now_ms, member) = (request.now_ms, request.member);
    let sealed = seal_pending(store, scope, pending, now_ms, member, claim).await?;
    let encoded = sealed
        .claim_outcome
        .ok_or_else(|| corrupt("missing folded operation claim outcome"))?;
    Ok(FoldedClaimOutcome::Committed {
        outcome: sealed.outcome,
        encoded,
    })
}

/// Close the children of an admitted retirement and write its seal.
pub(super) async fn seal_pending(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    mut pending: PendingRetirement,
    now_ms: i64,
    member: &str,
    folded_claim: Option<&FoldedClaim<'_>>,
) -> Result<SealedRetirement, ApplyError> {
    let inventory = seal_children_and_inventory(
        store,
        scope,
        &pending.previous,
        &origin(&pending.receipt, pending.receipt.op_fence),
        &pending.now,
        now_ms,
        member,
        &mut pending.prefetch,
    )
    .await?;
    finish_seal(store, scope.session(), pending, inventory, folded_claim).await
}
