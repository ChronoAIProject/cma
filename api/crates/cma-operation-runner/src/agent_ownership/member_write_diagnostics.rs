//! Debug records for writes to the Manager member document and their settlement.
//! A driver session can be reused. Join command intervals in order within
//! each replica and session hash, ending at its next terminal command.
use super::member_timing::{enabled, hash, micros, next_id, TARGET};
use super::member_turns::timing_is_recorded;
use super::OwnershipToken;
use cma_kit_mongo::transactions::driver_code;
use mongodb::{
    bson::{Bson, Document},
    error::Error,
    results::UpdateResult,
};
use std::{future::IntoFuture, marker::PhantomData};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("member_write_diagnostics_spec.rs");

/// Application observations read under the existing session and tracing scopes.
pub trait MemberWriteContext {
    fn session_mismatch(session: &Document, member: &str) -> bool;
    fn first_permit(session: &Document) -> Option<u64>;
    fn member_permit(session: &Document, member: &str) -> Option<u64>;
    fn labels() -> (&'static str, &'static str);
}

// formal: blocked — Project the binary session identifier supplied by the BSON driver before hashing. | member_write_diagnostics::member_write_diagnostics_distinguish_queue_expiry_and_write_conflict
fn session_hash(session: &Document) -> Option<String> {
    match session.get("id")? {
        Bson::Binary(id) => Some(hash(&id.bytes)),
        _ => None,
    }
}

pub struct MemberWrite<Context>(Option<CommandTiming<Context>>);

impl<Context: MemberWriteContext> MemberWrite<Context> {
    // formal: core — Check the actual tracing switch through the command timer and obtain permit observations from the session port. | agent_ownership::member_turns::timing_is_recorded
    pub fn start(
        operation: &'static str,
        member: &str,
        prior_member: Option<&str>,
        owner: Option<&OwnershipToken>,
        session: Option<&Document>,
    ) -> Self {
        if session.is_some_and(|session_id| Context::session_mismatch(session_id, member)) {
            tracing::error!(
                target: TARGET,
                operation,
                target_member = %member,
                "Unadmitted manager member fence write"
            );
        }
        let Some(mut timer) = CommandTiming::<Context>::start(operation, session) else {
            return Self(None);
        };
        if let Some(permit_id) = session.and_then(|id| Context::member_permit(id, member)) {
            timer.set_permit(Some(permit_id));
        }
        let member_sha256 = hash(member);
        let prior_member_sha256 = prior_member.map(hash);
        let agent_sha256 = owner.map(|token| hash(token.agent_id.as_str()));
        let (worker, phase) = Context::labels();
        tracing::debug!(target: TARGET, parent: None,
            operation,
            command_id = timer.id,
            member_sha256,
            prior_member_sha256 = prior_member_sha256.as_deref(),
            agent_sha256 = agent_sha256.as_deref(),
            epoch = owner.map(|token| token.epoch),
            session_sha256 = timer.session.as_deref(),
            permit_id = timer.permit_id,
            worker,
            phase,
            "Manager member write started"
        );
        Self(Some(timer))
    }

    // formal: core — Preserve the exact reply and read its matched count only for a successful command while recording. | agent_ownership::member_write_diagnostics::member_command_outcome
    pub async fn observe(
        self,
        write: impl IntoFuture<Output = mongodb::error::Result<UpdateResult>>,
    ) -> mongodb::error::Result<UpdateResult> {
        self.observe_match(write, |result| result.matched_count)
            .await
    }

    // formal: core — Await the same write and pass its exact driver reply through the command outcome rule. | agent_ownership::member_write_diagnostics::member_command_outcome
    pub async fn observe_match<T>(
        mut self,
        write: impl IntoFuture<Output = mongodb::error::Result<T>>,
        matched: impl FnOnce(&T) -> u64,
    ) -> mongodb::error::Result<T> {
        let result = write.await;
        if let Some(timer) = &mut self.0 {
            timer.finish(&result, result.as_ref().ok().map(matched));
        }
        result
    }
}

pub struct CommandTiming<Context> {
    context: PhantomData<fn() -> Context>,
    id: u64,
    operation: &'static str,
    session: Option<String>,
    permit_id: Option<u64>,
    started: Instant,
    finished: bool,
}

impl<Context: MemberWriteContext> CommandTiming<Context> {
    // formal: core — Start a timer only when the member debug target is enabled. | agent_ownership::member_turns::timing_is_recorded
    pub fn start(operation: &'static str, session: Option<&Document>) -> Option<Self> {
        if !timing_is_recorded(enabled()) {
            return None;
        }
        Some(Self {
            context: PhantomData,
            id: next_id(),
            operation,
            session: session.and_then(session_hash),
            permit_id: session.and_then(Context::first_permit),
            started: Instant::now(),
            finished: false,
        })
    }

    // formal: no decision — Store the supplied diagnostic permit ID.
    pub fn set_permit(&mut self, permit_id: Option<u64>) {
        self.permit_id = permit_id;
    }

    // formal: core — Apply the checked deadline state and emit its fixed diagnostic. | agent_ownership::member_write_diagnostics::member_command_deadline
    pub fn deadline(&mut self) {
        let outcome = member_command_deadline(&mut self.finished);
        self.emit(outcome, None, None, None);
    }

    // formal: core — Identify the actual optional driver code and emit the checked outcome. | agent_ownership::member_write_diagnostics::member_command_outcome
    pub fn finish<T>(&mut self, result: &mongodb::error::Result<T>, matched: Option<u64>) {
        self.finished = true;
        let error = result.as_ref().err();
        let observed = error.map(driver_code);
        self.emit(
            member_command_outcome(observed),
            observed.flatten(),
            matched,
            error,
        );
    }
}

impl<Context> CommandTiming<Context> {
    // formal: blocked — Read the driver labels and Tokio elapsed time for the outcome selected by member_command_outcome. | member_write_diagnostics::member_write_diagnostics_distinguish_queue_expiry_and_write_conflict
    fn emit(
        &self,
        outcome: &'static str,
        code: Option<i32>,
        matched: Option<u64>,
        error: Option<&Error>,
    ) {
        tracing::debug!(target: TARGET, parent: None,
            operation = self.operation,
            command_id = self.id,
            session_sha256 = self.session.as_deref(),
            permit_id = self.permit_id,
            elapsed_us = micros(self.started.elapsed()),
            outcome,
            driver_code = code,
            matched,
            transient_transaction = error.map(|error| error.contains_label(mongodb::error::TRANSIENT_TRANSACTION_ERROR)),
            unknown_commit = error.map(|error| error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT)),
            "Manager MongoDB operation finished"
        );
    }
}

impl<Context> Drop for CommandTiming<Context> {
    // formal: core — Emit cancellation only for an unfinished command timer. | agent_ownership::member_write_diagnostics::unfinished_member_command
    fn drop(&mut self) {
        if unfinished_member_command(self.finished) {
            self.emit("cancelled", None, None, None);
        }
    }
}

// MongoDB r8.0.0 src/mongo/base/error_codes.yml assigns WriteConflict code 112.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MONGODB_WRITE_CONFLICT: i32 = 112;

// Rule — Record a successful write, a write conflict, or the other driver failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_command_outcome_result(error, result)))]
pub fn member_command_outcome(error: Option<Option<i32>>) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("ok");
        reveal_strlit("write_conflict");
        reveal_strlit("driver_error");
    }
    match error {
        None => "ok",
        Some(Some(MONGODB_WRITE_CONFLICT)) => "write_conflict",
        Some(_) => "driver_error",
    }
}

// Rule — Record a deadline as a finished command with the exact deadline label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_command_deadline_result(*final(finished), result)))]
pub fn member_command_deadline(finished: &mut bool) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("deadline"); }
    *finished = true;
    "deadline"
}

// Rule — A timer drop reports cancellation exactly when no terminal observation was recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unfinished_member_command_result(finished, result)))]
pub fn unfinished_member_command(finished: bool) -> bool {
    !finished
}
