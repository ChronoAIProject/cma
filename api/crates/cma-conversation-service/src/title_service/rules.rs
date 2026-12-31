//! Decisions made before title generation, durable dispatch and completion.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Preserve the transcript returned by the Store or require evidence when it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_transcript_rule(observed, result)))]
pub fn title_transcript<T>(observed: Option<T>) -> Result<T, ()> {
    match observed {
        Some(transcript) => Ok(transcript),
        None => Err(()),
    }
}

// Rule — A coordination holder must contain a non-whitespace character and fit within 256 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_holder_rule(holder, result)))]
pub fn title_holder(holder: &str) -> bool {
    holder.as_bytes().len() <= 256 && holder.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !character.is_whitespace()))]
        |character: char| !character.is_whitespace(),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TitleMode {
    Generate,
    FallbackOnly,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleEvidence<'a, T> {
    Legacy,
    Ready,
    Unknown,
    Retained(Option<&'a T>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum TitlePlan<'a, T, C, G> {
    Publish(&'a T),
    Refuse,
    Fallback { settle: bool },
    Legacy(&'a C, &'a G),
    Custody(&'a C, &'a G),
}

// Rule — Accepted evidence wins. An unresolved generation cannot dispatch again. A fallback-only claim never sends.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_plan_rule(mode, state, context, generator, result)))]
pub fn title_plan<'a, T, C, G>(
    mode: TitleMode,
    state: TitleEvidence<'a, T>,
    context: Option<&'a C>,
    generator: Option<&'a G>,
) -> TitlePlan<'a, T, C, G> {
    match (state, mode, context, generator) {
        (TitleEvidence::Retained(Some(title)), _, _, _) => TitlePlan::Publish(title),
        (_, TitleMode::FallbackOnly, _, _) => TitlePlan::Fallback { settle: true },
        (TitleEvidence::Unknown | TitleEvidence::Retained(None), _, _, _) => TitlePlan::Refuse,
        (TitleEvidence::Legacy, _, Some(c), Some(g)) => TitlePlan::Legacy(c, g),
        (TitleEvidence::Ready, _, Some(c), Some(g)) => TitlePlan::Custody(c, g),
        _ => TitlePlan::Fallback { settle: false },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleAttempt<T, B> {
    Received(Option<T>),
    Failed { budget: Option<B>, permanent: bool },
    TimedOut,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum TitleRetry<T, B> {
    Publish(T),
    Budget(B),
    Settle,
    Readback,
}

// Rule — Publish a usable title, preserve a budget refusal, and settle a permanent or exhausted failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_retry_rule(attempt, attempts, result)))]
pub fn title_retry<T, B>(attempt: TitleAttempt<T, B>, attempts: u32) -> TitleRetry<T, B> {
    match attempt {
        TitleAttempt::Received(Some(title)) => TitleRetry::Publish(title),
        TitleAttempt::Failed {
            budget: Some(error),
            ..
        } => TitleRetry::Budget(error),
        TitleAttempt::Failed {
            permanent: true, ..
        } => TitleRetry::Settle,
        _ if attempts >= 3 => TitleRetry::Settle,
        _ => TitleRetry::Readback,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum TitlePrepared<T, B> {
    Ready(T),
    Budget(B),
    Unavailable,
}

// Rule — Only a successful preparation carries the original capability into the intent write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_preparation_rule(prepared, result)))]
pub fn title_preparation<T, B>(prepared: Result<T, Option<B>>) -> TitlePrepared<T, B> {
    match prepared {
        Ok(capability) => TitlePrepared::Ready(capability),
        Err(Some(error)) => TitlePrepared::Budget(error),
        Err(None) => TitlePrepared::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TitleOrigin {
    User,
    Generated,
    Fallback,
}

// Rule — A transient failure is superseded only by a stored user or generated title.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_replaced_rule(source, result)))]
pub fn title_replaced(source: Option<TitleOrigin>) -> bool {
    matches!(source, Some(TitleOrigin::User | TitleOrigin::Generated))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TitleStage {
    Begin,
    Validate,
    Accept,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum TitleStep {
    Stop,
    Validate,
    Dispatch,
    Publish,
}

// Rule — The originating capability may dispatch only after validation. Publication follows accepted persistence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_step_rule(stage, acknowledged, result)))]
pub fn title_step(stage: TitleStage, acknowledged: bool) -> TitleStep {
    if !acknowledged {
        return TitleStep::Stop;
    }
    match stage {
        TitleStage::Begin => TitleStep::Validate,
        TitleStage::Validate => TitleStep::Dispatch,
        TitleStage::Accept => TitleStep::Publish,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TitlePublication {
    Generated,
    Fallback,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTitleOutcome {
    Generated,
    Fallback,
    Skipped,
}

// Rule — Only a confirmed write reports the selected title source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_completion_rule(source, completed, result)))]
pub fn title_completion(source: TitlePublication, completed: bool) -> AgentTitleOutcome {
    match (source, completed) {
        (_, false) => AgentTitleOutcome::Skipped,
        (TitlePublication::Generated, true) => AgentTitleOutcome::Generated,
        (TitlePublication::Fallback, true) => AgentTitleOutcome::Fallback,
    }
}
