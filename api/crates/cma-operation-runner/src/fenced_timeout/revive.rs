//! Select the retained Revive provider path before reopening conversations.

use std::future::Future;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_stop_spec.rs");

use super::{
    revive_rules::{
        revive_continues_image_update, revive_original_stop, revive_replacement_step,
        revive_resume_fence, revive_resume_read, revive_resume_route, revive_rollback_lookup,
        ReviveOriginalStop, ReviveReplacementObservation, ReviveReplacementStep, ReviveResumeFence,
        ReviveResumeRead, ReviveResumeRoute, ReviveRollbackAction,
    },
    Confirmed, OperationContext, Outcome,
};

pub trait RetainedRevivePort: Sync {
    type Target: Send + Sync;
    type Dispatch: Send + Sync;
    type Launch: Send;
    type Permit: Send;
    type Receipt: Send;
    type Error: Send;

    fn has_resume_permit(&self) -> Result<bool, Self::Error>;
    fn has_stopped_predecessor(&self) -> Result<bool, Self::Error>;
    fn dispatch(&self) -> impl Future<Output = Result<Option<Self::Dispatch>, Self::Error>> + Send;
    fn inspect_dispatched(
        &self,
        target: &Self::Target,
        dispatch: &Self::Dispatch,
    ) -> impl Future<Output = Result<Self::Receipt, Self::Error>> + Send;
    fn prepare_resume(&self, target: Self::Target) -> Self::Launch;
    fn reserve_resume(&self) -> impl Future<Output = Result<Self::Permit, Self::Error>> + Send;
    fn check_placement(&self) -> Result<(), Self::Error>;
    fn resume(
        &self,
        launch: Self::Launch,
        permit: Self::Permit,
    ) -> impl Future<Output = Result<Self::Receipt, Self::Error>> + Send;
    fn verify_successor(
        &self,
        dispatch: Option<&Self::Dispatch>,
        receipt: Self::Receipt,
    ) -> Result<Self::Receipt, Self::Error>;
}

// formal: blocked — The async ports read dispatch, reserve current custody, inspect or resume the provider, and verify the same successor. revive_resume_read selects the next observation, and revive_resume_route carries the exact dispatch into the selected effect. | fenced_timeout::retained_revive::revive_replays_a_dispatched_boot_without_resuming_again
pub async fn resume_retained<P: RetainedRevivePort>(
    port: &P,
    target: P::Target,
) -> Result<P::Receipt, P::Error> {
    let replay_permit = port.has_resume_permit()?;
    let first_read = revive_resume_read(replay_permit, None);
    let next_read = if first_read == ReviveResumeRead::StoppedPredecessor {
        revive_resume_read(replay_permit, Some(port.has_stopped_predecessor()?))
    } else {
        first_read
    };
    let dispatch = if next_read == ReviveResumeRead::Dispatch {
        port.dispatch().await?
    } else {
        None
    };

    let observed = match revive_resume_route(dispatch.as_ref()) {
        ReviveResumeRoute::Inspect(retained) => port.inspect_dispatched(&target, retained).await?,
        ReviveResumeRoute::Resume => {
            let launch = port.prepare_resume(target);
            let permit = port.reserve_resume().await?;
            port.check_placement()?;
            port.resume(launch, permit).await?
        }
    };
    port.verify_successor(dispatch.as_ref(), observed)
}

/// A provider stop port bound to the operation whose permits it reads.
pub trait ReviveStopAuthority: Sync {
    fn rollback_context(&self) -> &OperationContext;
}

pub trait ReviveRollbackPort: Sync {
    type Target: Send + Sync;
    type Permit: Send;
    type Error: Send;

    fn read_resume_permit(
        &self,
    ) -> impl Future<Output = Result<Confirmed<Option<Self::Permit>>, Self::Error>> + Send;
    fn fence_resume(
        &self,
        original: &Self::Target,
        permit: Self::Permit,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;
    fn verify_suspended(
        &self,
        target: &Self::Target,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    fn replacement(&self, original: &Self::Target) -> Self::Target;
    fn reserve_suspend(
        &self,
        replacement: &Self::Target,
    ) -> impl Future<Output = Result<Option<Self::Permit>, Self::Error>> + Send;
    fn check_rollback_placement(&self) -> Result<bool, Self::Error>;
    fn stop_replacement(
        &self,
        replacement: &Self::Target,
        permit: Self::Permit,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// The exact target whose physical suspension was confirmed by the Revive stop path.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ConfirmedReviveStop<T> {
    context: OperationContext,
    target: T,
}

impl<T> ConfirmedReviveStop<T> {
    /// Return the original provider-confirmed target for matching or renewed custody.
    #[cfg_attr(verus_keep_ghost, verus_spec(target =>
        ensures confirmed_revive_target_result(self, context, target),
    ))]
    pub fn target_for(&self, context: &OperationContext) -> Option<&T> {
        if context.renews_receiver_operation(&self.context) {
            Some(&self.target)
        } else {
            None
        }
    }
}

// formal: blocked — The provider port supplies physical stop evidence. Only the target returned by stop_revive can enter the receipt. | fenced_timeout::retained_revive::confirmed_revive_stop_borrows_the_exact_target_under_its_port_custody
pub async fn confirm_revive_stop<P: ReviveRollbackPort + ReviveStopAuthority>(
    port: &P,
    original: P::Target,
) -> Result<Option<ConfirmedReviveStop<P::Target>>, P::Error> {
    let context = port.rollback_context().clone();
    Ok(stop_revive(port, original)
        .await?
        .map(|target| ConfirmedReviveStop { context, target }))
}

// formal: blocked — The async store and provider ports execute revive_rollback_lookup, revive_resume_fence, revive_original_stop and revive_replacement_step in order, returning only the physically confirmed target. | fenced_timeout::retained_revive::revive_rollback_requires_physical_absence
pub async fn stop_revive<P: ReviveRollbackPort>(
    port: &P,
    original: P::Target,
) -> Result<Option<P::Target>, P::Error> {
    let resume_fenced = match revive_rollback_lookup(port.read_resume_permit().await?) {
        ReviveRollbackAction::Refused => return Ok(None),
        ReviveRollbackAction::VerifyOriginal => false,
        ReviveRollbackAction::FenceResume(permit) => {
            match revive_resume_fence(port.fence_resume(&original, permit).await?) {
                ReviveResumeFence::Yield => return Ok(None),
                ReviveResumeFence::VerifyOriginal => true,
            }
        }
    };

    match revive_original_stop(resume_fenced, port.verify_suspended(&original).await) {
        ReviveOriginalStop::Verified => return Ok(Some(original)),
        ReviveOriginalStop::Refused(error) => return Err(error),
        ReviveOriginalStop::VerifyReplacement => {}
    }

    let replacement = port.replacement(&original);
    let mut observed =
        ReviveReplacementObservation::InitialStop(port.verify_suspended(&replacement).await);
    loop {
        observed = match revive_replacement_step(observed) {
            ReviveReplacementStep::AlreadyStopped => return Ok(Some(replacement)),
            ReviveReplacementStep::ReserveSuspend => {
                ReviveReplacementObservation::Reservation(port.reserve_suspend(&replacement).await?)
            }
            ReviveReplacementStep::CheckPlacement(permit) => {
                ReviveReplacementObservation::Placement {
                    permit,
                    current: port.check_rollback_placement()?,
                }
            }
            ReviveReplacementStep::StopReplacement(permit) => {
                port.stop_replacement(&replacement, permit).await?;
                port.verify_suspended(&replacement).await?;
                return Ok(Some(replacement));
            }
            ReviveReplacementStep::Yield => return Ok(None),
        };
    }
}

// formal: blocked — The async ports first await durable dispatch and then send through the live receiver. Confirmed::resolve refuses a stale or superseded write before the send. | fenced_timeout::retained_revive::revive_sends_only_the_confirmed_reopen
pub async fn dispatch_revive_reopen<Batch, Receipt, Error>(
    batch: Batch,
    confirm: impl AsyncFnOnce(&Batch) -> Result<Confirmed<()>, Error>,
    send: impl AsyncFnOnce(Batch) -> Result<Receipt, Error>,
) -> Result<Option<Receipt>, Error> {
    let confirmed = confirm(&batch).await?;
    if confirmed.resolve(Outcome::Published) != Outcome::Published {
        return Ok(None);
    }
    send(batch).await.map(Some)
}

// formal: blocked — The async ports await publication and then open a separate follow-up transaction only when revive_continues_image_update selects it. | fenced_timeout::retained_revive::revive_checks_followup_after_confirmed_publication
pub async fn publish_revive_reopen<Error>(
    publish: impl Future<Output = Result<(Confirmed<()>, Option<bool>), Error>>,
    continue_update: impl AsyncFnOnce(),
) -> Result<Confirmed<()>, Error> {
    let (published, pending_update) = publish.await?;
    if revive_continues_image_update(published, pending_update) {
        continue_update().await;
    }
    Ok(published)
}
