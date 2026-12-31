//! Store the progress of a cold Create under its original lease.

use super::rules::{
    answered_home_is_own, cold_progress_window, home_write_plan, late_answer_is_kept,
    late_answer_result, progress_next, release_route, ColdProgress, HomeWritePlan, ProgressNext,
    ProgressStep,
};
use super::{corrupt, refused_write, unavailable};
use crate::create_rollback::cold_receiver::{receiver_runtime, ALLOCATION_DISPATCH};
use crate::create_rollback::create_allocation_dispatch::cold_allocation_dispatch_forms;
use crate::create_rollback::home_dispatch::{
    cold_home_dispatch, provider_answer, sent_request, single_home_dispatch, HOME_ACK,
    HOME_DISPATCH,
};
use crate::create_rollback::home_dispatch_rules::{home_answer_accepted, HomeAnswerCustody};
use crate::guarded::{transition_with_fence_where, GuardedWriteError, TransitionOutcome};
use crate::sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS;
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::{retry::transient_retry_delay, signed, transactions::is_transient};
use cma_operation_runner::fenced_timeout::OperationContext;
use cma_sandbox_domain::OpExecPhase;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxHome};
use layer3_adapter::{HomeProvisionReceipt, HomeVolumeAttachment, ReleasedRuntime};
use mongodb::bson::{doc, serialize_to_document, Document};
use mongodb::ClientSession;
use std::future::Future;

/// Fence one release in the transaction of the write.
pub type ReleaseFence<S> = for<'a> fn(
    &'a S,
    &'a ReleasedRuntime,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), SandboxStoreError>>;

/// The release that the caller observed, and how its store fences it.
pub struct ObservedRelease<'a, S> {
    pub release: &'a ReleasedRuntime,
    pub store: &'a S,
    /// The store keeps release lanes.
    pub has_lanes: bool,
    pub fence: ReleaseFence<S>,
}

/// What the write of a dispatched Home finds and stores besides the aggregate.
#[derive(Debug, PartialEq)]
pub struct HomeWrite {
    pub guard: Document,
    pub answer: Option<Document>,
}

impl CoreStore {
    /// Publish a provider observation while retaining the original create lease.
    ///
    /// `encode` gives the replaced fields of the aggregate.
    // formal: blocked — Store the next aggregate without a release. | MongoDB driver | No choice here. write_cold_create_progress decides. | create_progress::progress_is_the_next_revision
    pub async fn save_cold_create_progress(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        encode: impl FnOnce(&Sandbox) -> Result<Document, SandboxStoreError>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let release = None::<ObservedRelease<'_, ()>>;
        self.write_cold_create_progress(ctx, expected_revision, next, encode, release, None)
            .await
    }

    /// Bind the initial Home to the observed release in the same transaction
    /// as the numbered Create write.
    // formal: blocked — Store the next aggregate against the observed release. | MongoDB driver | No choice here. write_cold_create_progress decides. | create_progress::progress_is_the_next_revision
    pub async fn save_cold_create_progress_against_release<S: Sync>(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        encode: impl FnOnce(&Sandbox) -> Result<Document, SandboxStoreError>,
        release: ObservedRelease<'_, S>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.write_cold_create_progress(ctx, expected_revision, next, encode, Some(release), None)
            .await
    }

    /// Bind the Home that this Create dispatched, with the provider's answer if it has one.
    // formal: blocked — Store the bound Home, and keep a late answer on its own. | MongoDB driver and the provider's receipt type | Decided by create_progress::rules::late_answer_is_kept and create_progress::rules::late_answer_result. | create_progress::an_answer_names_the_stored_home
    pub async fn save_dispatched_home(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        answer: Option<&HomeProvisionReceipt>,
        encode: impl FnOnce(&Sandbox) -> Result<Document, SandboxStoreError>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let home = next
            .lifecycle
            .home
            .as_deref()
            .and_then(SandboxHome::attachment)
            .ok_or(SandboxStoreError::Conflict)?;
        let write = dispatched_home(ctx, &home, answer)?;
        let release = None::<ObservedRelease<'_, ()>>;
        let written = self
            .write_cold_create_progress(ctx, expected_revision, next, encode, release, Some(write))
            .await;
        match answer {
            Some(answer) if late_answer_is_kept(written.as_ref().ok().copied()) => {
                let retained = self
                    .retain_home_ack(ctx, next.owner.as_str(), answer)
                    .await?;
                late_answer_result(written, retained)
            }
            _ => written,
        }
    }

    // formal: blocked — Check the next aggregate, then store it alone or with the fence of its release. | MongoDB driver and BSON | Decided by create_progress::rules::cold_progress_window and create_progress::rules::release_route. | create_progress::progress_is_the_next_revision
    async fn write_cold_create_progress<S: Sync>(
        &self,
        ctx: &OperationContext,
        expected_revision: u64,
        next: &Sandbox,
        encode: impl FnOnce(&Sandbox) -> Result<Document, SandboxStoreError>,
        release: Option<ObservedRelease<'_, S>>,
        home: Option<HomeWrite>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let forms = cold_allocation_dispatch_forms(ctx)?;
        let window = cold_progress_window(ColdProgress {
            phase: ctx.lease.phase,
            sandbox_id: ctx.sandbox_id.as_str(),
            runtime_generation: ctx.runtime_generation,
            stored_revision: expected_revision,
            next_sandbox_id: next.id.as_str(),
            next_status: next.status,
            next_revision: next.revision,
            next_runtime: receiver_runtime(next),
        })
        .ok_or(SandboxStoreError::InvalidTransaction(
            "invalid cold create progress",
        ))?;
        next.validate().map_err(corrupt)?;
        let has_lanes = release.as_ref().is_some_and(|release| release.has_lanes);
        let route = release_route(release.as_ref(), has_lanes);
        let mut held = vec![held_progress(ctx, &forms, next, expected_revision, window)?];
        if route.initial_home {
            held.push(without_home());
        }
        let mut fields = encode(next)?;
        if let Some(home) = home {
            held.push(home.guard);
            if let Some(answer) = home.answer {
                fields.insert(HOME_ACK, answer);
            }
        }
        let predicate = doc! {"$and": held};
        let update = doc! {"$set": fields};
        let Some(release) = route.fenced else {
            let mut session = self
                .sandboxes()
                .client()
                .start_session()
                .await
                .map_err(unavailable)?;
            return transition_with_fence_where(
                &self.sandboxes(),
                &mut session,
                ctx.sandbox_id.as_str(),
                ctx.lease.op_fence,
                "provisioning",
                predicate,
                update,
            )
            .await
            .map_err(refused_write);
        };
        let mut driver = MongoColdCreateProgressDriver {
            core: self,
            ctx,
            release,
            predicate,
            update,
        };
        run_transactional_cold_create_progress(&mut driver).await
    }
}

/// The held row before its deadline, at the observed revision, with a dispatch and no runtime.
// formal: blocked — Name the held row and every field that the write relies on. | BSON | Decided by create_progress::rules::cold_progress_window. The caller passes its comparison. | create_progress::a_write_names_the_held_row
pub fn held_progress(
    ctx: &OperationContext,
    forms: &[Document; 2],
    next: &Sandbox,
    stored_revision: u64,
    window: &str,
) -> Result<Document, SandboxStoreError> {
    let authority = operation_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
    let revision =
        signed(stored_revision, "Sandbox revision").map_err(SandboxStoreError::Corrupt)?;
    Ok(doc! {"$and": [
        authority,
        {"$expr": {"$and": [
            {"$eq": ["$revision", revision]},
            {"$eq": ["$owner", {"$literal": next.owner.as_str()}]},
            {"$in": [format!("${ALLOCATION_DISPATCH}"), {"$literal": forms.as_slice()}]},
            {window: [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
        ]}},
    ]})
}

/// The row has no Home yet.
// formal: blocked — Name the missing Home. | BSON | Decided by create_progress::rules::release_route. The caller asks for it only with a release. | create_progress::a_write_names_the_held_row
pub fn without_home() -> Document {
    doc! {"$expr": {"$in": [
        {"$type": "$record.lifecycle.home"}, ["missing", "null"],
    ]}}
}

/// The dispatch that the row must hold, and the answer that is stored with the Home.
// formal: blocked — Name the marker and the recorded answer that the plan allows. | BSON and the provider's receipt type | Decided by create_progress::rules::home_write_plan. answer_is_own judges the answer. | create_progress::a_home_write_names_its_marker_and_answer
pub fn dispatched_home(
    ctx: &OperationContext,
    home: &HomeVolumeAttachment,
    answer: Option<&HomeProvisionReceipt>,
) -> Result<HomeWrite, SandboxStoreError> {
    let plain = cold_home_dispatch(ctx, &home.request)?;
    let single = single_home_dispatch(plain.clone());
    match home_write_plan(answer, |answer| answer_is_own(ctx, home, answer)) {
        HomeWritePlan::EitherMarker => Ok(HomeWrite {
            guard: doc! { HOME_DISPATCH:{"$in":[plain, single]}, HOME_ACK:{"$exists":false}},
            answer: None,
        }),
        HomeWritePlan::SingleMarker(answer) => {
            let answer = serialize_to_document(answer).map_err(corrupt)?;
            Ok(HomeWrite {
                guard: doc! { HOME_DISPATCH:single, "$or":[{HOME_ACK:{"$exists":false}},{HOME_ACK:&answer}]},
                answer: Some(answer),
            })
        }
        HomeWritePlan::Refuse => Err(SandboxStoreError::Conflict),
    }
}

/// The answer to this request, for exactly the Home that is stored next.
// formal: blocked — Compare the answer with the request and with the Home. | The provider's receipt type | Decided by create_rollback::home_dispatch_rules::home_answer_accepted and create_progress::rules::answered_home_is_own. | create_progress::an_answer_names_the_stored_home
fn answer_is_own(
    ctx: &OperationContext,
    home: &HomeVolumeAttachment,
    answer: &HomeProvisionReceipt,
) -> bool {
    let accepted = home_answer_accepted(
        HomeAnswerCustody::Returned {
            requested_sandbox: &home.request.sandbox_id,
            sandbox: ctx.sandbox_id.as_str(),
        },
        provider_answer(answer),
        sent_request(ctx, &home.request),
        |answered, sent| answered == sent,
        |sent, answered| sent == answered,
    );
    answered_home_is_own(accepted, answer.home(), home, |answered, home| {
        answered == home
    })
}

enum ProgressApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

trait ColdCreateProgressDriver: Send {
    type Session: Send;

    fn start(
        &mut self,
    ) -> impl Future<Output = Result<Self::Session, mongodb::error::Error>> + Send;

    fn apply(
        &mut self,
        session: &mut Self::Session,
    ) -> impl Future<Output = Result<TransitionOutcome, ProgressApplyError>> + Send;

    fn abort_refusal(
        &mut self,
        session: &mut Self::Session,
    ) -> impl Future<Output = Result<(), mongodb::error::Error>> + Send;

    fn abort_best_effort(&mut self, session: &mut Self::Session)
        -> impl Future<Output = ()> + Send;

    fn commit(&mut self, session: &mut Self::Session)
        -> impl Future<Output = CommitOutcome> + Send;
}

struct MongoColdCreateProgressDriver<'a, S> {
    core: &'a CoreStore,
    ctx: &'a OperationContext,
    release: &'a ObservedRelease<'a, S>,
    predicate: Document,
    update: Document,
}

impl<S: Sync> ColdCreateProgressDriver for MongoColdCreateProgressDriver<'_, S> {
    type Session = ClientSession;

    // formal: blocked — Open one session and its transaction. | MongoDB driver | No choice here. | create_progress::an_unanswered_read_confirms_nothing
    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error> {
        let mut session = self.core.sandboxes().client().start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    // formal: blocked — Fence the release first, then write the aggregate in the same transaction. | MongoDB driver | No choice here. progress_next decides what follows. | create_progress::an_unanswered_read_confirms_nothing
    async fn apply(
        &mut self,
        session: &mut Self::Session,
    ) -> Result<TransitionOutcome, ProgressApplyError> {
        (self.release.fence)(self.release.store, self.release.release, session)
            .await
            .map_err(ProgressApplyError::Domain)?;
        transition_with_fence_where(
            &self.core.sandboxes(),
            session,
            self.ctx.sandbox_id.as_str(),
            self.ctx.lease.op_fence,
            "provisioning",
            self.predicate.clone(),
            self.update.clone(),
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ProgressApplyError::Driver(error),
            GuardedWriteError::Invalid(message) => {
                ProgressApplyError::Domain(SandboxStoreError::Corrupt(message))
            }
        })
    }

    // formal: blocked — End the transaction and report a failed end. | MongoDB driver | No choice here. | create_progress::an_unanswered_read_confirms_nothing
    async fn abort_refusal(
        &mut self,
        session: &mut Self::Session,
    ) -> Result<(), mongodb::error::Error> {
        session.abort_guarded().await
    }

    // formal: blocked — End the transaction after a driver error. | MongoDB driver | No choice here. The first error stands. | create_progress::an_unanswered_read_confirms_nothing
    async fn abort_best_effort(&mut self, session: &mut Self::Session) {
        let _ = session.abort_guarded().await;
    }

    // formal: blocked — Commit the transaction. | MongoDB driver | No choice here. progress_next decides what follows. | create_progress::an_unanswered_read_confirms_nothing
    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome {
        commit_transaction(session).await
    }
}

/// Repeat the write only after an attempt that is known to have no effect.
// formal: blocked — Run the attempts one after the other and wait between them. | MongoDB driver errors and the clock | Decided by create_progress::rules::progress_next. | create_progress::only_an_attempt_without_effect_is_repeated
async fn run_transactional_cold_create_progress<D: ColdCreateProgressDriver>(
    driver: &mut D,
) -> Result<TransitionOutcome, SandboxStoreError> {
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let next = |step| progress_next(step, attempt, TRANSACTION_ATTEMPTS);
        let mut session = match driver.start().await {
            Ok(session) => session,
            Err(error) => match next(failed_step(&error)) {
                ProgressNext::TryAgain => continue,
                _ => return Err(unavailable(error)),
            },
        };
        let (step, result) = match driver.apply(&mut session).await {
            Ok(outcome) => (ProgressStep::Written(outcome), Ok(outcome)),
            Err(ProgressApplyError::Domain(error)) => (ProgressStep::Refused, Err(error)),
            Err(ProgressApplyError::Driver(error)) => {
                driver.abort_best_effort(&mut session).await;
                match next(failed_step(&error)) {
                    ProgressNext::TryAgain => continue,
                    _ => return Err(unavailable(error)),
                }
            }
        };
        if next(step) != ProgressNext::Commit {
            driver
                .abort_refusal(&mut session)
                .await
                .map_err(unavailable)?;
            return result;
        }
        let committed = match driver.commit(&mut session).await {
            CommitOutcome::Committed => ProgressStep::Committed,
            CommitOutcome::Retry(_) => ProgressStep::CommitAborted,
            CommitOutcome::Failed(_) | CommitOutcome::Unknown(_) => ProgressStep::CommitUncertain,
        };
        match next(committed) {
            ProgressNext::Applied => return Ok(TransitionOutcome::Applied),
            ProgressNext::TryAgain => continue,
            _ => {
                return Err(SandboxStoreError::Unavailable(
                    "Create Home reservation commit unresolved".into(),
                ))
            }
        }
    }
    unreachable!("cold create progress has a nonzero transaction attempt limit")
}

// formal: blocked — Read the retry label of the driver's error. | MongoDB driver error | No choice here. progress_next decides what follows. | create_progress::only_an_attempt_without_effect_is_repeated
fn failed_step(error: &mongodb::error::Error) -> ProgressStep {
    ProgressStep::Failed {
        transient: is_transient(error),
    }
}

#[cfg(test)]
#[path = "save_tests.rs"]
mod tests;
