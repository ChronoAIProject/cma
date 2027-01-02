//! Drive the retained Revive provider path before reopening conversations.

use std::future::Future;

use super::{
    revive_rules::{
        revive_continues_image_update, revive_original_stop, revive_replacement_step,
        revive_resume_fence, revive_resume_read,
        revive_resume_route, revive_rollback_lookup, ReviveOriginalStop, ReviveReplacementObservation,
        ReviveReplacementStep, ReviveResumeFence, ReviveResumeRead, ReviveResumeRoute,
        ReviveRollbackAction,
    },
    Confirmed, Outcome,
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
    fn check_start(
        &self,
        permit: &Self::Permit,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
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

// formal: blocked — Select and run the retained Revive provider path. | Store and provider awaits | revive_resume_read selects the persisted read and revive_resume_route selects inspection or Resume. The ports keep the original error and execute in the recorded order. | fenced_timeout::retained_revive::revive_replays_a_dispatched_boot_without_resuming_again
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
            port.check_start(&permit).await?;
            port.check_placement()?;
            port.resume(launch, permit).await?
        }
    };
    port.verify_successor(dispatch.as_ref(), observed)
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

// formal: blocked — Retain the first rollback refusal and return only the physically confirmed target. | Store and provider awaits | revive_rollback_lookup, revive_resume_fence, revive_original_stop and revive_replacement_step select the next effect from each completed observation. | fenced_timeout::retained_revive::revive_rollback_requires_physical_absence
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

// formal: blocked — Send the original batch after durable dispatch confirmation. | Store and receiver awaits | fenced_timeout::driver::Confirmed::resolve supplies the dispatch decision from the actual confirmation. | fenced_timeout::retained_revive::revive_sends_only_the_confirmed_reopen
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

// formal: blocked — Continue a retained image update after confirmed Revive publication. | Store publication and follow-up awaits | revive_continues_image_update decides from the actual confirmation and pending update. The caller keeps the original publication outcome. | fenced_timeout::retained_revive::revive_checks_followup_after_confirmed_publication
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
