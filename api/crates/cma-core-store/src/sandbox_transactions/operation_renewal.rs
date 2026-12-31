//! Renew the lease of one running Sandbox operation.

use super::operation_claim_rules::renewal_retry_phase;
use super::operation_phase::{MeasuredPhase, SandboxPhaseStore, SandboxPhases};
use super::operation_phase_rules::{fence_refusal, marker_receipt};
use super::phase_write::{finish_readback, PhaseWrite};
use super::ApplyError;
use crate::guarded::check_fence;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

impl<S: SandboxPhaseStore> SandboxPhases<'_, S> {
    // formal: blocked — Write the renewal and read an unknown commit back. | MongoDB driver and async closure | Decided by sandbox_transactions::phase_write_rules::readback_outcome. | sandbox_operation_claims::an_unanswered_renewal_confirms_no_lease
    pub async fn renew_operation_lease(
        &self,
        ctx: &OperationContext,
        now_ms: i64,
    ) -> Result<Confirmed<ActiveOpLease>, SandboxStoreError> {
        let written = self
            .store
            .core()
            .run_phase_write(
                self,
                ctx,
                || {
                    self.store
                        .measure(ctx.lease.op_kind, MeasuredPhase::Admission)
                },
                |phases, ctx, session| Box::pin(phases.renew_in_session(ctx, now_ms, session)),
            )
            .await?;
        match written {
            PhaseWrite::Known(result) => Ok(result),
            PhaseWrite::Unknown {
                session,
                error,
                applied: renewed,
                measurement,
            } => {
                let result = async {
                    let mut receipt = ctx.clone();
                    receipt.lease = renewed.clone();
                    let predicate =
                        self.held_lease(&receipt, renewed.phase, renewed.lease_until_ms)?;
                    self.store
                        .read_operation_commit(&session, predicate, error)
                        .await?;
                    Ok(Confirmed::Replayed(renewed))
                }
                .await;
                finish_readback(measurement, result)
            }
        }
    }

    // formal: blocked — Judge the fence, then extend the lease in the phase that still holds it. | MongoDB driver and async trait | Decided by sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::operation_claim_rules::renewal_retry_phase and sandbox_transactions::operation_phase_rules::marker_receipt. | sandbox_operation_claims::a_refused_renewal_also_tries_the_rollback
    async fn renew_in_session(
        &self,
        ctx: &OperationContext,
        now_ms: i64,
        session: &mut ClientSession,
    ) -> Result<Confirmed<ActiveOpLease>, ApplyError> {
        let sandboxes = self.store.core().sandboxes();
        let fence = check_fence(&sandboxes, session, ctx.resource_id(), ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let Some(mut renewed) = ctx.lease.renew(now_ms) else {
            return Ok(Confirmed::Superseded);
        };
        let held = |phase| {
            self.held_lease(ctx, phase, ctx.lease.lease_until_ms)
                .map_err(ApplyError::Domain)
        };
        let mutation = doc! { "$set": { "op_lease.lease_until_ms": renewed.lease_until_ms } };
        let mut outcome = self
            .write_phase_where_in_session(ctx, session, held(renewed.phase)?, mutation.clone())
            .await?;
        if let Some(phase) = renewal_retry_phase(&outcome, renewed.phase) {
            // A concurrent R1 can preserve the lease while advancing its phase.
            outcome = self
                .write_phase_where_in_session(ctx, session, held(phase)?, mutation)
                .await?;
            renewed.phase = phase;
        }
        Ok(marker_receipt(outcome, renewed))
    }

    // formal: blocked — Match the operation in one phase with the exact end of its lease. | BSON | No choice here. The phase filter names the operation. | sandbox_operation_claims::a_refused_renewal_also_tries_the_rollback
    fn held_lease(
        &self,
        ctx: &OperationContext,
        phase: OpExecPhase,
        lease_until_ms: i64,
    ) -> Result<Document, SandboxStoreError> {
        let mut filter = self.filters(ctx, phase, true)?;
        filter.insert("op_lease.lease_until_ms", lease_until_ms);
        Ok(filter)
    }
}
