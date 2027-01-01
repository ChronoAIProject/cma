verus! {

use crate::settings_replay::rules::{replay_runtime_rule, replay_settings_rule};

pub open spec fn refresh_text_key(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(value) => Some(value@), None => None }
}

pub open spec fn refresh_text_equal_rule(expected: Option<&str>, observed: Option<&str>, result: bool) -> bool {
    result <==> refresh_text_key(expected) == refresh_text_key(observed)
}

pub open spec fn refresh_failure_key(failure: Option<(&str, &str, &str)>) -> Option<(Seq<char>, Seq<char>, Seq<char>)> {
    match failure { Some((code, detail, at)) => Some((code@, detail@, at@)), None => None }
}

pub open spec fn refresh_replay_record_rule(expected: RefreshReplayRecord<'_>, observed: RefreshReplayRecord<'_>, result: bool) -> bool {
    result <==> (expected.sequence, expected.generation, expected.turn, expected.delivery)
        == (observed.sequence, observed.generation, observed.turn, observed.delivery)
        && expected.fenced_at@ == observed.fenced_at@
        && refresh_text_key(expected.confirmed_at) == refresh_text_key(observed.confirmed_at)
        && refresh_text_key(expected.observed_at) == refresh_text_key(observed.observed_at)
        && refresh_text_key(expected.failed_at) == refresh_text_key(observed.failed_at)
        && refresh_failure_key(expected.failure) == refresh_failure_key(observed.failure)
}

pub open spec fn refresh_intent_fields_match(expected: RefreshReplayIntent<'_>, observed: RefreshReplayIntent<'_>) -> bool {
    refresh_text_key(expected.origin) == refresh_text_key(observed.origin)
        && expected.revision == observed.revision
        && expected.receipt@ == observed.receipt@
        && expected.guidance@ == observed.guidance@
        && replay_settings_rule(Some(expected.settings), Some(observed.settings), true)
        && refresh_text_key(expected.working_directory) == refresh_text_key(observed.working_directory)
}

pub open spec fn refresh_prior_matches(expected: &[String], observed: &[String]) -> bool {
    expected@.len() == observed@.len()
        && forall|i: int| 0 <= i < expected@.len() ==>
            (#[trigger] expected@[i])@ == observed@[i]@
}

pub open spec fn refresh_replay_intent_rule(expected: RefreshReplayIntent<'_>, observed: RefreshReplayIntent<'_>, result: bool) -> bool {
    result <==> refresh_intent_fields_match(expected, observed)
        && refresh_prior_matches(expected.prior_guidance, observed.prior_guidance)
}

pub open spec fn refresh_writer_parent_rule<C>(owner: &str, parent_owner: &str, status: SandboxStatus, checkpoint: Option<&C>, result: bool) -> bool {
    result <==> owner@ == parent_owner@ && status is Active && checkpoint is None
}

pub open spec fn refresh_writer_operation_rule(sequence: u64, operation: Option<(u64, AgentOperationDelivery, bool)>, result: bool) -> bool {
    result <==> operation == Some((sequence, AgentOperationDelivery::DispatchFenced, true))
}

pub open spec fn refresh_parent_rule<P>(parent: P, queued: bool, result: Option<P>) -> bool {
    match result {
        Some(guard) => !queued && guard == parent,
        None => queued,
    }
}

pub open spec fn refresh_commit_rule<E>(admission: Result<(), RefreshAdmission<E>>, result: RefreshCommit<E>) -> bool {
    match result {
        RefreshCommit::Dispatch => admission is Ok,
        RefreshCommit::Retry => admission == Err(RefreshAdmission::Conflict),
        RefreshCommit::Return(error) => admission == Err(RefreshAdmission::Refused(error)),
    }
}

pub open spec fn refresh_guidance_rule(pinned: Option<&str>, requested: &str, result: &str) -> bool {
    (pinned is Some ==> pinned == Some(result)) && (pinned is None ==> result == requested)
}

pub open spec fn refresh_source_rule(origin: Option<&str>, result: RefreshSource<'_>) -> bool {
    match result {
        RefreshSource::Context => origin is None,
        RefreshSource::Transport(value) => origin == Some(value),
    }
}

pub open spec fn refresh_receipt_rule<R>(source: RefreshSource<'_>, receipt: Option<R>, result: Option<(R, Option<&str>)>) -> bool {
    match result {
        Some((value, origin)) => receipt == Some(value) && refresh_source_rule(origin, source),
        None => receipt is None,
    }
}

pub open spec fn refresh_pending_rule(settled: u64, requested: u64, result: bool) -> bool {
    result <==> requested > settled
}

pub open spec fn refresh_failure_rule(requested: u64, previous: Option<u64>, delivery: AgentOperationDelivery, result: bool) -> bool {
    result <==> previous is Some && previous->Some_0 == requested && delivery is PreWriteFailed
}

pub open spec fn valid_guidance_bytes(bytes: Seq<u8>) -> bool {
    0 < bytes.len() <= 16 * 1024 && forall|i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] != 0
}

pub open spec fn guidance_entry(text: &[u8], prior: &[String], entry: int) -> Seq<u8> {
    if entry == 0 { text@ } else { vstd::utf8::encode_utf8(prior@[entry - 1]@) }
}

pub open spec fn guidance_rule(revision: Option<u64>, text: &[u8], prior: &[String], result: bool) -> bool {
    result <==> revision != Some(0u64) && prior@.len() <= 8
        && forall|i: int| 0 <= i <= prior@.len() ==> valid_guidance_bytes(#[trigger] guidance_entry(text, prior, i))
}

pub open spec fn refresh_cooldown_rule(times: Option<(u64, u64)>, result: bool) -> bool {
    result <==> times is Some && ((times->Some_0).1 as int) < (times->Some_0).0 as int + 30
}


pub open spec fn refresh_replay_authorized_rule(
    activity: RefreshReplayActivity,
    expected: Option<(RefreshReplayRecord<'_>, RefreshReplayIntent<'_>)>,
    observed: Option<(RefreshReplayRecord<'_>, RefreshReplayIntent<'_>)>,
    result: bool,
) -> bool {
    let same_refresh = match (expected, observed) {
        (Some((record, intent)), Some((observed_record, observed_intent))) =>
            refresh_replay_record_rule(record, observed_record, true)
                && refresh_replay_intent_rule(intent, observed_intent, true),
        _ => false,
    };
    result <==> same_refresh && activity.owner_current && activity.status is Ready
        && !activity.stop_requested && activity.work_settled && activity.active_turn is None
}


pub open spec fn retained_refresh_projection_rule<S>(
    observed: RetainedRefresh<'_, S>,
    result: Option<RefreshRequest<'_, S>>,
) -> bool {
    match result {
        None => observed is Other,
        Some(request) => match observed {
            RetainedRefresh::Other => false,
            RetainedRefresh::Context { origin, revision, receipt, guidance, prior_guidance, settings, working_directory } => {
                &&& request.origin == origin
                &&& (request.revision, request.receipt@) == (revision, receipt@)
                &&& (request.guidance@, request.prior_guidance@) == (guidance@, prior_guidance@)
                &&& request.settings == settings
                &&& request.working_directory == working_directory
            },
        },
    }
}

pub open spec fn refresh_write_request_rule<S>(
    request: Option<RefreshRequest<'_, S>>,
    operation_sequence: u64,
    result: Option<(RefreshRequest<'_, S>, u64)>,
) -> bool {
    match result {
        None => request is None,
        Some((retained, sequence)) => request == Some(retained) && sequence == operation_sequence,
    }
}


pub open spec fn refresh_replay_reply_rule<E>(
    reply: RefreshReplayReply<E>,
    result: Result<RefreshReplayDisposition, E>,
) -> bool {
    match result {
        Ok(RefreshReplayDisposition::Confirm) => reply is Confirmed,
        Ok(RefreshReplayDisposition::Retire) => reply is IdentityChanged,
        Err(error) => reply == RefreshReplayReply::Failed(error),
    }
}


pub open spec fn refresh_replay_revision_rule(
    sequence: u64, observed: Option<(u64, Option<u64>)>, result: Option<u64>,
) -> bool {
    match result {
        Some(revision) => observed == Some((sequence, Some(revision))),
        None => !(exists|revision: u64| observed == Some((sequence, Some(revision)))),
    }
}


pub open spec fn refresh_preflight_rule(settled: u64, requested: u64, idle: bool, result: bool) -> bool {
    result <==> idle && requested > settled
}

pub open spec fn refresh_settings_ready_rule<S, E>(observed: Result<S, E>, result: bool) -> bool {
    result <==> observed is Ok
}

pub open spec fn refresh_guard_rule<C>(
    activity: RefreshGuardActivity,
    expected: RuntimeBinding<'_>,
    observed: Option<RuntimeBinding<'_>>,
    owner: &str,
    parent_owner: &str,
    parent_status: SandboxStatus,
    checkpoint: Option<&C>,
    result: bool,
) -> bool {
    result <==> (
        match activity {
            RefreshGuardActivity::Replay { current } => current,
            RefreshGuardActivity::Dispatch { idle, sequence, operation } =>
                idle && operation == Some((sequence, AgentOperationDelivery::DispatchFenced, true)),
        }
    ) && (
        match observed {
            Some(observed) => replay_runtime_rule(expected, observed, true),
            None => false,
        }
    ) && owner@ == parent_owner@ && parent_status is Active && checkpoint is None
}

}
