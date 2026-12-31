//! Pass the steps of this store to the image update admission of Core Store.

use super::{conflict, read_sandbox, sandbox_replacement_fields, ApplyError, MongoSandboxStore};
use crate::agent_lifecycle::valid_immutable_image;
use crate::store::agent_log_segments::transaction_scope::{StoreScope, TransactionScope};
use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
use cma_core_store::sandbox_transactions::image_update_followup::{
    FollowupAdmission, ImageUpdateFollowupStore, StagedFollowup,
};
use cma_core_store::sandbox_transactions::image_update_permits::ImageUpdateTarget;
use cma_core_store::sandbox_transactions::image_update_request::{
    followup_request, followup_row, open_image_followup, ActiveImageUpdate, ActiveUpdateCalls,
    ImageUpdateIntent, PausedImageUpdate, PausedUpdateCalls,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxReviveCause, SandboxStatus};
use mongodb::bson::Document;
use mongodb::ClientSession;

type StagedUpdate<'session> = (
    &'session mut ClientSession,
    Sandbox,
    ActiveOpLease,
    ImageUpdateTarget,
);

impl ImageUpdateFollowupStore for MongoSandboxStore {
    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError> {
        read_sandbox(row)
    }

    fn server_time_ms(&self) -> BoxFuture<'_, Result<i64, SandboxStoreError>> {
        Box::pin(async move {
            self.sandbox_phases(SandboxStatus::Active.as_str())
                .server_time_ms()
                .await
        })
    }

    fn stage_followup<'a>(
        &'a self,
        session: &'a mut ClientSession,
        expected: &'a Sandbox,
        admission: FollowupAdmission<'a>,
    ) -> BoxFuture<'a, mongodb::error::Result<StagedFollowup>> {
        Box::pin(async move {
            let scope = TransactionScope::start(session).await?;
            let staged = self
                .stage_image_update_followup(
                    scope,
                    expected,
                    admission.owner_member,
                    admission.owner_epoch,
                    admission.admitted_at_ms,
                )
                .await;
            Ok(staged.map(|staged| staged.map(|(_, rotating, lease)| (rotating, lease))))
        })
    }

    fn wake_admission(&self) {
        self.sandbox_admitted.notify_one();
    }
}

impl MongoSandboxStore {
    /// Stage the exact Active admission and child parking in one scope.
    /// The caller retains the session to write its own receipt before commit.
    pub(in crate::store) async fn stage_active_image_update_with_agents<'session>(
        &self,
        scope: TransactionScope<'session>,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
    ) -> Result<StagedUpdate<'session>, ApplyError> {
        self.stage_active_image_update_with_evidence(scope, expected, request, None)
            .await
    }

    /// Stage the maintenance evidence in the same admission as the child parking.
    pub(in crate::store) async fn stage_active_image_update_with_evidence<'session>(
        &self,
        mut scope: TransactionScope<'session>,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
        evidence: Option<&Sandbox>,
    ) -> Result<StagedUpdate<'session>, ApplyError> {
        let (next, lease, target) = scope
            .stage_active_image_update(self, expected, request, evidence)
            .await?;
        let session = self
            .park_idle_retained_update_agents(scope, &next, &lease, request.at)
            .await?;
        Ok((session, next, lease, target))
    }

    /// Redrive the admitted target after the original-image Revive publishes.
    /// The caller commits this session before waking the Op 8 dispatcher.
    pub(in crate::store) async fn stage_image_update_followup<'session>(
        &self,
        mut scope: TransactionScope<'session>,
        expected: &Sandbox,
        owner_member: &str,
        owner_epoch: u64,
        admitted_at_ms: i64,
    ) -> Result<Option<(&'session mut ClientSession, Sandbox, ActiveOpLease)>, ApplyError> {
        let Some(followup) = open_image_followup(expected)? else {
            return Ok(None);
        };
        let row = scope
            .find_one(&self.sandboxes, followup_row(expected, &followup))
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let request = followup_request(
            &row,
            expected,
            &followup,
            admitted_at_ms,
            valid_immutable_image,
        )?;
        let (session, next, lease, _) = self
            .stage_active_image_update_with_agents(
                scope,
                expected,
                ActiveImageUpdate {
                    request_id: &request.request_id,
                    operation_id: &request.operation_id,
                    target_image: followup.target_image,
                    owner_member,
                    owner_epoch,
                    admitted_at_ms,
                    at: &request.at,
                },
            )
            .await?;
        Ok(Some((session, next, lease)))
    }

    /// Admit the original image through Op 7 and keep the request on its row.
    pub(in crate::store) async fn stage_paused_image_update(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        request: PausedImageUpdate<'_>,
    ) -> Result<(Sandbox, ActiveOpLease, ImageUpdateIntent), ApplyError> {
        let calls = PausedUpdateCalls {
            store: self,
            immutable_image: valid_immutable_image,
            stored_version: crate::store::work_schema::sandbox_version,
            admit_revive: |store: &Self, session, current, request| {
                Box::pin(store.admit_same_image_revive_at(
                    session,
                    current,
                    SameImageRevive {
                        operation_id: request.first_leg_id,
                        owner_member: request.owner_member,
                        owner_epoch: request.owner_epoch,
                        cause: SandboxReviveCause::ExplicitRequest,
                        at: request.at,
                        pending_followup_update: Some(request.target_image),
                    },
                    Some(request.admitted_at_ms),
                ))
            },
        };
        self.core()
            .stage_paused_image_update(session, current, request, calls)
            .await
    }

    /// The caller fences the qualified release before passing the captured
    /// Active row. This write shares the session with participant fencing.
    pub(in crate::store) async fn stage_active_image_update(
        &self,
        session: &mut ClientSession,
        expected: &Sandbox,
        request: ActiveImageUpdate<'_>,
        evidence: Option<&Sandbox>,
    ) -> Result<(Sandbox, ActiveOpLease, ImageUpdateTarget), ApplyError> {
        let calls = ActiveUpdateCalls {
            store: self,
            immutable_image: valid_immutable_image,
            decode: read_sandbox,
            encode: sandbox_replacement_fields,
            fence_idle: |store: &Self, current, at, session| {
                Box::pin(store.fence_image_update_idle(current, at, session))
            },
            record_saved: |store, session, next, previous_revision| {
                Box::pin(async move {
                    crate::store::sandbox_usage::save::record_saved(
                        store,
                        session,
                        next,
                        previous_revision,
                    )
                    .await
                    .map_err(ApplyError::from)
                })
            },
            append_event: |store, session, next, event| {
                Box::pin(async move {
                    crate::store::sandbox_events::append_in_transaction(
                        store,
                        session,
                        &next.id,
                        next.updated_at.clone(),
                        event,
                    )
                    .await?;
                    Ok(())
                })
            },
        };
        self.core()
            .stage_active_image_update(session, expected, request, evidence, calls)
            .await
    }
}
