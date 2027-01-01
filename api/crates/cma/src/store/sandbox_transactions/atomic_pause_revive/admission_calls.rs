//! The steps of a Pause, a Revive and an image update that belong to other owners of this store.

use cma_core_store::sandbox_transactions::retained_admission::{
    AdmissionSteps, PauseAdmissionCalls, PauseCohortStage,
};
use cma_core_store::sandbox_transactions::revive_publication::admission::RetainedOperation;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::Document;
use mongodb::ClientSession;

use super::super::transaction::{retained_operation_fields, validate_retained_admission};
use super::agents::{agent_calls, AuditedLog};
use super::command::retained_command_epoch;
use super::credit::GuardedCreditPause;
use super::revive::admission_calls;
use super::{command_apply_error, RetainedPause, SameImageRevive};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::read_sandbox;
use crate::store::workspaces::read_workspace;

const ADMISSION_STEPS: AdmissionSteps<MongoSandboxStore> = AdmissionSteps {
    validate: validate_retained_admission,
    successor: |store, row, next| {
        Box::pin(store.retained_successor(
            row,
            next.kind,
            next.id,
            next.member,
            next.admitted_at_ms,
        ))
    },
};

/// Write one retained operation with the events and the usage of this store.
pub(super) fn stage_operation<'a>(
    store: &'a MongoSandboxStore,
    session: &'a mut ClientSession,
    operation: RetainedOperation<'a>,
) -> BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(store.stage_retained_operation(
        session,
        operation.previous,
        operation.row,
        operation.next,
        operation.lease,
        operation.fields,
    ))
}

pub(super) fn pause_calls<'a>(
) -> PauseAdmissionCalls<MongoSandboxStore, AuditedLog, GuardedCreditPause<'a>> {
    PauseAdmissionCalls {
        steps: ADMISSION_STEPS,
        agents: agent_calls(),
        read_workspace,
        operation_fields: retained_operation_fields,
        stage: stage_operation,
        hold_credit: |store, scope, expected, agents, credit| {
            Box::pin(store.hold_credit_pause(scope, expected, agents, credit))
        },
        settle_turn: |store, session, turn| {
            Box::pin(async move {
                store
                    .settle_pause_turn(
                        session,
                        turn.pause,
                        turn.previous,
                        turn.agent_fence,
                        turn.cutoff,
                    )
                    .await
                    .map_err(command_apply_error)
            })
        },
    }
}

impl MongoSandboxStore {
    /// Stage the parent of Op 6 in the session used to settle its children.
    /// Inactivity and SpendStop callers must fence their policy and quiet-work
    /// evidence in that same session before committing.
    #[cfg(test)]
    pub(in crate::store) async fn stage_retained_pause(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: RetainedPause<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        use layer2_core::sandbox::lifecycle::{AdmissionRequest, MajorOpKind};

        let row = self
            .read_retained_admission(session, expected, AdmissionRequest::Pause)
            .await?;
        let lease = self
            .retained_successor(
                &row,
                MajorOpKind::PauseSandbox,
                request.operation_id,
                request.owner_member,
                None,
            )
            .await?;
        if self
            .core()
            .pending_legacy_reuse(&expected.id, session)
            .await
            .map_err(ApplyError::Driver)?
        {
            return Err(super::conflict());
        }
        let pausing =
            cma_core_store::sandbox_transactions::retained_admission::stage_pausing_sandbox(
                self,
                session,
                (expected, &row),
                request,
                &lease,
                &pause_calls(),
            )
            .await?;
        Ok((pausing, lease))
    }

    /// Reuse a Mongo clock observation captured before the caller opened the scope.
    pub(in crate::store) async fn stage_retained_pause_with_agents_at<'session>(
        &self,
        scope: TransactionScope<'session>,
        expected: &Sandbox,
        request: RetainedPause<'_>,
        admitted_at_ms: Option<i64>,
    ) -> Result<(&'session mut ClientSession, Sandbox, ActiveOpLease), ApplyError> {
        self.core()
            .admit_retained_pause(
                self,
                scope,
                expected,
                request,
                admitted_at_ms,
                &pause_calls(),
            )
            .await
    }

    pub(super) async fn stage_pause_cohort<'session>(
        &self,
        scope: TransactionScope<'session>,
        expected: &Sandbox,
        parent: &Document,
        request: RetainedPause<'_>,
        lease: &ActiveOpLease,
    ) -> Result<PauseCohortStage<'session>, ApplyError> {
        self.core()
            .stage_pause_cohort(
                self,
                scope,
                (expected, parent),
                request,
                lease,
                &pause_calls(),
            )
            .await
    }

    /// Park the exact idle cohort after the caller stages guarded Op 8 admission.
    /// The caller commits the returned session together with the update receipt.
    pub(in crate::store) async fn park_idle_retained_update_agents<'session>(
        &self,
        scope: TransactionScope<'session>,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<&'session mut ClientSession, ApplyError> {
        self.core()
            .park_idle_update_agents(
                self,
                scope,
                sandbox,
                (lease, at),
                read_sandbox,
                &agent_calls(),
            )
            .await
    }

    /// Admit Op 7 alongside the caller's receipt, after its authorization and
    /// release checks. The caller owns the transaction and any post-commit wake.
    pub(in crate::store) async fn admit_same_image_revive(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: SameImageRevive<'_>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        self.admit_same_image_revive_at(session, expected, request, None)
            .await
    }

    /// Reuse a Mongo clock observation captured before the caller opened the transaction.
    pub(in crate::store) async fn admit_same_image_revive_at(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: SameImageRevive<'_>,
        admitted_at_ms: Option<i64>,
    ) -> Result<(Sandbox, ActiveOpLease), ApplyError> {
        let calls = (&admission_calls(), &ADMISSION_STEPS);
        self.core()
            .admit_same_image_revive(self, session, expected, request, admitted_at_ms, calls)
            .await
    }

    pub(in crate::store) async fn stage_command_revive(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        row: &Document,
        planned: &Sandbox,
    ) -> Result<(), ApplyError> {
        let calls = (&admission_calls(), &ADMISSION_STEPS);
        let plan = (planned, retained_command_epoch as fn(&Document) -> _);
        self.core()
            .stage_command_revive(self, session, (current, row), plan, calls)
            .await
    }
}
