use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn title_transcript_rule<T>(observed: Option<T>, result: Result<T, ()>) -> bool {
    match result {
        Ok(transcript) => observed == Some(transcript),
        Err(()) => observed is None,
    }
}

pub open spec fn title_holder_rule(holder: &str, result: bool) -> bool {
    result == (holder.spec_bytes().len() <= 256
        && exists|i: int| 0 <= i < holder@.len() && !(#[trigger] holder@[i]).is_whitespace())
}

pub open spec fn title_plan_rule<'a, T, C, G>(
    mode: TitleMode,
    state: TitleEvidence<'a, T>,
    context: Option<&'a C>,
    generator: Option<&'a G>,
    result: TitlePlan<'a, T, C, G>,
) -> bool {
    let accepted = match state { TitleEvidence::Retained(value) => value is Some, _ => false };
    let unknown = state is Unknown || state == TitleEvidence::Retained(None);
    let ready = mode is Generate && (state is Legacy || state is Ready);
    let missing = context is None || generator is None;
    match result {
        TitlePlan::Publish(title) => accepted && state == TitleEvidence::Retained(Some(title)),
        TitlePlan::Refuse => mode is Generate && unknown,
        TitlePlan::Fallback { settle } => !accepted &&
            (settle && mode is FallbackOnly || !settle && ready && missing),
        TitlePlan::Legacy(c, g) => ready && state is Legacy && context == Some(c) && generator == Some(g),
        TitlePlan::Custody(c, g) => ready && state is Ready && context == Some(c) && generator == Some(g),
    }
}

pub open spec fn title_retry_rule<T, B>(
    attempt: TitleAttempt<T, B>, attempts: u32, result: TitleRetry<T, B>,
) -> bool {
    let published = match attempt { TitleAttempt::Received(value) => value is Some, _ => false };
    let denied = match attempt { TitleAttempt::Failed { budget, .. } => budget is Some, _ => false };
    let terminal = match attempt { TitleAttempt::Failed { permanent, .. } => permanent, _ => false };
    match result {
        TitleRetry::Publish(title) => attempt == TitleAttempt::Received(Some(title)),
        TitleRetry::Budget(error) => match attempt { TitleAttempt::Failed { budget, .. } => budget == Some(error), _ => false },
        TitleRetry::Settle => !published && !denied && (terminal || attempts >= 3),
        TitleRetry::Readback => !published && !denied && !terminal && attempts < 3,
    }
}

pub open spec fn title_preparation_rule<T, B>(prepared: Result<T, Option<B>>, result: TitlePrepared<T, B>) -> bool {
    match result {
        TitlePrepared::Ready(capability) => prepared == Ok(capability),
        TitlePrepared::Budget(error) => prepared == Err(Some(error)),
        TitlePrepared::Unavailable => prepared == Err(None),
    }
}

pub open spec fn title_replaced_rule(source: Option<TitleOrigin>, result: bool) -> bool {
    result == (source is Some && !(source->Some_0 is Fallback))
}

pub open spec fn title_step_rule(stage: TitleStage, acknowledged: bool, result: TitleStep) -> bool {
    match result {
        TitleStep::Stop => !acknowledged,
        TitleStep::Validate => acknowledged && stage is Begin,
        TitleStep::Dispatch => acknowledged && stage is Validate,
        TitleStep::Publish => acknowledged && stage is Accept,
    }
}

pub open spec fn title_completion_rule(source: TitlePublication, completed: bool, result: AgentTitleOutcome) -> bool {
    match result {
        AgentTitleOutcome::Skipped => !completed,
        AgentTitleOutcome::Generated => completed && source is Generated,
        AgentTitleOutcome::Fallback => completed && source is Fallback,
    }
}

}
