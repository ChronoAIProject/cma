//! Validate the current and retained guidance before admitting managed context.

use cma_sandbox_domain::agent_operation_delivery::AgentOperationDelivery;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

use crate::settings_replay::rules::{replay_runtime, replay_settings, RuntimeBinding, SettingFields};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Preserve optional retained text exactly, including the difference between empty and absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_text_equal_rule(expected, observed, result)))]
pub fn refresh_text_equal(expected: Option<&str>, observed: Option<&str>) -> bool {
    match (expected, observed) {
        (Some(expected), Some(observed)) => expected == observed,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RefreshReplayRecord<'a> {
    pub sequence: u64,
    pub generation: u64,
    pub turn: u64,
    pub delivery: AgentOperationDelivery,
    pub fenced_at: &'a str,
    pub confirmed_at: Option<&'a str>,
    pub observed_at: Option<&'a str>,
    pub failed_at: Option<&'a str>,
    pub failure: Option<(&'a str, &'a str, &'a str)>,
}

// Rule — A replay record retains every delivery field of the captured operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_replay_record_rule(expected, observed, result)))]
pub fn refresh_replay_record(expected: RefreshReplayRecord<'_>, observed: RefreshReplayRecord<'_>) -> bool {
    use AgentOperationDelivery::*;

    expected.sequence == observed.sequence
        && expected.generation == observed.generation
        && expected.turn == observed.turn
        && expected.fenced_at == observed.fenced_at
        && refresh_text_equal(expected.confirmed_at, observed.confirmed_at)
        && refresh_text_equal(expected.observed_at, observed.observed_at)
        && refresh_text_equal(expected.failed_at, observed.failed_at)
        && match (expected.failure, observed.failure) {
            (Some((code, detail, at)), Some((current_code, current_detail, current_at))) => {
                code == current_code && detail == current_detail && at == current_at
            }
            (None, None) => true,
            _ => false,
        }
        && match expected.delivery {
            DispatchFenced => matches!(observed.delivery, DispatchFenced),
            WriteConfirmed => matches!(observed.delivery, WriteConfirmed),
            ExecutionObserved => matches!(observed.delivery, ExecutionObserved),
            PreWriteFailed => matches!(observed.delivery, PreWriteFailed),
            RecoveryRequired => matches!(observed.delivery, RecoveryRequired),
            RuntimeLost => matches!(observed.delivery, RuntimeLost),
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RefreshReplayIntent<'a> {
    pub origin: Option<&'a str>,
    pub revision: u64,
    pub receipt: &'a str,
    pub guidance: &'a str,
    pub prior_guidance: &'a [String],
    pub settings: SettingFields<'a>,
    pub working_directory: Option<&'a str>,
}

// Rule — A replay intent preserves the complete captured request and the order of all retained guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_replay_intent_rule(expected, observed, result)))]
pub fn refresh_replay_intent(expected: RefreshReplayIntent<'_>, observed: RefreshReplayIntent<'_>) -> bool {
    if !refresh_text_equal(expected.origin, observed.origin)
        || expected.revision != observed.revision
        || expected.receipt != observed.receipt
        || expected.guidance != observed.guidance
        || !replay_settings(Some(expected.settings), Some(observed.settings))
        || !refresh_text_equal(expected.working_directory, observed.working_directory)
        || expected.prior_guidance.len() != observed.prior_guidance.len()
    {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            refresh_intent_fields_match(expected, observed),
            index <= expected.prior_guidance.len(),
            expected.prior_guidance.len() == observed.prior_guidance.len(),
            forall|i: int| 0 <= i < index ==>
                (#[trigger] expected.prior_guidance@[i])@ == observed.prior_guidance@[i]@,
        decreases expected.prior_guidance.len() - index,
    ))]
    while index < expected.prior_guidance.len() {
        if expected.prior_guidance[index].as_str() != observed.prior_guidance[index].as_str() {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(expected.prior_guidance@[index as int]@ != observed.prior_guidance@[index as int]@);
                assert(!refresh_prior_matches(expected.prior_guidance, observed.prior_guidance));
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A managed write needs the original owner on an active parent with no checkpoint capture.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_writer_parent_rule(owner, parent_owner, status, checkpoint, result)))]
pub fn refresh_writer_parent<C>(
    owner: &str,
    parent_owner: &str,
    status: SandboxStatus,
    checkpoint: Option<&C>,
) -> bool {
    owner == parent_owner && matches!(status, SandboxStatus::Active) && checkpoint.is_none()
}

// Rule — Admit the original refresh write only while that sequence is dispatch-fenced.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_writer_operation_rule(sequence, operation, result)))]
pub fn refresh_writer_operation(
    sequence: u64,
    operation: Option<(u64, AgentOperationDelivery, bool)>,
) -> bool {
    matches!(
        operation,
        Some((observed, AgentOperationDelivery::DispatchFenced, true)) if observed == sequence
    )
}

// Rule — Maintenance uses the original parent guard only when the parent permits immediate dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_parent_rule(parent, queued, result)))]
pub fn refresh_parent<P>(parent: P, queued: bool) -> Option<P> {
    if queued {
        None
    } else {
        Some(parent)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshAdmission<E> {
    Conflict,
    Refused(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshCommit<E> {
    Dispatch,
    Retry,
    Return(E),
}

// Rule — A committed refresh dispatches. Only conflict retries, and other failures return the original error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_commit_rule(admission, result)))]
pub fn refresh_commit<E>(admission: Result<(), RefreshAdmission<E>>) -> RefreshCommit<E> {
    match admission {
        Ok(()) => RefreshCommit::Dispatch,
        Err(RefreshAdmission::Conflict) => RefreshCommit::Retry,
        Err(RefreshAdmission::Refused(error)) => RefreshCommit::Return(error),
    }
}

// Rule — When present, the original pinned guidance takes precedence over the requested value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_guidance_rule(pinned, requested, result)))]
pub fn refresh_guidance<'a>(pinned: Option<&'a str>, requested: &'a str) -> &'a str {
    match pinned {
        Some(pinned) => pinned,
        None => requested,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshSource<'a> {
    Context,
    Transport(&'a str),
}

// Rule — Only a supplied service origin selects a transport receipt, and that origin is retained exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_source_rule(origin, result)))]
pub fn refresh_source(origin: Option<&str>) -> RefreshSource<'_> {
    match origin {
        Some(origin) => RefreshSource::Transport(origin),
        None => RefreshSource::Context,
    }
}

// Rule — A received readiness receipt keeps its exact value and the origin of the request that produced it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_receipt_rule(source, receipt, result)))]
pub fn refresh_receipt<R>(source: RefreshSource<'_>, receipt: Option<R>) -> Option<(R, Option<&str>)> {
    let origin = match source {
        RefreshSource::Context => None,
        RefreshSource::Transport(origin) => Some(origin),
    };
    match receipt {
        Some(receipt) => Some((receipt, origin)),
        None => None,
    }
}

// Rule — A managed refresh can start only for a revision newer than the settled revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_pending_rule(settled, requested, result)))]
pub fn refresh_pending(settled: u64, requested: u64) -> bool {
    settled < requested
}

// Rule — Observe the cooldown only for an exact refresh revision with a known pre-write failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_failure_rule(requested, previous, delivery, result)))]
pub fn refresh_failure(
    requested: u64,
    previous: Option<u64>,
    delivery: AgentOperationDelivery,
) -> bool {
    previous == Some(requested) && matches!(delivery, AgentOperationDelivery::PreWriteFailed)
}

// Rule — Check the current and retained guidance for a nonempty, NUL-free value within 16 KiB. Admission also needs a nonzero revision and at most eight prior entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_rule(revision, text, prior, result)))]
pub fn guidance(revision: Option<u64>, text: &[u8], prior: &[String]) -> bool {
    if revision == Some(0) || prior.len() > 8 {
        return false;
    }
    let mut entry = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            entry <= prior.len() + 1,
            prior.len() <= 8,
            revision != Some(0u64),
            forall|i: int| 0 <= i < entry ==> valid_guidance_bytes(#[trigger] guidance_entry(text, prior, i)),
        decreases prior.len() + 1 - entry,
    ))]
    while entry <= prior.len() {
        let bytes = if entry == 0 { text } else { prior[entry - 1].as_str().as_bytes() };
        if bytes.is_empty() || bytes.len() > 16 * 1024 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!valid_guidance_bytes(guidance_entry(text, prior, entry as int)));
            }
            return false;
        }
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                index <= bytes.len(),
                entry <= prior.len(),
                0 < bytes.len() <= 16 * 1024,
                bytes@ == guidance_entry(text, prior, entry as int),
                forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 0,
            decreases bytes.len() - index,
        ))]
        while index < bytes.len() {
            if bytes[index] == 0 {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert((guidance_entry(text, prior, entry as int))[index as int] == 0);
                    assert(!valid_guidance_bytes(guidance_entry(text, prior, entry as int)));
                    assert(!(forall|i: int| 0 <= i <= prior@.len() ==> valid_guidance_bytes(#[trigger] guidance_entry(text, prior, i))));
                }
                return false;
            }
            index += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(valid_guidance_bytes(guidance_entry(text, prior, entry as int)));
        }
        entry += 1;
    }
    true
}

// Rule — A parseable failure suppresses a retry through the first 29 elapsed seconds, including times before the failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_cooldown_rule(times, result)))]
pub fn refresh_cooldown(times: Option<(u64, u64)>) -> bool {
    match times {
        Some((failed, now)) => now.saturating_sub(failed) < 30,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RefreshReplayActivity {
    pub owner_current: bool,
    pub status: AgentStatus,
    pub stop_requested: bool,
    pub work_settled: bool,
    pub active_turn: Option<u64>,
}

// Rule — Only the current owner of a settled Ready Agent can replay the exact retained refresh.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_replay_authorized_rule(activity, expected, observed, result)))]
pub fn refresh_replay_authorized(
    activity: RefreshReplayActivity,
    expected: Option<(RefreshReplayRecord<'_>, RefreshReplayIntent<'_>)>,
    observed: Option<(RefreshReplayRecord<'_>, RefreshReplayIntent<'_>)>,
) -> bool {
    if !activity.owner_current
        || !matches!(activity.status, AgentStatus::Ready)
        || activity.stop_requested
        || !activity.work_settled
        || activity.active_turn.is_some()
    {
        return false;
    }
    match (expected, observed) {
        (Some((record, intent)), Some((observed_record, observed_intent))) => {
            refresh_replay_record(record, observed_record)
                && refresh_replay_intent(intent, observed_intent)
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RefreshRequest<'a, S> {
    pub origin: Option<&'a str>,
    pub receipt: &'a str,
    pub revision: u64,
    pub guidance: &'a str,
    pub prior_guidance: &'a [String],
    pub settings: &'a S,
    pub working_directory: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetainedRefresh<'a, S> {
    Other,
    Context {
        origin: Option<&'a str>,
        revision: u64,
        receipt: &'a str,
        guidance: &'a str,
        prior_guidance: &'a [String],
        settings: &'a S,
        working_directory: Option<&'a str>,
    },
}

// Rule — Only a retained refresh produces a request, borrowing its exact context fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_refresh_projection_rule(observed, result)))]
pub fn project_retained_refresh<S>(observed: RetainedRefresh<'_, S>) -> Option<RefreshRequest<'_, S>> {
    match observed {
        RetainedRefresh::Other => None,
        RetainedRefresh::Context {
            origin,
            revision,
            receipt,
            guidance,
            prior_guidance,
            settings,
            working_directory,
        } => Some(RefreshRequest {
            origin,
            revision,
            receipt,
            guidance,
            prior_guidance,
            settings,
            working_directory,
        }),
    }
}

// Rule — A writer request uses the exact retained refresh and the supplied operation sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_write_request_rule(request, operation_sequence, result)))]
pub fn refresh_write_request<S>(
    request: Option<RefreshRequest<'_, S>>,
    operation_sequence: u64,
) -> Option<(RefreshRequest<'_, S>, u64)> {
    match request {
        Some(request) => Some((request, operation_sequence)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RefreshReplayReply<E> {
    Confirmed,
    IdentityChanged,
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefreshReplayDisposition {
    Confirm,
    Retire,
}

// Rule — Only a pre-write identity conflict selects retirement. Other failures keep the original error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_replay_reply_rule(reply, result)))]
pub fn refresh_replay_reply<E>(reply: RefreshReplayReply<E>) -> Result<RefreshReplayDisposition, E> {
    match reply {
        RefreshReplayReply::Confirmed => Ok(RefreshReplayDisposition::Confirm),
        RefreshReplayReply::IdentityChanged => Ok(RefreshReplayDisposition::Retire),
        RefreshReplayReply::Failed(error) => Err(error),
    }
}

// Rule — Settlement uses a managed revision only from the original operation sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_replay_revision_rule(sequence, observed, result)))]
pub fn refresh_replay_revision(sequence: u64, observed: Option<(u64, Option<u64>)>) -> Option<u64> {
    match observed {
        Some((retained, revision)) if retained == sequence => revision,
        _ => None,
    }
}

// Rule — Only an idle Agent with a newer requested revision may continue the managed refresh.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_preflight_rule(settled, requested, idle, result)))]
pub fn refresh_preflight(settled: u64, requested: u64, idle: bool) -> bool {
    refresh_pending(settled, requested) && idle
}

// Rule — Accept the settings phase only when the original validation succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_settings_ready_rule(observed, result)))]
pub fn refresh_settings_ready<S, E>(observed: Result<S, E>) -> bool {
    observed.is_ok()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RefreshGuardActivity {
    Replay {
        current: bool,
    },
    Dispatch {
        idle: bool,
        sequence: u64,
        operation: Option<(u64, AgentOperationDelivery, bool)>,
    },
}

// Rule — Both writers need the exact runtime and an eligible parent. Replay
// requires current retained authority; fresh dispatch needs the idle original fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_guard_rule(
    activity, expected, observed, owner, parent_owner, parent_status, checkpoint, result,
)))]
pub fn refresh_guard<C>(
    activity: RefreshGuardActivity,
    expected: RuntimeBinding<'_>,
    observed: Option<RuntimeBinding<'_>>,
    owner: &str,
    parent_owner: &str,
    parent_status: SandboxStatus,
    checkpoint: Option<&C>,
) -> bool {
    let current = match activity {
        RefreshGuardActivity::Replay { current } => current,
        RefreshGuardActivity::Dispatch { idle, sequence, operation } =>
            idle && refresh_writer_operation(sequence, operation),
    };
    let Some(observed) = observed else {
        return false;
    };
    current
        && replay_runtime(expected, observed)
        && refresh_writer_parent(owner, parent_owner, parent_status, checkpoint)
}
