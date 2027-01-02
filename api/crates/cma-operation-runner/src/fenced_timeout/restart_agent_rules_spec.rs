verus! {

pub open spec fn restart_timer_result(
    deadline_ms: i64, now_ms: i64, open_timeout_ns: u128, result: RestartTimer,
) -> bool {
    let budget = deadline_ms as int - now_ms as int - 4_000;
    let available = if budget > i64::MAX as int { i64::MAX as int } else { budget };
    &&& (result is Rollback <==> available <= 0)
    &&& (result is OpenTimeout <==> available > 0 && (open_timeout_ns as int) < available * 1_000_000)
    &&& (result matches RestartTimer::Cutoff { remaining_ms } ==> remaining_ms as int == available)
}

pub open spec fn restart_observation_result<T, E>(
    observation: RestartObservation<T, E>, action: RestartAction<T, E>,
) -> bool {
    &&& (action is Rollback <==> observation is CutoffTimer)
    &&& (action is StaleFence <==> observation is StaleFence)
    &&& (action is Superseded <==> observation is AccessRevoked)
    &&& (observation matches RestartObservation::Attached(reply) ==> action == RestartAction::Continue(reply))
    &&& (observation is OpenTimer ==> action == RestartAction::SampleClock(RestartPending::OpenTimer))
    &&& (observation matches RestartObservation::Custody(loss) ==> action == RestartAction::SampleClock(RestartPending::Custody(loss)))
    &&& (observation matches RestartObservation::Failed(error) ==> action == RestartAction::SampleClock(RestartPending::Failed(error)))
}

pub open spec fn restart_recovery_result<E, C>(
    pending: &RestartPending<E>, cutoff_ms: i64, sample: Result<i64, C>, result: Result<RestartRecovery, C>,
) -> bool {
    let withdrawn = *pending == RestartPending::Custody(CustodyLoss::Withdrawn);
    &&& (sample matches Err(error) ==> result == Err(error))
    &&& (sample matches Ok(now) ==> {
        &&& (result == Ok(RestartRecovery::Rollback) <==> now >= cutoff_ms)
        &&& (result == Ok(RestartRecovery::StaleFence) <==> now < cutoff_ms && withdrawn)
        &&& (result == Ok(RestartRecovery::Retry) <==> now < cutoff_ms && !withdrawn)
    })
}

pub open spec fn restart_generation_result(recorded: Option<u64>, result: Option<u64>) -> bool {
    &&& (result is None <==> recorded is None || recorded == Some(u64::MAX))
    &&& (result matches Some(generation) ==> (recorded matches Some(old) && generation as int == old as int + 1))
}

pub open spec fn restart_publication_result<E>(
    write: RestartReady<E>, action: RestartPublication<E>,
) -> bool {
    &&& (action is Activate <==> write is Applied)
    &&& (action is ReleaseStale <==> write is StaleFence)
    &&& (action is ReleaseAndSample <==> write is Superseded)
    &&& (write matches RestartReady::Failed(error) ==> action == RestartPublication::ReleaseFailed(error))
}

pub open spec fn restart_followup_result<E>(
    activation: Result<(), E>, action: RestartFollowup,
) -> bool {
    &&& (action is RecordChoices <==> activation is Ok)
    &&& (action is RecoverAttachment <==> activation is Err)
}

pub open spec fn restart_skew_result(cutoff_ms: i64, server_ms: i64, wait: Option<u64>) -> bool {
    let gap = cutoff_ms as int - server_ms as int;
    &&& (wait is Some <==> 1 <= gap <= 2_000)
    &&& (wait matches Some(ms) ==> ms as int == gap + 1)
}

pub open spec fn restart_attachment_rule<L, E>(
    generation: Option<u64>, capability: Option<bool>, custody: Option<Result<L, E>>,
    step: RestartAttachmentStep<L, E>,
) -> bool {
    let admitted = generation is Some && (capability matches Some(answer) && answer);
    &&& (step is GenerationConflict <==> generation is None)
    &&& (step is CheckCapability <==> generation is Some && capability is None)
    &&& (step is ReserveRollback <==> generation is Some && (capability matches Some(answer) && !answer))
    &&& (step is ReadCustody <==> admitted && custody is None)
    &&& (admitted && (custody matches Some(Err(_))) ==> step is RefuseCustody)
    &&& (step matches RestartAttachmentStep::RefuseCustody(error) ==> admitted && custody == Some(Err(error)))
    &&& (step matches RestartAttachmentStep::Stage { generation: next, lease } ==>
        generation == Some(next) && (capability matches Some(answer) && answer) && custody == Some(Ok(lease)))
}

pub open spec fn restart_entry_rule<E>(
    rolling_back: bool, deadline: i64, now: Option<Result<i64, E>>, step: RestartEntry<E>,
) -> bool {
    let cutover = now matches Some(Ok(time)) && time as int + 4_000 >= deadline as int;
    &&& (step is ResumeRollback <==> rolling_back)
    &&& (step is SampleClock <==> !rolling_back && now is None)
    &&& (step is ReserveRollback <==> !rolling_back && cutover)
    &&& (step is Execute <==> !rolling_back && (now matches Some(Ok(_))) && !cutover)
    &&& (step matches RestartEntry::InvalidClock(error) ==> !rolling_back && now == Some(Err(error)))
}

}
