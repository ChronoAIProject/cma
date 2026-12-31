//! Decisions over supplied Launch observations. Effects remain with the application service.

use cma_sandbox_domain::first_message_shape::{
    valid_first_message_format, valid_first_message_shape, FirstMessageDelivery, FirstMessageFormat,
    FirstMessageRecordView,
};

use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus};
use cma_types::Capability;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

// Ordering and scan lemmas expanded from rules_spec.rs in the proof build.
#[allow(unused_macros)]
macro_rules! nyxid_lemmas {
    () => {
        verus! {
pub proof fn nyxid_slug_replacement(service: &str, rows: Seq<NyxidServiceRowView>, i: int, previous: int)
    requires i < rows.len(), nyxid_best_slug(service,rows,i,previous),
        rows[i].slug@ == service@, nyxid_row_precedes(rows[i],rows[previous]),
    ensures nyxid_best_slug(service,rows,i+1,i),
{
    assert forall|j:int| 0 <= j < i+1 && (#[trigger] rows[j]).slug@ == service@ implies
        !nyxid_row_precedes(rows[j], rows[i]) && (j < i ==> nyxid_row_precedes(rows[i], rows[j])) by {
        if j < i {
            assert(!nyxid_row_precedes(rows[j], rows[previous]));
            if nyxid_row_rank(rows[i]) == nyxid_row_rank(rows[j]) {
                if nyxid_row_rank(rows[i]) == nyxid_row_rank(rows[previous]) {
                    nyxid_lex_order(rows[i].id.spec_bytes(),rows[previous].id.spec_bytes(),rows[j].id.spec_bytes());
                }
            }
            assert(nyxid_row_precedes(rows[i],rows[j]));
        }
        nyxid_lex_order(rows[i].id.spec_bytes(),rows[j].id.spec_bytes(),rows[j].id.spec_bytes());
    }
}

pub proof fn nyxid_first_difference(a: Seq<u8>, b: Seq<u8>, start: nat) -> (pos: nat)
    requires start <= a.len(), start <= b.len(), nyxid_prefix_equal(a,b,start as int),
    ensures start <= pos <= a.len(), pos <= b.len(),
        nyxid_prefix_equal(a,b,pos as int),
        pos == a.len() || pos == b.len() || a[pos as int] != b[pos as int],
    decreases a.len() - start,
{
    if start == a.len() || start == b.len() || a[start as int] != b[start as int] {
        start
    } else {
        assert(nyxid_prefix_equal(a,b,start as int + 1));
        nyxid_first_difference(a,b,start+1)
    }
}

pub proof fn nyxid_lex_at(a: Seq<u8>, b: Seq<u8>, pos: int)
    requires 0 <= pos <= a.len(), pos <= b.len(), nyxid_prefix_equal(a,b,pos),
        pos == a.len() || pos == b.len() || a[pos] != b[pos],
    ensures discovery_lex_less(a,b) == (pos < b.len() && (pos == a.len() || a[pos] < b[pos])),
{
    if discovery_lex_less(a,b) {
        if a.len() < b.len() && nyxid_prefix_equal(a,b,a.len() as int) {
            if pos < a.len() { assert(a[pos] == b[pos]); }
            assert(pos == a.len());
        } else {
            let j = choose|i:int| 0 <= i < a.len() && i < b.len()
                && a[i] < b[i] && (forall|k:int| 0 <= k < i ==> #[trigger] a[k] == b[k]);
            if j < pos { assert(a[j] == b[j]); }
            if pos < j { assert(a[pos] == b[pos]); }
            assert(j == pos);
        }
    } else if pos < b.len() && (pos == a.len() || a[pos] < b[pos]) {
        if pos == a.len() {
            assert(forall|j:int| 0 <= j < a.len() ==> #[trigger] a[j] == b[j]);
        } else {
            assert(exists|i:int| 0 <= i < a.len() && i < b.len() && a[i] < b[i]
                && (forall|j:int| 0 <= j < i ==> #[trigger] a[j] == b[j]));
        }
        assert(discovery_lex_less(a,b));
    }
}

pub proof fn nyxid_lex_order(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
    ensures !discovery_lex_less(a,a),
        discovery_lex_less(a,b) ==> !discovery_lex_less(b,a),
        discovery_lex_less(a,b) && !discovery_lex_less(c,b) ==> discovery_lex_less(a,c)
{
    assert(nyxid_prefix_equal(a,a,a.len() as int));
    nyxid_lex_at(a,a,a.len() as int);
    let p = nyxid_first_difference(a,b,0) as int;
    nyxid_lex_at(a,b,p);
    assert forall|j:int| 0 <= j < p implies #[trigger] b[j] == a[j] by {
        assert(a[j] == b[j]);
    }
    nyxid_lex_at(b,a,p);
    if discovery_lex_less(a,b) && !discovery_lex_less(c,b) {
        let q = nyxid_first_difference(b,c,0) as int;
        assert forall|j:int| 0 <= j < q implies #[trigger] c[j] == b[j] by {
            assert(b[j] == c[j]);
        }
        nyxid_lex_at(c,b,q);
        assert(p < b.len());
        if q < b.len() {
            assert(q < c.len() && b[q] < c[q]);
        }
        let k = if p < q { p } else { q };
        assert forall|j:int| 0 <= j < k implies #[trigger] a[j] == c[j] by {
            assert(a[j] == b[j]);
            assert(b[j] == c[j]);
        }
        assert(nyxid_prefix_equal(a,c,k));
        if p < q {
            assert(k < c.len());
            assert(b[k] == c[k]);
            assert(k == a.len() || a[k] < c[k]);
        } else if q < p {
            assert(k < b.len() && k < a.len() && k < c.len());
            assert(a[k] == b[k] && b[k] < c[k]);
        } else {
            assert(k == p && k == q && k < b.len() && k < c.len());
            assert(k == a.len() || a[k] < b[k] && b[k] < c[k]);
        }
        assert(0 <= k <= a.len() && k < c.len());
        assert(k == a.len() || a[k] < c[k]);
        nyxid_lex_at(a,c,k);
    }
}

pub proof fn nyxid_match_indices_extend(service: &str, rows: Seq<(&str,&str)>, end:int,
    exact: bool, before: Seq<usize>, after: Seq<usize>)
    requires 0 <= end < rows.len(),
        nyxid_match_indices(service,rows,end,exact,before),
        after =~= (if nyxid_match_key(rows[end],exact) == service@ {
            before.push(end as usize)
        } else { before }),
        end <= usize::MAX,
    ensures nyxid_match_indices(service,rows,end+1,exact,after),
{
    let matching = nyxid_match_key(rows[end],exact) == service@;
    assert forall|j:int| 0 <= j < after.len() implies {
        let position = #[trigger] after[j] as int;
        0 <= position < end+1 && nyxid_match_key(rows[position],exact) == service@
    } by {
        if j < before.len() {
            assert(after[j] == before[j]);
        } else {
            assert(matching && j == before.len());
            assert(after[j] == end as usize);
        }
    }
    assert forall|left:int,right:int| 0 <= left < right < after.len() implies
        #[trigger] after[left] < #[trigger] after[right] by {
        assert(after[left] == before[left]);
        if right < before.len() {
            assert(after[right] == before[right]);
        } else {
            assert(matching && right == before.len());
            assert(after[right] == end as usize);
        }
    }
    assert forall|j:int| 0 <= j < end+1 && nyxid_match_key(#[trigger] rows[j],exact) == service@
        implies exists|k:int| 0 <= k < after.len() && #[trigger] after[k] as int == j by {
        if j < end {
            let k = choose|k:int| 0 <= k < before.len() && #[trigger] before[k] as int == j;
            assert(after[k] == before[k]);
        } else {
            assert(j == end && matching);
            assert(after[before.len() as int] == j as usize);
        }
    }
}
        }
    };
}

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatPolicy {
    ResumeExisting,
    AlwaysNew,
    Ask,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatRequest {
    Unspecified,
    Resume,
    New,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatDecision {
    Reuse,
    RequireChoice,
    ResolveNew,
    Refuse,
}

/// Explicit repeat choices belong only to the publisher's Ask policy.
// Rule — Decide whether the repeat input is applicable before reading candidates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures choice_allowed_result(policy, request, result)))]
pub fn choice_allowed(policy: RepeatPolicy, request: RepeatRequest) -> bool {
    matches!(policy, RepeatPolicy::Ask) || matches!(request, RepeatRequest::Unspecified)
}

/// Choose the repeat outcome after checking the observed Agent and its parent.
// Rule — Resolve a supplied repeat request according to the policy and availability of an eligible Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repeat_result(policy, request, available, result)))]
pub fn repeat_decision(
    policy: RepeatPolicy,
    request: RepeatRequest,
    available: bool,
) -> RepeatDecision {
    use RepeatDecision::*;
    match (policy, request, available) {
        (RepeatPolicy::ResumeExisting, RepeatRequest::Unspecified, true)
        | (RepeatPolicy::Ask, RepeatRequest::Resume, true) => Reuse,
        (RepeatPolicy::Ask, RepeatRequest::Unspecified, true) => RequireChoice,
        (RepeatPolicy::Ask, RepeatRequest::New, _)
        | (RepeatPolicy::ResumeExisting, RepeatRequest::Unspecified, false)
        | (RepeatPolicy::Ask, RepeatRequest::Unspecified, false)
        | (RepeatPolicy::AlwaysNew, RepeatRequest::Unspecified, _) => ResolveNew,
        _ => Refuse,
    }
}

/// An explicit start at the landing page suffices when publisher review is optional.
// Rule — Record Landing consent exactly on explicit start without publisher-required review.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures landing_result(explicit_start, publisher_review, result)))]
pub fn record_landing_consent(explicit_start: bool, publisher_review: bool) -> bool {
    explicit_start && !publisher_review
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartConsent {
    RequireReview,
    UseRecorded,
    RefuseMissingPublisherReview,
    RefuseReplacement,
}

/// A previously recorded landing confirmation may be reused but never replaced.
// Rule — Refuse a recorded confirmation for required publisher review before refusing replacement acknowledgements.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures start_consent_result(recorded, publisher_review, acknowledgements, result)))]
pub fn start_consent(
    recorded: bool,
    publisher_review: bool,
    acknowledgements: bool,
) -> StartConsent {
    if !recorded {
        StartConsent::RequireReview
    } else if publisher_review {
        StartConsent::RefuseMissingPublisherReview
    } else if acknowledgements {
        StartConsent::RefuseReplacement
    } else {
        StartConsent::UseRecorded
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureDisposition {
    DeferReady,
    DeferApplied,
    Retry,
    Fail,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerLaunchState {
    Draft,
    Resolving,
    SandboxPending,
    WorkspacePending,
    AgentPending,
    MessagePending,
    Ready,
    Completed,
    FailedRetryable,
    FailedTerminal,
    Cancelled,
}

/// Ready Launches and applied effects retain durable authority while being observed.
// Rule — Defer all failures after readiness, defer retryable applied effects, retry other transient failures, and fail remaining terminal errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_result(state, retryable, effect, result)))]
pub fn failure_disposition(
    state: WorkerLaunchState,
    retryable: bool,
    effect: Option<WorkerEffectState>,
) -> FailureDisposition {
    if matches!(state, WorkerLaunchState::Ready) {
        FailureDisposition::DeferReady
    } else if retryable && matches!(effect, Some(WorkerEffectState::Applied)) {
        FailureDisposition::DeferApplied
    } else if retryable {
        FailureDisposition::Retry
    } else {
        FailureDisposition::Fail
    }
}

/// Exponential retry delay in whole seconds, capped by the caller's durable retry limit.
// Rule — Clamp the exponent at 30, multiply the base delay by two to that exponent, and cap the mathematical product.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_delay_result(base, attempts, cap, result)))]
pub fn retry_delay_seconds(base: u64, attempts: u32, cap: u64) -> u64 {
    let exponent = attempts.min(30);
    let multiplier = 1u64 << exponent;
    base.saturating_mul(multiplier).min(cap)
}

/// Provider requirements must correspond one-for-one, in frozen profile order.
// Rule — Accept exactly the same ordered service identities, including the empty sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requirement_identity_result(expected, actual, result)))]
pub fn matching_requirement_ids(expected: &[&str], actual: &[&str]) -> bool {
    if expected.len() != actual.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            expected.len() == actual.len(),
            i <= expected.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] expected@[j]@ == actual@[j]@,
        decreases expected.len() - i,
    ))]
    while i < expected.len() {
        if expected[i] != actual[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentResolution<T> {
    Pending,
    Reused(T),
    Created,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveAgentAction<T> {
    Create,
    ReadReused(T),
    Refuse,
}

// Rule — Recover an existing CreateAgent effect before considering the resolution; refuse a foreign effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resolve_agent_result(effect, resolution, result)))]
pub fn resolve_agent_action<T>(
    effect: Option<WorkerEffectKind>,
    resolution: AgentResolution<T>,
) -> ResolveAgentAction<T> {
    match effect {
        Some(WorkerEffectKind::CreateAgent) => ResolveAgentAction::Create,
        Some(_) => ResolveAgentAction::Refuse,
        None => match resolution {
            AgentResolution::Pending => ResolveAgentAction::Create,
            AgentResolution::Reused(id) => ResolveAgentAction::ReadReused(id),
            AgentResolution::Created => ResolveAgentAction::Refuse,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentWaitAction {
    Defer,
    RecordReady,
    FailTerminal,
}

// Rule — An Agent can be polled only after assignment and with no retained effect to finish first.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures worker_agent_wait_target_result(effect_present, assigned, target)))]
pub fn worker_agent_wait_target<T>(effect_present: bool, assigned: Option<T>) -> Option<T> {
    if effect_present {
        None
    } else {
        assigned
    }
}

// Rule — A stopped or deleted Agent can record readiness only if it previously became ready.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_agent_wait_result(status, ready_at, result)))]
pub fn worker_agent_wait_action(status: AgentStatus, ready_at: Option<&str>) -> AgentWaitAction {
    use AgentStatus::*;
    match status {
        Starting | Paused | Stopping | Restarting | Deleting => AgentWaitAction::Defer,
        Ready | Working | WaitingApproval => AgentWaitAction::RecordReady,
        Stopped | Deleted => {
            if ready_at.is_some() {
                AgentWaitAction::RecordReady
            } else {
                AgentWaitAction::FailTerminal
            }
        }
        Failed => AgentWaitAction::FailTerminal,
    }
}

// Rule — An admitted Agent is newly created only if it carries this Launch's exact trigger origin.
#[cfg_attr(verus_keep_ghost, verus_spec(reused => ensures worker_agent_effect_reused_result(origin_launch, launch, reused)))]
pub fn worker_agent_effect_reused(origin_launch: Option<&str>, launch: &str) -> bool {
    match origin_launch {
        Some(origin_launch) => origin_launch != launch,
        None => true,
    }
}

// Rule — A reused Agent can retain its existing conversation only while the Launch has no bound input or command.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_agent_existing_conversation_result(reused, input_bound, command_recorded, allowed)))]
pub fn worker_agent_existing_conversation(
    reused: bool,
    input_bound: bool,
    command_recorded: bool,
) -> bool {
    reused && !input_bound && !command_recorded
}

// Rule — A message may be recognized as earlier work only while it is queued and has no delivery evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_agent_previous_message_result(state, delivered, allowed)))]
pub fn worker_agent_previous_message(state: FirstMessageDelivery, delivered: bool) -> bool {
    matches!(state, FirstMessageDelivery::Queued) && !delivered
}

// Rule — A known Launch origin can identify previous work only for a different Launch.
#[cfg_attr(verus_keep_ghost, verus_spec(previous => ensures worker_agent_previous_origin_result(origin_launch, launch, previous)))]
pub fn worker_agent_previous_origin(origin_launch: Option<&str>, launch: &str) -> bool {
    match origin_launch {
        Some(origin_launch) => origin_launch != launch,
        None => false,
    }
}

// Rule — Active Agent states that have already become ready require a retained readiness stamp.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures worker_agent_readiness_evidence_result(status, ready_at, valid)))]
pub fn worker_agent_readiness_evidence(status: AgentStatus, ready_at: Option<&str>) -> bool {
    match status {
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval | AgentStatus::Paused => {
            ready_at.is_some()
        }
        _ => true,
    }
}

// Rule — The legacy no-send failure path applies only to a queued Launch with a failed, never-attempted record.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures worker_legacy_pre_dispatch_failure_result(protocol_present, launch, record, attempt, refused)))]
pub fn worker_legacy_pre_dispatch_failure(
    protocol_present: bool,
    launch: FirstMessageDelivery,
    record: FirstMessageDelivery,
    attempt: u32,
) -> bool {
    !protocol_present
        && matches!(launch, FirstMessageDelivery::Queued)
        && matches!(record, FirstMessageDelivery::Failed)
        && attempt == 0
}

// Rule — A missing Agent takes the caller's missing-record refusal, while a failed read keeps its exact failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_agent_readback_result(readback, missing, result)))]
pub fn worker_agent_readback<T, E>(readback: Result<Option<T>, E>, missing: E) -> Result<T, E> {
    match readback {
        Ok(Some(agent)) => Ok(agent),
        Ok(None) => Err(missing),
        Err(failure) => Err(failure),
    }
}

// Rule — Ready monitoring completes only after the admitted Agent is stopped or deleted.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures worker_agent_completion_result(status, complete)))]
pub fn worker_agent_completion(status: AgentStatus) -> bool {
    matches!(status, AgentStatus::Stopped | AgentStatus::Deleted)
}

// Rule — An existing conversation may proceed without a valid delivery record.
// A completed message on that path also discards any retained record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_ready_message_result(existing, delivery, observed, result)))]
pub fn worker_ready_message<T, E>(
    existing: bool,
    delivery: FirstMessageDelivery,
    observed: Result<Option<T>, E>,
) -> Result<Option<T>, E> {
    if existing && (matches!(delivery, FirstMessageDelivery::Completed) || observed.is_err()) {
        Ok(None)
    } else {
        observed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentCreationRoute {
    RecoverRetained,
    Ordinary,
}

// Rule — An erased publisher permits only retained Agent recovery before effect handling.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures worker_agent_creation_route_result(publisher_deleted, route)))]
pub fn worker_agent_creation_route(publisher_deleted: bool) -> AgentCreationRoute {
    if publisher_deleted {
        AgentCreationRoute::RecoverRetained
    } else {
        AgentCreationRoute::Ordinary
    }
}

// Rule — Agent creation requires a pending Agent and returns the original resolved Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures worker_agent_creation_target_result(assigned, workspace, target)))]
pub fn worker_agent_creation_target<T>(assigned: bool, workspace: Option<T>) -> Option<T> {
    if assigned {
        None
    } else {
        workspace
    }
}

// Rule — Keep the exact nonempty message and enable provider reuse only for ResumeExisting.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_agent_creation_inputs_result(policy, message, result)))]
pub fn worker_agent_creation_inputs(policy: RepeatPolicy, message: &str) -> (Option<&str>, bool) {
    let first_message = if message.is_empty() {
        None
    } else {
        Some(message)
    };
    (first_message, matches!(policy, RepeatPolicy::ResumeExisting))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentProfileContentView<'a> {
    pub pin: LaunchProfilePin<'a>,
    pub isolated_agent: bool,
    pub model: Option<&'a str>,
    pub thinking_effort: usize,
    pub permission_level: usize,
    pub skills: Vec<(usize, &'a str, Option<&'a str>)>,
    pub system_prompt: &'a str,
}

// Rule — A retained Agent must match the frozen profile's settings, prompt and ordered skills.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worker_agent_profile_result(expected, actual, matches)))]
pub fn worker_agent_profile_matches(
    expected: &AgentProfileContentView<'_>,
    actual: &AgentProfileContentView<'_>,
) -> bool {
    if expected.pin.id != actual.pin.id
        || expected.pin.revision != actual.pin.revision
        || expected.pin.digest != actual.pin.digest
        || expected.isolated_agent != actual.isolated_agent
        || expected.model != actual.model
        || expected.thinking_effort != actual.thinking_effort
        || expected.permission_level != actual.permission_level
        || expected.system_prompt != actual.system_prompt
        || expected.skills.len() != actual.skills.len()
    {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= expected.skills.len(), expected.skills.len() == actual.skills.len(),
            forall|j: int| 0 <= j < i ==> worker_profile_skill_equal(#[trigger] expected.skills@[j], actual.skills@[j]),
        decreases expected.skills.len() - i,
    ))]
    while i < expected.skills.len() {
        let (source, id, version) = expected.skills[i];
        let (actual_source, actual_id, actual_version) = actual.skills[i];
        if source != actual_source || id != actual_id || version != actual_version {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentFinishState {
    MessagePending,
    Ready,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentFinishAction<T> {
    FinishMessage,
    Observe(T),
    Defer,
    Refuse,
}

// Rule — Finish pending message work without reading the Agent. Ready work reads the existing
// Agent ID or defers if no ID was retained. Any other state refuses the finish step.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_agent_finish_action_result(state, agent, action)))]
pub fn worker_agent_finish_action<T>(
    state: AgentFinishState,
    agent: Option<T>,
) -> AgentFinishAction<T> {
    match state {
        AgentFinishState::MessagePending => AgentFinishAction::FinishMessage,
        AgentFinishState::Ready => match agent {
            Some(id) => AgentFinishAction::Observe(id),
            None => AgentFinishAction::Defer,
        },
        AgentFinishState::Other => AgentFinishAction::Refuse,
    }
}

// Rule — Existing-conversation readiness applies only when that path is allowed
// and no first-message observation is being recorded.
#[cfg_attr(verus_keep_ghost, verus_spec(use_existing => ensures worker_record_existing_ready_result(existing, record, use_existing)))]
pub fn worker_record_existing_ready<T>(existing: bool, record: &Option<T>) -> bool {
    existing && record.is_none()
}

// Rule — Observe a message only when the worker recovered an actual retained record.
// Absence and a failed observation both take the first-message refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures worker_message_observation_result(observed, record)))]
pub fn worker_message_observation<T, E>(observed: Result<Option<T>, E>) -> Option<T> {
    match observed {
        Ok(record) => record,
        Err(_) => None,
    }
}

// Rule — A legacy delivery refusal is trusted only if its binding passed both validation checks.
// The returned flag and refusal represent that same observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_legacy_message_refusal_result(binding, verified, invalid, result)))]
pub fn worker_legacy_message_refusal<E, R>(
    binding: Option<Result<(), E>>,
    verified: R,
    invalid: R,
) -> (bool, R) {
    match binding {
        Some(Ok(())) => (true, verified),
        _ => (false, invalid),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunchPolicy {
    pub enabled: bool,
    pub orchestration_paused: bool,
    pub visitor_launches_per_day: u32,
}

// Rule — Preserve the live enablement, pause, and visitor limit in their corresponding fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures policy_projection_result(enabled, paused, visitor_limit, result)))]
pub fn project_launch_policy(enabled: bool, paused: bool, visitor_limit: u32) -> LaunchPolicy {
    LaunchPolicy {
        enabled,
        orchestration_paused: paused,
        visitor_launches_per_day: visitor_limit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchBlock {
    None,
    Paused,
    Connection,
    Reviving,
    Recovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryAction {
    Continue,
    BlockPaused,
    ResumePaused,
    RefreshConnection,
    ReadReviving,
    RefuseRecovery,
}

// Rule — A live pause takes precedence over a previously recorded block; recovery work does not wake automatically.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures boundary_result(paused, blocked, result)))]
pub fn boundary_action(paused: bool, blocked: LaunchBlock) -> BoundaryAction {
    if paused {
        return BoundaryAction::BlockPaused;
    }
    match blocked {
        LaunchBlock::None => BoundaryAction::Continue,
        LaunchBlock::Paused => BoundaryAction::ResumePaused,
        LaunchBlock::Connection => BoundaryAction::RefreshConnection,
        LaunchBlock::Reviving => BoundaryAction::ReadReviving,
        LaunchBlock::Recovery => BoundaryAction::RefuseRecovery,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRequirements {
    Continue,
    RefreshMissing,
    RefuseCorruptReview,
    RefreshTrustMismatch,
}

// Rule — Missing connections refresh first; inconsistent stored review refuses before submitted trust is compared.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures start_requirements_result(missing, stored_review_matches, submitted_digest_matches, result)))]
pub fn start_requirements(
    missing: bool,
    stored_review_matches: bool,
    submitted_digest_matches: bool,
) -> StartRequirements {
    if missing {
        StartRequirements::RefreshMissing
    } else if !stored_review_matches {
        StartRequirements::RefuseCorruptReview
    } else if !submitted_digest_matches {
        StartRequirements::RefreshTrustMismatch
    } else {
        StartRequirements::Continue
    }
}

// Rule — Only a Launch or Sandbox creation capability permits a Launch request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_authority_result(launch, create_sandbox, result)))]
pub fn launch_authorized(launch: bool, create_sandbox: bool) -> bool {
    launch || create_sandbox
}

// Rule — A visitor's current admission count must be below the configured limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visitor_allowance_result(used, limit, result)))]
pub fn visitor_allowance_exhausted(used: u32, limit: u32) -> bool {
    used >= limit
}

// Rule — Every frozen profile digest, including every nested Workspace, must match its record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_digests_result(sandbox, nested, workspace, agent, result)))]
pub fn valid_frozen_profile_digests(
    sandbox: bool,
    nested: bool,
    workspace: bool,
    agent: bool,
) -> bool {
    sandbox && nested && workspace && agent
}

// Rule — A service connection needs a nonblank bounded service and intent, and a Launch ID with a nonempty suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures connection_request_result(service_nonblank, service_len, intent_nonblank, intent_len, launch_prefixed, launch_len, result)))]
pub fn valid_connection_request(
    service_nonblank: bool,
    service_len: usize,
    intent_nonblank: bool,
    intent_len: usize,
    launch_prefixed: bool,
    launch_len: usize,
) -> bool {
    service_nonblank
        && service_len <= 128
        && intent_nonblank
        && intent_len <= 256
        && launch_prefixed
        && launch_len > 4
}

// Rule — A parsed referrer origin has a supported scheme and host, no credentials or suffix, and at most 512 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_result(length, web_scheme, host, credentials, query, fragment, root_path, result)))]
pub fn valid_origin_observation(
    length: usize,
    web_scheme: bool,
    host: bool,
    credentials: bool,
    query: bool,
    fragment: bool,
    root_path: bool,
) -> bool {
    length <= 512 && web_scheme && host && !credentials && !query && !fragment && root_path
}

// Rule — A supplied trust digest consists of exactly 64 ASCII hexadecimal bytes (either case).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_result(bytes, result)))]
pub fn valid_trust_digest(bytes: &[u8]) -> bool {
    if bytes.len() != 64 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() == 64, i <= bytes.len(),
            forall|j: int| 0 <= j < i ==> hex_byte(#[trigger] bytes@[j]),
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !byte.is_ascii_hexdigit() {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — An acknowledgement must be nonblank and at most 128 bytes; at most 32 may be supplied with a valid or absent trust digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures start_request_result(digest_valid, acknowledgement_count, acknowledgements_valid, result)))]
pub fn valid_start_observation(
    digest_valid: bool,
    acknowledgement_count: usize,
    acknowledgements_valid: bool,
) -> bool {
    digest_valid && acknowledgement_count <= 32 && acknowledgements_valid
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchResourceError {
    pub code: &'static str,
    pub safe_detail: &'static str,
    pub retryable: bool,
}

impl std::fmt::Display for LaunchResourceError {
    // formal: no decision — Format the supplied code and safe detail with the resource error separator.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.code, self.safe_detail)
    }
}

impl std::error::Error for LaunchResourceError {}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl LaunchResourceError {
    // Rule — Preserve the supplied refusal code and safe detail and mark the dependency failure retryable.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retryable_error_result(code, safe_detail, result)))]
    pub const fn retryable(code: &'static str, safe_detail: &'static str) -> Self {
        Self {
            code,
            safe_detail,
            retryable: true,
        }
    }

    // Rule — Preserve the supplied refusal code and safe detail and mark the dependency failure terminal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_error_result(code, safe_detail, result)))]
    pub const fn terminal(code: &'static str, safe_detail: &'static str) -> Self {
        Self {
            code,
            safe_detail,
            retryable: false,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunchCounts {
    pub launches: u64,
    pub ready: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountOverflow {
    Launches,
    ReadyAgents,
}

// Rule — Add both placement counters exactly and refuse Launch overflow before ready-Agent overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures counter_addition_result(total, row, result)))]
pub fn add_launch_counts(
    total: LaunchCounts,
    row: LaunchCounts,
) -> Result<LaunchCounts, CountOverflow> {
    if row.launches > u64::MAX - total.launches {
        return Err(CountOverflow::Launches);
    }
    if row.ready > u64::MAX - total.ready {
        return Err(CountOverflow::ReadyAgents);
    }
    Ok(LaunchCounts {
        launches: total.launches + row.launches,
        ready: total.ready + row.ready,
    })
}

// Rule — Only new Workspace and Agent effects that have not applied must consult an active checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_observation_result(creates_child, applied, result)))]
pub fn needs_checkpoint_observation(creates_child: bool, applied: bool) -> bool {
    creates_child && !applied
}

// Rule — Rediscover a pending Workspace when reuse is selected or a newly created Sandbox contains the frozen Workspace profile.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_discovery_result(pending, reuse_workspace, created_sandbox, contains_profile, result)))]
pub fn should_discover_workspace(
    pending: bool,
    reuse_workspace: bool,
    created_sandbox: bool,
    contains_profile: bool,
) -> bool {
    pending && (reuse_workspace || (created_sandbox && contains_profile))
}

// Rule — Recheck publisher erasure only after a terminal refusal to create a Sandbox, Workspace, or Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_recheck_result(code, retryable, result)))]
pub fn should_recheck_publisher(code: &str, retryable: bool) -> bool {
    !retryable
        && (code == "sandbox_launch_rejected"
            || code == "workspace_launch_rejected"
            || code == "agent_launch_rejected")
}

// Rule — Accept a resource identifier only with the required prefix and a bounded, nonempty, control-character-free suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resource_id_result(prefixed, length, prefix_length, has_controls, result)))]
pub fn valid_resource_observation(
    prefixed: bool,
    length: usize,
    prefix_length: usize,
    has_controls: bool,
) -> bool {
    prefixed && length > prefix_length && length <= 256 && !has_controls
}

// Rule — Accept a retained origin identifier only if it is nonblank, at most 128 bytes, and contains no control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures origin_id_result(nonblank, length, has_controls, result)))]
pub fn valid_origin_id_observation(nonblank: bool, length: usize, has_controls: bool) -> bool {
    nonblank && length <= 128 && !has_controls
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionChoice {
    Missing,
    First,
    Second,
    RefuseDifferent,
}

// Rule — The two canonical admission keys may identify at most one Agent; the last observed record for the same Agent wins.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_choice_result(first, second, result)))]
pub fn admission_candidate_choice(first: Option<&str>, second: Option<&str>) -> AdmissionChoice {
    match (first, second) {
        (None, None) => AdmissionChoice::Missing,
        (Some(_), None) => AdmissionChoice::First,
        (None, Some(_)) => AdmissionChoice::Second,
        (Some(first), Some(second)) => {
            if first == second {
                AdmissionChoice::Second
            } else {
                AdmissionChoice::RefuseDifferent
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryPage {
    Accept,
    RefuseBound,
    RefuseOrder,
    RefuseCursor,
}

// Rule — Refuse an oversized page before ordering, and ordering before a cursor that fails to name the last row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_page_result(count, bound, strictly_ordered, next_present, next_matches_tail, result)))]
pub fn discovery_page(
    count: usize,
    bound: usize,
    strictly_ordered: bool,
    next_present: bool,
    next_matches_tail: bool,
) -> DiscoveryPage {
    if count > bound {
        DiscoveryPage::RefuseBound
    } else if !strictly_ordered {
        DiscoveryPage::RefuseOrder
    } else if next_present && !next_matches_tail {
        DiscoveryPage::RefuseCursor
    } else {
        DiscoveryPage::Accept
    }
}

// Rule — Select the newest parsed creation time, breaking equal times by increasing resource ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_rank_result(current_time, candidate_time, candidate_id_greater, result)))]
pub fn replace_discovery_candidate(
    current_time: Option<u64>,
    candidate_time: u64,
    candidate_id_greater: bool,
) -> bool {
    match current_time {
        None => true,
        Some(current) => {
            candidate_time > current || (candidate_time == current && candidate_id_greater)
        }
    }
}

// Rule — A durable Agent admission receipt must match all key identities and contain exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_receipt_result(id_matches, owner_matches, key_matches, fingerprint, result)))]
pub fn valid_admission_receipt(
    id_matches: bool,
    owner_matches: bool,
    key_matches: bool,
    fingerprint: &[u8],
) -> bool {
    if !id_matches || !owner_matches || !key_matches || fingerprint.len() != 64 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant id_matches, owner_matches, key_matches, fingerprint.len() == 64, i <= fingerprint.len(),
            forall|j: int| 0 <= j < i ==> lower_hex(#[trigger] fingerprint@[j]),
        decreases fingerprint.len() - i,
    ))]
    while i < fingerprint.len() {
        let byte = fingerprint[i];
        if !(byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — A committed Agent must match the Launch owner and parents, and must match either the receipt identity or the direct admission origin and key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_lineage_result(owner_matches, sandbox_matches, workspace_matches, receipt_matches, origin_matches, creation_key_matches, result)))]
pub fn valid_admission_lineage(
    owner_matches: bool,
    sandbox_matches: bool,
    workspace_matches: bool,
    receipt_matches: Option<bool>,
    origin_matches: bool,
    creation_key_matches: bool,
) -> bool {
    if !owner_matches || !sandbox_matches || !workspace_matches {
        return false;
    }
    match receipt_matches {
        Some(matches) => matches,
        None => origin_matches && creation_key_matches,
    }
}

// Rule — A locally expired pending handoff must not consult the provider at or after its expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_expiry_result(now, expires, result)))]
pub fn locally_expired_handoff(now: u64, expires: u64) -> bool {
    expires <= now
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoffUpdate {
    Keep,
    Save { revision: u64 },
    Overflow,
}

// Rule — Preserve any settled handoff and any pending provider observation; persist a terminal observation only with the next representable revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_update_result(current_pending, observed_pending, current_revision, result)))]
pub fn handoff_update(
    current_pending: bool,
    observed_pending: bool,
    current_revision: u64,
) -> HandoffUpdate {
    if !current_pending || observed_pending {
        HandoffUpdate::Keep
    } else if current_revision == u64::MAX {
        HandoffUpdate::Overflow
    } else {
        HandoffUpdate::Save {
            revision: current_revision + 1,
        }
    }
}

// Rule — A repeated handoff intent may return the retained handoff only for its exact service identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_replay_result(stored, requested, result)))]
pub fn same_handoff_service(stored: &str, requested: &str) -> bool {
    stored == requested
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverFailureKind {
    DependencyUnavailable,
    ResourceCorrupt,
    SandboxNotReady,
    MissingFrozenProfile,
    ConnectionRefused,
    CredentialSetupRequired,
    GlobalSandboxCapacity,
    SandboxChanged,
    SandboxLimit,
    SandboxRejected,
    WorkspaceLimit,
    WorkspaceRejected,
    AgentLimit,
    AgentRejected,
}

// Rule — Preserve the exact client-safe refusal code and detail of a resource failure and retry only transient dependency, readiness, capacity and state-change failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures driver_failure_result(kind, result)))]
pub fn driver_failure(kind: DriverFailureKind) -> LaunchResourceError {
    match kind {
        DriverFailureKind::DependencyUnavailable => LaunchResourceError::retryable(
            "launch_dependency_unavailable",
            "A launch dependency is temporarily unavailable",
        ),
        DriverFailureKind::ResourceCorrupt => LaunchResourceError::terminal(
            "launch_resource_invalid",
            "Stored launch resource data is not usable",
        ),
        DriverFailureKind::SandboxNotReady => LaunchResourceError::retryable(
            "launch_sandbox_not_ready",
            "The Sandbox is not ready for launch creation",
        ),
        DriverFailureKind::MissingFrozenProfile => LaunchResourceError::terminal(
            "frozen_profile_missing",
            "A profile revision required by this launch is unavailable",
        ),
        DriverFailureKind::ConnectionRefused => LaunchResourceError::terminal(
            "service_connection_refused",
            "Service connection status could not be verified",
        ),
        DriverFailureKind::CredentialSetupRequired => LaunchResourceError::terminal(
            "sandbox_credential_setup_required",
            "Sign in to CMA with this same account before starting a new Launch",
        ),
        DriverFailureKind::GlobalSandboxCapacity => LaunchResourceError::retryable(
            "sandbox_capacity_unavailable",
            "Sandbox capacity is temporarily unavailable; the original Launch will retry",
        ),
        DriverFailureKind::SandboxChanged => LaunchResourceError::retryable(
            "sandbox_state_changed",
            "Sandbox state changed while launch work was running",
        ),
        DriverFailureKind::SandboxLimit => LaunchResourceError::terminal(
            "sandbox_limit_reached",
            "Sandbox capacity is unavailable for this launch",
        ),
        DriverFailureKind::SandboxRejected => LaunchResourceError::terminal(
            "sandbox_launch_rejected",
            "Sandbox creation or recovery was rejected",
        ),
        DriverFailureKind::WorkspaceLimit => LaunchResourceError::terminal(
            "workspace_limit_reached",
            "Workspace capacity is unavailable for this launch",
        ),
        DriverFailureKind::WorkspaceRejected => LaunchResourceError::terminal(
            "workspace_launch_rejected",
            "Workspace creation was rejected",
        ),
        DriverFailureKind::AgentLimit => LaunchResourceError::terminal(
            "agent_limit_reached",
            "Agent capacity is unavailable for this launch",
        ),
        DriverFailureKind::AgentRejected => {
            LaunchResourceError::terminal("agent_launch_rejected", "Agent creation was rejected")
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionFailure {
    Unavailable,
    Corrupt,
}

// Rule — A retained-resource lookup retries unavailable data and refuses corrupt data.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_resolution_failure_result(observed, result)))]
pub fn worker_resolution_failure(observed: ResolutionFailure) -> LaunchResourceError {
    match observed {
        ResolutionFailure::Unavailable => driver_failure(DriverFailureKind::DependencyUnavailable),
        ResolutionFailure::Corrupt => driver_failure(DriverFailureKind::ResourceCorrupt),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionLookupFailure {
    NotFound,
    Refused,
    Unavailable,
    Malformed,
}

// Rule — An unavailable connection retries, malformed data refuses as corrupt, and missing or denied connections both refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_connection_failure_result(observed, result)))]
pub fn worker_connection_failure(observed: ConnectionLookupFailure) -> LaunchResourceError {
    let kind = match observed {
        ConnectionLookupFailure::NotFound | ConnectionLookupFailure::Refused => {
            DriverFailureKind::ConnectionRefused
        }
        ConnectionLookupFailure::Unavailable => DriverFailureKind::DependencyUnavailable,
        ConnectionLookupFailure::Malformed => DriverFailureKind::ResourceCorrupt,
    };
    driver_failure(kind)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxDriverFailure {
    CredentialSetupRequired,
    GlobalCapacity,
    Unavailable,
    InvalidState,
    Limit,
    Other,
}

// Rule — Preserve each Sandbox service refusal and retry only unavailable, capacity or state-change failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_sandbox_failure_result(observed, result)))]
pub fn worker_sandbox_failure(observed: SandboxDriverFailure) -> LaunchResourceError {
    use SandboxDriverFailure::*;
    let kind = match observed {
        CredentialSetupRequired => DriverFailureKind::CredentialSetupRequired,
        GlobalCapacity => DriverFailureKind::GlobalSandboxCapacity,
        Unavailable => DriverFailureKind::DependencyUnavailable,
        InvalidState => DriverFailureKind::SandboxChanged,
        Limit => DriverFailureKind::SandboxLimit,
        Other => DriverFailureKind::SandboxRejected,
    };
    driver_failure(kind)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceDriverFailure {
    Unavailable,
    SandboxNotReady,
    Limit,
    Other,
}

// Rule — Keep the Workspace limit and rejection terminal, and retry unavailable or unready dependencies.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_workspace_failure_result(observed, result)))]
pub fn worker_workspace_failure(observed: WorkspaceDriverFailure) -> LaunchResourceError {
    use WorkspaceDriverFailure::*;
    let kind = match observed {
        Unavailable => DriverFailureKind::DependencyUnavailable,
        SandboxNotReady => DriverFailureKind::SandboxNotReady,
        Limit => DriverFailureKind::WorkspaceLimit,
        Other => DriverFailureKind::WorkspaceRejected,
    };
    driver_failure(kind)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentDriverFailure {
    Unavailable,
    WorkspaceNotReady,
    ControlConflict,
    SandboxNotReady,
    Limit,
    Other,
}

// Rule — Agent admission retries transient reads, unready parents and control conflicts, and preserves the terminal limit or rejection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_agent_service_failure_result(observed, result)))]
pub fn worker_agent_service_failure(observed: AgentDriverFailure) -> LaunchResourceError {
    use AgentDriverFailure::*;
    let kind = match observed {
        Unavailable | WorkspaceNotReady | ControlConflict => DriverFailureKind::DependencyUnavailable,
        SandboxNotReady => DriverFailureKind::SandboxNotReady,
        Limit => DriverFailureKind::AgentLimit,
        Other => DriverFailureKind::AgentRejected,
    };
    driver_failure(kind)
}

// Rule — A retained Launch command may be replayed only for its exact request fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_replay_result(stored, requested, result)))]
pub fn same_command_fingerprint(stored: &str, requested: &str) -> bool {
    stored == requested
}

// Rule — After an admission failure, prefer a concurrently committed replay, preserve the original failure if there is no replay, and propagate a replay lookup failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_recovery_result(original, replay, result)))]
pub fn reconcile_failed_admission<T, E>(original: E, replay: Result<Option<T>, E>) -> Result<T, E> {
    match replay {
        Ok(Some(replay)) => Ok(replay),
        Ok(None) => Err(original),
        Err(lookup) => Err(lookup),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparedAgentAction {
    RefuseLineage,
    Skip,
    ValidateConversation,
}

// Rule — Refuse a crossed Launch binding even if the Agent is ineligible; only live prepared Agents with a warm conversation proceed to validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_agent_result(lineage_matches, live, prepared_origin, warm_conversation, result)))]
pub fn prepared_agent_action(
    lineage_matches: bool,
    live: bool,
    prepared_origin: bool,
    warm_conversation: bool,
) -> PreparedAgentAction {
    if !lineage_matches {
        PreparedAgentAction::RefuseLineage
    } else if !live || !prepared_origin || !warm_conversation {
        PreparedAgentAction::Skip
    } else {
        PreparedAgentAction::ValidateConversation
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSourceAuthority {
    Forbidden,
    NotFound,
    Read,
}

// Rule — Refuse missing own-Sandbox capability before considering ownership, and disclose provenance only to the Agent owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_source_authority_result(allowed, caller, owner, result)))]
pub fn agent_source_authority(allowed: bool, caller: &str, owner: &str) -> AgentSourceAuthority {
    if !allowed {
        AgentSourceAuthority::Forbidden
    } else if caller != owner {
        AgentSourceAuthority::NotFound
    } else {
        AgentSourceAuthority::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SourceLaunchIdentity<'a> {
    pub launch_id: &'a str,
    pub owner: &'a str,
    pub trigger_id: &'a str,
}

// Rule — The Launch fetched for a Trigger-origin Agent must match its exact Launch, owner and Trigger identities, and any resolved Agent identity must also match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_source_binding_result(expected, actual, resolved_agent, agent, result)))]
pub fn agent_source_binding(
    expected: SourceLaunchIdentity<'_>,
    actual: SourceLaunchIdentity<'_>,
    resolved_agent: Option<&str>,
    agent: &str,
) -> bool {
    expected.launch_id == actual.launch_id
        && expected.owner == actual.owner
        && expected.trigger_id == actual.trigger_id
        && match resolved_agent {
            None => true,
            Some(id) => id == agent,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchHashDomain {
    CommandKey,
    RequestFingerprint,
}

// Rule — Hash the exact namespace, then a single zero byte, then the complete input bytes, preserving their order and contents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_hash_parts_result(domain, value, result)))]
pub fn launch_hash_parts(domain: LaunchHashDomain, value: &[u8]) -> [&[u8]; 3] {
    let prefix: &[u8] = match domain {
        LaunchHashDomain::CommandKey => b"cma.trigger-launch.command-key.v1",
        LaunchHashDomain::RequestFingerprint => b"cma.trigger-launch.request-fingerprint.v1",
    };
    let delimiter: &[u8] = &[0u8];
    [prefix, delimiter, value]
}

// Rule — The publisher capability admits a publication operation; absence returns the exact supplied refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_permission_result(allowed, forbidden, result)))]
pub fn publisher_permission<E>(allowed: bool, forbidden: E) -> Result<(), E> {
    if allowed {
        Ok(())
    } else {
        Err(forbidden)
    }
}

// Rule — Unavailable publisher standing and erasing publisher standing both prevent public access, with their distinct stable refusal messages.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_standing_result(standing, result)))]
pub fn publisher_standing<E>(standing: Result<bool, E>) -> Result<(), &'static str> {
    match standing {
        Ok(false) => Ok(()),
        Ok(true) => Err("publisher is unavailable"),
        Err(_) => Err("publisher standing is unavailable"),
    }
}

// Rule — A connection handoff may be created only for the exact requested service when at least one Launch requirement identifies it as needing connection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unmet_requirement_result(service, requirements, result)))]
pub fn has_unmet_requirement(service: &str, requirements: &[(&str, bool)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= requirements.len(),
            forall|i: int| 0 <= i < index ==> !((#[trigger] requirements@[i]).0@ == service@ && requirements@[i].1),
        decreases requirements.len() - index,
    ))]
    while index < requirements.len() {
        let (required, needs_connection) = requirements[index];
        if required == service && needs_connection {
            return true;
        }
        index += 1;
    }
    false
}

// Projection — Construct the stable terminal refusal for a retired publisher.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_retired_result(result)))]
pub fn publisher_retired_refusal() -> LaunchResourceError {
    LaunchResourceError::terminal(
        "trigger_retired",
        "The Trigger publisher is unavailable; choose another Trigger to start a new Launch",
    )
}

// Rule — An erased publisher refuses new Launch work with the stable terminal retirement code; a nonerased publisher preserves the original refusal when its revision exists; a retryable observation failure keeps its exact failure, while missing or invalid evidence is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_recheck_observation_result(original, erasure, result)))]
pub fn publisher_recheck_observation(
    original: Option<LaunchResourceError>,
    erasure: Result<bool, LaunchResourceError>,
) -> Result<LaunchResourceError, &'static str> {
    match erasure {
        Ok(true) => Ok(publisher_retired_refusal()),
        Ok(false) => original.ok_or("frozen Trigger revision is unexpectedly missing"),
        Err(error) if error.retryable => Ok(error),
        Err(_) => Err("publisher erasure evidence is not usable"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchResourceIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: Option<&'a str>,
    pub workspace: Option<&'a str>,
    pub agent: Option<&'a str>,
}

// Rule — An observed hierarchy must preserve the owner and every applicable resource identity, including whether that identity is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_resource_identity_result(expected, actual, result)))]
pub fn launch_resource_identity_matches(
    expected: LaunchResourceIdentity<'_>,
    actual: LaunchResourceIdentity<'_>,
) -> bool {
    expected.owner == actual.owner
        && expected.sandbox == actual.sandbox
        && expected.workspace == actual.workspace
        && expected.agent == actual.agent
}

// Rule — A retained source Launch must belong to the same Trigger and name this exact admitted hierarchy.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worker_source_launch_identity_result(trigger, source_trigger, source, observed, matches)))]
pub fn worker_source_launch_identity_matches(
    trigger: &str,
    source_trigger: &str,
    source: LaunchResourceIdentity<'_>,
    observed: LaunchResourceIdentity<'_>,
) -> bool {
    trigger == source_trigger && launch_resource_identity_matches(source, observed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExistingAgentOrigin<'a> {
    Trigger { trigger: &'a str, launch: &'a str },
    WorkspaceProfile { warm: bool },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExistingAgentOriginAction {
    Validate,
    ReadSource,
    Refuse,
    Skip,
}

// Rule — Check retained Trigger origin before admitting it, and read a stored source only for warm Workspace-profile reuse.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_existing_agent_origin_result(origin, launch_trigger, action)))]
pub fn worker_existing_agent_origin(
    origin: ExistingAgentOrigin<'_>,
    launch_trigger: &str,
) -> ExistingAgentOriginAction {
    match origin {
        ExistingAgentOrigin::Trigger { trigger, launch } => {
            if worker_agent_origin(Some((trigger, launch)), true, launch_trigger, "") {
                ExistingAgentOriginAction::Validate
            } else {
                ExistingAgentOriginAction::Refuse
            }
        }
        ExistingAgentOrigin::WorkspaceProfile { warm: true } => ExistingAgentOriginAction::ReadSource,
        _ => ExistingAgentOriginAction::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchProfilePin<'a> {
    pub id: &'a str,
    pub revision: u32,
    pub digest: &'a str,
}

// Rule — Reuse the already loaded Workspace revision only for the exact referenced ID and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(reuse => ensures worker_profile_reference_result(expected, loaded, reuse)))]
pub fn worker_profile_reference_matches(expected: (&str, u32), loaded: (&str, u32)) -> bool {
    expected.0 == loaded.0 && expected.1 == loaded.1
}

// Rule — A frozen profile has valid digest evidence only when the computed digest matches its record.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worker_profile_digest_result(recorded, computed, matches)))]
pub fn worker_profile_digest_matches(recorded: &str, computed: Option<&str>) -> bool {
    match computed {
        Some(digest) => digest == recorded,
        None => false,
    }
}

// Rule — An observed resource must keep the exact frozen profile ID, revision, digest and content.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures frozen_resource_pin_result(expected, actual, content_matches, result)))]
pub fn frozen_resource_pin_matches(
    expected: LaunchProfilePin<'_>,
    actual: LaunchProfilePin<'_>,
    content_matches: bool,
) -> bool {
    expected.id == actual.id
        && expected.revision == actual.revision
        && expected.digest == actual.digest
        && content_matches
}

// Rule — Return the exact persisted fence only for a lease held by this worker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_fence_result(holder, lease, result)))]
pub fn worker_fence(holder: &str, lease: Option<(&str, u64)>) -> Option<u64> {
    match lease {
        Some((owner, fence)) if owner == holder => Some(fence),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateRequestValidation<'a> {
    RefuseKey,
    ValidateOrigin(&'a str),
    Accept,
}

// Rule — Refuse an invalid command key before any optional origin validation; otherwise validate the exact supplied origin or accept its absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_request_validation_result(key_valid, origin, result)))]
pub fn create_request_validation(
    key_valid: bool,
    origin: Option<&str>,
) -> CreateRequestValidation<'_> {
    if !key_valid {
        CreateRequestValidation::RefuseKey
    } else if let Some(origin) = origin {
        CreateRequestValidation::ValidateOrigin(origin)
    } else {
        CreateRequestValidation::Accept
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildGrantReadiness<T> {
    WorkspaceMismatch(Option<T>),
    ShareInactive(Option<T>),
    GrantMissing,
    CheckGrant(T),
}

// Rule — Bind a Guild request to its workspace, an active share, and a grant, in that refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_grant_readiness_result(request_workspace, share_workspace, active, grant, result)))]
pub fn guild_grant_readiness<T>(
    request_workspace: &str,
    share_workspace: &str,
    active: bool,
    grant: Option<T>,
) -> GuildGrantReadiness<T> {
    if request_workspace != share_workspace {
        GuildGrantReadiness::WorkspaceMismatch(grant)
    } else if !active {
        GuildGrantReadiness::ShareInactive(grant)
    } else {
        match grant {
            Some(grant) => GuildGrantReadiness::CheckGrant(grant),
            None => GuildGrantReadiness::GrantMissing,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildShareChange {
    Closed,
    VersionConflict,
    Proceed,
}

// Rule — A terminal share refuses any change. A nonterminal share accepts only its current version.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_share_change_result(closed, current, expected, result)))]
pub fn guild_share_change(closed: bool, current: u64, expected: u64) -> GuildShareChange {
    if closed {
        GuildShareChange::Closed
    } else if current != expected {
        GuildShareChange::VersionConflict
    } else {
        GuildShareChange::Proceed
    }
}

// Rule — An Agent must be present and belong to the exact owner for the share to refer to it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_agent_owned_result(owner, observed_owner, present, result)))]
pub fn guild_agent_owned(owner: &str, observed_owner: &str, present: bool) -> bool {
    present && owner == observed_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildPolicyRefusal {
    Disabled,
    LimitsUnconfigured,
}

// Rule — No launch may start with the switch off or either limit absent; otherwise preserve both configured limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_policy_limits_result(enabled, daily, total, result)))]
pub fn guild_policy_limits<T>(
    enabled: bool,
    daily: Option<T>,
    total: Option<T>,
) -> Result<(T, T), GuildPolicyRefusal> {
    if !enabled {
        return Err(GuildPolicyRefusal::Disabled);
    }
    match (daily, total) {
        (Some(daily), Some(total)) => Ok((daily, total)),
        _ => Err(GuildPolicyRefusal::LimitsUnconfigured),
    }
}

// Rule — Guild registration cooling grows from five minutes in successive doubling steps, with a one-hour maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_cool_seconds_result(step, result)))]
pub const fn guild_cool_seconds(step: u32) -> u64 {
    match step {
        0 => 300,
        1 => 600,
        2 => 1200,
        3 => 2400,
        _ => 3600,
    }
}

// Rule — A turn to be stopped keeps the earliest durable reason's timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_stop_origin_result(ended, marked, result)))]
pub fn guild_stop_origin(ended: Option<u64>, marked: Option<u64>) -> Option<u64> {
    match (ended, marked) {
        (Some(ended), Some(marked)) => Some(ended.min(marked)),
        (Some(one), None) | (None, Some(one)) => Some(one),
        (None, None) => None,
    }
}

// Rule — A Guild question requires a held, unhalted run with a nonzero workspace fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_question_hold_result(held, halted, fence, result)))]
pub fn guild_question_hold(held: bool, halted: bool, fence: u64) -> bool {
    held && !halted && fence != 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GuildQuestionTarget<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub share: &'a str,
    pub run: &'a str,
    pub turn: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct GuildQuestionObservation<'a> {
    pub owner: &'a str,
    pub agent: &'a str,
    pub share: &'a str,
    pub run: &'a str,
    pub turn: Option<u64>,
    pub started: bool,
    pub stopped: bool,
}

// Rule — A question may use only the currently started, unstopped turn of the exact owner, Agent, share and run.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_question_scope_result(expected, observed, result)))]
pub fn guild_question_scope(
    expected: GuildQuestionTarget<'_>,
    observed: GuildQuestionObservation<'_>,
) -> bool {
    observed.started
        && !observed.stopped
        && observed.turn == Some(expected.turn)
        && observed.owner == expected.owner
        && observed.agent == expected.agent
        && observed.share == expected.share
        && observed.run == expected.run
}

// Rule — The grant used for a turn can authorize its question only while enabled, without a pending handover and for its exact Agent, owner and workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_question_grant_result(enabled, handover, grant_agent, record_agent, grant_owner, record_owner, grant_workspace, workspace, result)))]
#[allow(clippy::too_many_arguments)]
pub fn guild_question_grant(
    enabled: bool,
    handover: bool,
    grant_agent: &str,
    record_agent: &str,
    grant_owner: &str,
    record_owner: &str,
    grant_workspace: &str,
    workspace: &str,
) -> bool {
    enabled
        && !handover
        && grant_agent == record_agent
        && grant_owner == record_owner
        && grant_workspace == workspace
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const GUILD_QUESTION_BYTES: usize = 4096;

// Rule — The trimmed question is nonempty, at most 4096 UTF-8 bytes, and has no NUL byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_question_text_result(bytes, result)))]
pub fn guild_question_text_valid(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > GUILD_QUESTION_BYTES {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 < bytes.len() <= 4096,
            i <= bytes.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] bytes@[j] != 0,
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() {
        if bytes[i] == 0 {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — Only the grant's exact started use and recorded turn can be stopped.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_stop_target_result(grant, recorded_grant, started, recorded_turn, target_turn, result)))]
pub fn guild_stop_target(
    grant: &str,
    recorded_grant: Option<&str>,
    started: bool,
    recorded_turn: Option<u64>,
    target_turn: Option<u64>,
) -> bool {
    started
        && recorded_grant == Some(grant)
        && recorded_turn.is_some()
        && recorded_turn == target_turn
}

// Rule — A recorded stop blocks a waiting command. It blocks a started turn only when it calls for interruption.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_gate_stop_result(interrupts, waiting, result)))]
pub fn guild_gate_stop(interrupts: Option<bool>, waiting: bool) -> bool {
    match interrupts {
        Some(interrupts) => interrupts || waiting,
        None => false,
    }
}

// Rule — Renew the full work hold only after a confirmation for a claiming or held run.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_renewal_result(claiming_or_held, confirmed, result)))]
pub fn guild_renewal(claiming_or_held: bool, confirmed: bool) -> bool {
    claiming_or_held && confirmed
}

// Rule — A work retry never waits less than one second and leaves time for one last try when a hold needs renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guild_retry_window_result(requested, seconds_left, renewal_due, result)))]
pub fn guild_retry_window(requested: u64, seconds_left: u64, renewal_due: bool) -> u64 {
    let bounded = if !renewal_due || seconds_left == 0 {
        requested
    } else if seconds_left > 15 {
        requested.min(seconds_left - 15)
    } else {
        requested.min(seconds_left)
    };
    bounded.max(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildQuestionReplayError {
    Lost,
    Conflict,
}

// Rule — After a competing reservation, only the question on the same run with the exact requested fingerprint may be replayed.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_question_replay_result(requested_run, observed_run, previous, fingerprint, r)))]
pub fn guild_question_replay<T>(
    requested_run: &str,
    observed_run: &str,
    previous: Option<(&str, T)>,
    fingerprint: &str,
) -> Result<T, GuildQuestionReplayError> {
    if requested_run != observed_run {
        return Err(GuildQuestionReplayError::Lost);
    }
    let Some((stored, receipt)) = previous else {
        return Err(GuildQuestionReplayError::Lost);
    };
    if stored != fingerprint {
        Err(GuildQuestionReplayError::Conflict)
    } else {
        Ok(receipt)
    }
}

// Rule — Stop retries use ten-second buckets whose window width doubles each time, with earlier clocks falling in the first window.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_stop_window_result(since, now, r)))]
pub fn guild_stop_window(since: u64, now: u64) -> u64 {
    let elapsed = now.saturating_sub(since);
    let bucket = elapsed / 10 + 1;
    let mut window = 0u64;
    let mut lower = 1u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= lower <= bucket <= u64::MAX / 10 + 1,
            lower as int == stop_window_power(window as nat),
            window < lower,
        decreases bucket - lower,
    ))]
    while lower <= bucket / 2 {
        lower *= 2;
        window += 1;
    }
    window
}

// Rule — An ended grant stops its own turn at the recorded end time, except when the grant was exhausted.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_ended_stop_result(ended, end, r)))]
pub fn guild_ended_stop_at(ended: bool, end: Option<(bool, &str)>) -> Option<&str> {
    match end {
        Some((false, at)) if ended => Some(at),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildOwnerStanding<'a, Owner, Grant> {
    WithdrawOwner { owner: Owner, asked_at: &'a str },
    WithdrawGrant { grant: Grant, asked_at: &'a str },
    Stands,
    Unavailable,
}

// Rule — An absent owner loses grants given up to the observation time; a returned owner loses only a grant preceding the new disable evidence. Missing or ambiguous evidence changes nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_owner_standing_result(owner, grant, asked_at, answer, r)))]
pub fn guild_owner_standing<'a, Owner, Grant>(
    owner: Owner,
    grant: Grant,
    asked_at: &'a str,
    answer: Option<(bool, bool)>,
) -> GuildOwnerStanding<'a, Owner, Grant> {
    match answer {
        Some((false, _)) => GuildOwnerStanding::WithdrawOwner { owner, asked_at },
        Some((true, true)) => GuildOwnerStanding::WithdrawGrant { grant, asked_at },
        Some((true, false)) => GuildOwnerStanding::Stands,
        None => GuildOwnerStanding::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStopReceipt {
    InFlight,
    Delivered,
    Lost,
}

// Rule — Retry a recorded stop only after the latest request was lost and another window has begun.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_retry_stop_result(receipt, asked_in, window, r)))]
pub fn guild_retry_stop(receipt: GuildStopReceipt, asked_in: u64, window: u64) -> bool {
    match receipt {
        GuildStopReceipt::Lost => asked_in < window,
        GuildStopReceipt::InFlight | GuildStopReceipt::Delivered => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStopFailure {
    LedgerNotAdmissible,
    LedgerNotFound,
    LedgerStaleClaim,
    LedgerIdempotencyConflict,
    AccountDeletionInProgress,
    AccessNotFound,
    LedgerUnavailable,
    LedgerCorrupt,
    OwnerAgentSandboxMissing,
    AccessForbidden,
    AccessRevalidationRequired,
    AccessUnsafeInteractiveShare,
    AccessStore,
    AccessMembership,
    Authority,
    LedgerBudget,
    LedgerOwnerBudgetExhausted,
    LedgerAdmissionPaused,
    LedgerSessionCapacityUnavailable,
    LedgerApprovalRequiresExternalCaller,
    LedgerInvalid,
    LedgerConflict,
    LedgerControlBusy,
    LedgerKnownAborted,
    LedgerQueueFull,
    Input,
    ModelMismatch,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStopDisposition {
    Settled,
    Retry,
    Unavailable,
}

// Rule — A stop refusal settles a round when nothing remains to ask or the same request was recorded; unavailable authority or records abort the round; every other refusal is retried.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_stop_refusal_result(failure, r)))]
pub fn guild_stop_refusal(failure: GuildStopFailure) -> GuildStopDisposition {
    use GuildStopFailure::*;
    match failure {
        LedgerNotAdmissible
        | LedgerNotFound
        | LedgerStaleClaim
        | LedgerIdempotencyConflict
        | AccountDeletionInProgress
        | AccessNotFound => GuildStopDisposition::Settled,
        LedgerUnavailable
        | LedgerCorrupt
        | OwnerAgentSandboxMissing
        | AccessForbidden
        | AccessRevalidationRequired
        | AccessUnsafeInteractiveShare
        | AccessStore
        | AccessMembership
        | Authority => GuildStopDisposition::Unavailable,
        LedgerBudget
        | LedgerOwnerBudgetExhausted
        | LedgerAdmissionPaused
        | LedgerSessionCapacityUnavailable
        | LedgerApprovalRequiresExternalCaller
        | LedgerInvalid
        | LedgerConflict
        | LedgerControlBusy
        | LedgerKnownAborted
        | LedgerQueueFull
        | Input
        | ModelMismatch => GuildStopDisposition::Retry,
    }
}

// Rule — An observed share predating a grant cannot establish that grant's current coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_share_refresh_result(share_version, grant_version, r)))]
pub fn guild_share_needs_refresh(share_version: u64, grant_version: Option<u64>) -> bool {
    match grant_version {
        Some(version) => version > share_version,
        None => false,
    }
}

// Rule — Missing shares end their grants; present shares can establish lost coverage only from the grant's own version onward.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_share_moved_result(grant_version, observed, r)))]
pub fn guild_share_moved_on(grant_version: u64, observed: Option<(u64, bool)>) -> bool {
    match observed {
        None => true,
        Some((share_version, covers)) => share_version >= grant_version && !covers,
    }
}

// Rule — The configured total is owed an exhaustion check exactly when the grant has taken at least that many starts.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_exhaustion_limit_result(used_total, total, r)))]
pub fn guild_exhaustion_limit(used_total: u64, total: Option<u32>) -> Option<u32> {
    match total {
        Some(limit) if used_total >= u64::from(limit) => Some(limit),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReusableWorkspaceState {
    Preparing,
    Ready,
    Failed,
    Removing,
    Removed,
}

// Rule — Reuse requires consistent status evidence and no recorded removal.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reusable_workspace_result(state, failed, ready, has_commit, removed, r)))]
pub fn reusable_workspace_lifecycle(
    state: ReusableWorkspaceState,
    failed: bool,
    ready: Option<bool>,
    has_commit: bool,
    removed: bool,
) -> bool {
    use ReusableWorkspaceState::*;
    if removed || ready == Some(false) || failed != matches!(state, Failed) {
        return false;
    }
    match state {
        Preparing => ready.is_none(),
        Ready => ready == Some(true) && has_commit,
        Failed | Removing => true,
        Removed => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReusableAgentState {
    Starting,
    Ready,
    Working,
    WaitingApproval,
    Paused,
    Stopping,
    Stopped,
    Restarting,
    Deleting,
    Deleted,
    Failed,
}

// Rule — Only a live Agent with consistent readiness and no failure, stop or deletion evidence is eligible.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reusable_agent_result(state, ready, failure, stopped, stop_reason, deleted, r)))]
pub fn reusable_agent_lifecycle(
    state: ReusableAgentState,
    ready: Option<bool>,
    failure: bool,
    stopped: bool,
    stop_reason: bool,
    deleted: bool,
) -> bool {
    use ReusableAgentState::*;
    if failure || stopped || stop_reason || deleted {
        return false;
    }
    match state {
        Starting => ready.is_none(),
        Ready | Working | WaitingApproval | Paused => ready == Some(true),
        Stopping | Stopped | Restarting | Deleting | Deleted | Failed => false,
    }
}

// Rule — Only a matching Trigger origin may be used, and a matching but invalid Launch origin is corruption.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures trigger_origin_match_result(expected, origin, r)))]
pub fn trigger_origin_match(
    expected: &str,
    origin: Option<(&str, bool)>,
) -> Result<bool, &'static str> {
    match origin {
        Some((trigger, valid)) if trigger == expected => {
            if valid {
                Ok(true)
            } else {
                Err("matching Agent has an invalid Trigger launch origin")
            }
        }
        _ => Ok(false),
    }
}

// Rule — A supplied placement is accepted exactly when its live retained ID matches.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures live_placement_match_result(requested, observed, retired, r)))]
pub fn live_placement_matches(requested: &str, observed: &str, retired: bool) -> bool {
    !retired && requested == observed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildAuthorizationRequest {
    Caller,
    Resource,
    Queued,
    Revival,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildAuthorizationRoute {
    ExistingAuthorizer,
    GrantAuthorizer,
    Revoked,
}

// Rule — A Guild grant may reach only its scoped authorizer and never lends an ordinary caller.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_authorization_route_result(grant, request, r)))]
pub fn guild_authorization_route(
    grant: bool,
    request: GuildAuthorizationRequest,
) -> GuildAuthorizationRoute {
    if !grant {
        GuildAuthorizationRoute::ExistingAuthorizer
    } else if matches!(request, GuildAuthorizationRequest::Caller) {
        GuildAuthorizationRoute::Revoked
    } else {
        GuildAuthorizationRoute::GrantAuthorizer
    }
}

// Rule — Preserve key refusal, the exact supplied origin for validation, or absence.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures check_create_validation_result(decision, invalid_key, r)))]
pub fn check_create_validation<'a, E>(
    decision: CreateRequestValidation<'a>,
    invalid_key: E,
) -> Result<Option<&'a str>, E> {
    match decision {
        CreateRequestValidation::RefuseKey => Err(invalid_key),
        CreateRequestValidation::ValidateOrigin(origin) => Ok(Some(origin)),
        CreateRequestValidation::Accept => Ok(None),
    }
}

// Rule — Lexicographically order raw ID bytes by the first difference, with a proper prefix first.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures discovery_byte_order_result(left, right, r)))]
pub fn discovery_bytes_less(left: &[u8], right: &[u8]) -> bool {
    let limit = left.len().min(right.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            limit <= left.len(), limit <= right.len(),
            limit == left.len() || limit == right.len(),
            index <= limit,
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases limit - index,
    ))]
    while index < limit {
        if left[index] != right[index] {
            return left[index] < right[index];
        }
        index += 1;
    }
    left.len() < right.len()
}

// Rule — Reject page overflow, then a non-increasing row or starting cursor, then a continuation not naming the tail.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures discovery_page_ids_result(ids, next, after, bound, r)))]
pub fn discovery_page_ids(
    ids: &[&[u8]],
    next: Option<&[u8]>,
    after: Option<&[u8]>,
    bound: usize,
) -> DiscoveryPage {
    if ids.len() > bound {
        return DiscoveryPage::RefuseBound;
    }
    if let Some(after) = after {
        if !ids.is_empty() && (after == ids[0] || !discovery_bytes_less(after, ids[0])) {
            return DiscoveryPage::RefuseOrder;
        }
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            ids.len() <= bound,
            after is Some && ids@.len() > 0 ==> discovery_lex_less(after->0@, ids@[0]@),
            1 <= index,
            ids.len() == 0 ==> index == 1,
            ids.len() > 0 ==> index <= ids.len(),
            forall|i: int| 1 <= i < index ==> discovery_lex_less(ids@[i-1]@, #[trigger] ids@[i]@),
        decreases if ids.len() > 0 { ids.len() - index } else { 0 },
    ))]
    while index < ids.len() {
        if ids[index - 1] == ids[index] || !discovery_bytes_less(ids[index - 1], ids[index]) {
            return DiscoveryPage::RefuseOrder;
        }
        index += 1;
    }
    match next {
        None => DiscoveryPage::Accept,
        Some(next) => {
            if ids.is_empty() || next != ids[ids.len() - 1] {
                DiscoveryPage::RefuseCursor
            } else {
                DiscoveryPage::Accept
            }
        }
    }
}

// Rule — A supplied text contains evidence exactly when at least one Unicode scalar survives trimming.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_nonblank_result(values, r)))]
pub fn launch_nonblank(values: &[char]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= values.len(),
            forall|i: int| 0 <= i < index ==> launch_whitespace(#[trigger] values@[i] as u32),
        decreases values.len() - index,
    ))]
    while index < values.len() {
        if !matches!(values[index] as u32, 0x09..=0x0d | 0x20 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000)
        {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — An absent digest is allowed and a supplied digest must be a full hexadecimal SHA-256 value.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures optional_launch_digest_result(digest, r)))]
pub fn valid_optional_launch_digest(digest: Option<&[u8]>) -> bool {
    match digest {
        None => true,
        Some(bytes) => valid_trust_digest(bytes),
    }
}

// Rule — A start accepts at most 32 nonblank acknowledgement strings of at most 128 UTF-8 bytes each.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_acknowledgement_result(items, r)))]
pub fn valid_launch_acknowledgements(items: &[(&[char], usize)]) -> bool {
    if items.len() > 32 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant items.len() <= 32, index <= items.len(),
            forall|i: int| 0 <= i < index ==> launch_acknowledgement_item(#[trigger] items@[i]),
        decreases items.len() - index,
    ))]
    while index < items.len() {
        let (scalars, len) = items[index];
        if len > 128 || scalars.is_empty() || !launch_nonblank(scalars) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Accept exactly bounded nonblank service and intent text with a nonempty Launch ID suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_connection_text_result(service, intent, launch_id, r)))]
pub fn valid_launch_connection_text(
    service: (&[char], usize),
    intent: (&[char], usize),
    launch_id: &[u8],
) -> bool {
    service.1 <= 128
        && intent.1 <= 256
        && launch_id.len() > 4
        && launch_id[0] == b'l'
        && launch_id[1] == b'c'
        && launch_id[2] == b'h'
        && launch_id[3] == b'_'
        && !service.0.is_empty()
        && !intent.0.is_empty()
        && launch_nonblank(service.0)
        && launch_nonblank(intent.0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerEffectKind {
    CreateSandbox,
    ReviveSandbox,
    RepairSandboxServiceGrant,
    CreateWorkspace,
    CreateAgent,
}

// Rule — An effect receipt must have the resource prefix for its exact kind, a bounded nonempty suffix and no control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures effect_result_id_result(kind, value, r)))]
pub fn worker_effect_result_id(kind: WorkerEffectKind, value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() <= 4 || bytes.len() > 256 {
        return false;
    }
    let prefix = match kind {
        WorkerEffectKind::CreateSandbox
        | WorkerEffectKind::ReviveSandbox
        | WorkerEffectKind::RepairSandboxServiceGrant => [b's', b'b', b'x', b'_'],
        WorkerEffectKind::CreateWorkspace => [b'w', b'k', b's', b'_'],
        WorkerEffectKind::CreateAgent => [b'a', b'g', b't', b'_'],
    };
    if bytes[0] != prefix[0]
        || bytes[1] != prefix[1]
        || bytes[2] != prefix[2]
        || bytes[3] != prefix[3]
    {
        return false;
    }

    // UnicodeData.txt assigns C0, DEL and C1 to General Category Cc.
    !value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == effect_id_control(c)))]
        |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
    )
}

// Rule — A child effect is deferred only by the exact active owner's Sandbox with a live checkpoint.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures effect_checkpoint_result(expected_id, expected_owner, observed_id, observed_owner, status, capture, r)))]
pub fn worker_checkpoint_matches(
    expected_id: &str,
    expected_owner: &str,
    observed_id: &str,
    observed_owner: &str,
    status: SandboxStatus,
    capture: bool,
) -> bool {
    matches!(status, SandboxStatus::Active)
        && capture
        && expected_id == observed_id
        && expected_owner == observed_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerEffectState {
    Prepared,
    Executing,
    RecoveryRequired,
    Applied,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerEffectSettlement {
    MarkApplied,
    Reconcile,
}

// Rule — The original executing state permits an Applied write, and only recovery-required work uses reconciliation.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_effect_settlement_result(state, action)))]
pub fn worker_effect_settlement(state: WorkerEffectState) -> Option<WorkerEffectSettlement> {
    match state {
        WorkerEffectState::Executing => Some(WorkerEffectSettlement::MarkApplied),
        WorkerEffectState::RecoveryRequired => Some(WorkerEffectSettlement::Reconcile),
        WorkerEffectState::Prepared | WorkerEffectState::Applied => None,
    }
}

// Rule — Only executing or recovery-required durable effects may call the provider.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures worker_dispatch_result(state, r)))]
pub fn worker_effect_dispatchable(state: WorkerEffectState) -> bool {
    worker_effect_settlement(state).is_some()
}

// Rule — A retained effect must be of the exact kind requested before the worker observes its dependencies.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_effect_kind_result(recorded, requested, allowed)))]
pub fn worker_effect_kind_matches(
    recorded: Option<WorkerEffectKind>,
    requested: WorkerEffectKind,
) -> bool {
    match (recorded, requested) {
        (None, _)
        | (Some(WorkerEffectKind::CreateSandbox), WorkerEffectKind::CreateSandbox)
        | (Some(WorkerEffectKind::ReviveSandbox), WorkerEffectKind::ReviveSandbox)
        | (Some(WorkerEffectKind::RepairSandboxServiceGrant), WorkerEffectKind::RepairSandboxServiceGrant)
        | (Some(WorkerEffectKind::CreateWorkspace), WorkerEffectKind::CreateWorkspace)
        | (Some(WorkerEffectKind::CreateAgent), WorkerEffectKind::CreateAgent) => true,
        _ => false,
    }
}

// Rule — Only a child effect without an Applied receipt needs a Sandbox checkpoint read.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures worker_effect_checkpoint_read_result(kind, state, read)))]
pub fn worker_effect_checkpoint_read_needed(
    kind: WorkerEffectKind,
    state: Option<WorkerEffectState>,
) -> bool {
    matches!(kind, WorkerEffectKind::CreateWorkspace | WorkerEffectKind::CreateAgent)
        && !matches!(state, Some(WorkerEffectState::Applied))
}

// Rule — Only Agent admission with an input protocol rereads the committed Launch.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures worker_effect_readback_result(kind, input_protocol_present, read)))]
pub fn worker_effect_readback_needed(kind: WorkerEffectKind, input_protocol_present: bool) -> bool {
    matches!(kind, WorkerEffectKind::CreateAgent) && input_protocol_present
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentBindingRevision {
    Unchanged,
    Added(u64),
    Exhausted,
}

// Rule — A newly visible input binding permits exactly one successor revision, without overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worker_effect_binding_revision_result(revision, before, after, result)))]
pub fn worker_effect_binding_revision(
    revision: u64,
    before: Option<&str>,
    after: Option<&str>,
) -> AgentBindingRevision {
    if before.is_some() || after.is_none() {
        return AgentBindingRevision::Unchanged;
    }
    match revision.checked_add(1) {
        Some(next) => AgentBindingRevision::Added(next),
        None => AgentBindingRevision::Exhausted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedEffect<T> {
    Replay(Option<T>),
    Begin,
    Continue,
}

// Rule — Replay the original Applied receipt, begin a Prepared effect, and leave other states for the dispatch check.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_recorded_effect_result(effect, action)))]
pub fn worker_recorded_effect<T>(
    effect: Option<(WorkerEffectState, Option<T>)>,
) -> RecordedEffect<T> {
    match effect {
        Some((WorkerEffectState::Applied, result)) => RecordedEffect::Replay(result),
        Some((WorkerEffectState::Prepared, _)) => RecordedEffect::Begin,
        _ => RecordedEffect::Continue,
    }
}

// Rule — A provider refusal warrants another checkpoint read only for the specific Sandbox readiness code.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures worker_effect_recheck_checkpoint_result(code, read)))]
pub fn worker_effect_recheck_checkpoint(code: &str) -> bool {
    code == "launch_sandbox_not_ready"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublisherRevisionCheck {
    ReadErasure(Option<LaunchResourceError>),
    Retry(LaunchResourceError),
    Corrupt,
}

// Rule — A readable revision permits an erasure read. Only a retained revision carries the original provider refusal forward.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_publisher_revision_result(original, revision, action)))]
pub fn worker_publisher_revision_check<T>(
    original: LaunchResourceError,
    revision: Result<Option<T>, LaunchResourceError>,
) -> PublisherRevisionCheck {
    match revision {
        Ok(Some(_)) => PublisherRevisionCheck::ReadErasure(Some(original)),
        Ok(None) => PublisherRevisionCheck::ReadErasure(None),
        Err(error) if error.retryable => PublisherRevisionCheck::Retry(error),
        Err(_) => PublisherRevisionCheck::Corrupt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxRecoveryOperation {
    Revive,
    RepairServiceGrant,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitSandboxAction {
    Inspect,
    Replace,
    Recover(SandboxRecoveryOperation),
    Refuse,
}

// Rule — Waiting Sandbox work resumes the exact retained command, or inspects the Sandbox when no command is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_wait_sandbox_effect_result(recorded, action)))]
pub fn worker_wait_sandbox_effect(recorded: Option<WorkerEffectKind>) -> WaitSandboxAction {
    match recorded {
        None => WaitSandboxAction::Inspect,
        Some(WorkerEffectKind::CreateSandbox) => WaitSandboxAction::Replace,
        Some(WorkerEffectKind::ReviveSandbox) => WaitSandboxAction::Recover(SandboxRecoveryOperation::Revive),
        Some(WorkerEffectKind::RepairSandboxServiceGrant) => WaitSandboxAction::Recover(SandboxRecoveryOperation::RepairServiceGrant),
        Some(WorkerEffectKind::CreateWorkspace | WorkerEffectKind::CreateAgent) => WaitSandboxAction::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitSandboxProgress<'a> {
    RecordReady,
    Revive,
    BlockReviving,
    Replace,
    RepairGrant(&'a str),
    Fail,
    Defer,
}

// Rule — Replace a terminal reused Sandbox. Only a failed created Sandbox with an exact service refusal can repair a grant.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_wait_sandbox_progress_result(status, reused, failure, action)))]
pub fn worker_wait_sandbox_progress<'a>(
    status: SandboxStatus,
    reused: bool,
    failure: Option<(&'a str, &'a str)>,
) -> WaitSandboxProgress<'a> {
    match status {
        SandboxStatus::Active => WaitSandboxProgress::RecordReady,
        SandboxStatus::Paused => WaitSandboxProgress::Revive,
        SandboxStatus::Reviving => WaitSandboxProgress::BlockReviving,
        SandboxStatus::Failed if reused => WaitSandboxProgress::Replace,
        SandboxStatus::Failed => {
            let Some((class, service)) = failure else {
                return WaitSandboxProgress::Fail;
            };
            if class == "service_not_granted"
                && service.as_bytes().len() <= 256
                && service.chars().any(
                    #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == !c.is_whitespace()))]
                    |c: char| !c.is_whitespace(),
                )
                && !service.chars().any(
                    #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == effect_id_control(c)))]
                    |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
                )
            {
                WaitSandboxProgress::RepairGrant(service)
            } else {
                WaitSandboxProgress::Fail
            }
        }
        SandboxStatus::Retiring | SandboxStatus::Retired => {
            if reused {
                WaitSandboxProgress::Replace
            } else {
                WaitSandboxProgress::Fail
            }
        }
        SandboxStatus::Provisioning | SandboxStatus::Pausing | SandboxStatus::Rotating => {
            WaitSandboxProgress::Defer
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrozenProfileSource {
    RetainedAdmission,
    ExistingOrCatalogue,
}

// Rule — An erased publisher can use only a retained admission.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures worker_frozen_profile_source_result(publisher_deleted, source)))]
pub fn worker_frozen_profile_source(publisher_deleted: bool) -> FrozenProfileSource {
    if publisher_deleted {
        FrozenProfileSource::RetainedAdmission
    } else {
        FrozenProfileSource::ExistingOrCatalogue
    }
}

// Rule — Only a missing catalogue profile for a publisher that was present can trigger an erasure reread.
#[cfg_attr(verus_keep_ghost, verus_spec(recheck => ensures worker_catalogue_profile_recheck_result(catalogue, publisher_deleted, code, recheck)))]
pub fn worker_catalogue_profile_recheck(catalogue: bool, publisher_deleted: bool, code: &str) -> bool {
    catalogue && !publisher_deleted && code == "frozen_profile_missing"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrozenRevisionObservation<T, E> {
    Found(T),
    CheckErasure,
    Refuse(E),
}

// Rule — Only an absent Trigger revision needs an erasure check. A refused lookup keeps the exact refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(choice => ensures worker_frozen_revision_observation_result(observed, choice)))]
pub fn worker_frozen_revision_observation<T, E>(
    observed: Result<Option<T>, E>,
) -> FrozenRevisionObservation<T, E> {
    match observed {
        Ok(Some(revision)) => FrozenRevisionObservation::Found(revision),
        Ok(None) => FrozenRevisionObservation::CheckErasure,
        Err(failure) => FrozenRevisionObservation::Refuse(failure),
    }
}

// Rule — Ready Launch monitoring uses a minimum delay of 30 seconds. Other polls keep the configured duration.
#[cfg_attr(verus_keep_ghost, verus_spec(floor => ensures worker_poll_delay_floor_result(state, configured_seconds, floor)))]
pub fn worker_poll_delay_floor(state: WorkerLaunchState, configured_seconds: u64) -> Option<u64> {
    if matches!(state, WorkerLaunchState::Ready) && configured_seconds < 30 {
        Some(30)
    } else {
        None
    }
}

// Rule — Ready Launches keep monitoring their admitted conversation without consulting the orchestration pause switch.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures worker_pause_observation_result(state, read)))]
pub fn worker_should_read_pause_state(state: WorkerLaunchState) -> bool {
    !matches!(state, WorkerLaunchState::Ready)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedControlBlock<S, B> {
    Connection(S),
    Other(B),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlReadFailure<S, B> {
    Settle,
    RefreshAndReblock(S),
    Reblock(B),
}

// Rule — Settle a failed control read for unblocked work. Otherwise keep its original block and refresh the exact recorded service if applicable.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_control_failure_result(block, action)))]
pub fn worker_control_failure<S, B>(block: Option<RetainedControlBlock<S, B>>) -> ControlReadFailure<S, B> {
    match block {
        None => ControlReadFailure::Settle,
        Some(RetainedControlBlock::Connection(service)) => ControlReadFailure::RefreshAndReblock(service),
        Some(RetainedControlBlock::Other(reason)) => ControlReadFailure::Reblock(reason),
    }
}

// Rule — Sandbox recovery must return the exact requested Sandbox ID.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worker_sandbox_recovery_result(expected, observed, matches)))]
pub fn worker_sandbox_recovery_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerLaunchAuthority {
    Visitor,
    SandboxCreator,
}

// Rule — Preserve the original Launch owner. The frozen authority class grants exactly one corresponding capability.
#[cfg_attr(verus_keep_ghost, verus_spec(caller => ensures worker_caller_authority_result(owner, authority, caller)))]
pub fn worker_caller_authority<T>(owner: T, authority: WorkerLaunchAuthority) -> (T, Capability) {
    let capability = match authority {
        WorkerLaunchAuthority::Visitor => Capability::LaunchTriggers,
        WorkerLaunchAuthority::SandboxCreator => Capability::CreateSandbox,
    };
    (owner, capability)
}

// Rule — A read of a pausing Sandbox must defer before it can be used by resolution or progress.
#[cfg_attr(verus_keep_ghost, verus_spec(defer => ensures worker_sandbox_read_deferred_result(status, defer)))]
pub fn worker_sandbox_read_deferred(status: SandboxStatus) -> bool {
    matches!(status, SandboxStatus::Pausing)
}

// Rule — Recheck a reviving block against the exact Sandbox and owner. Resume only on a status that permits the next worker step.
#[cfg_attr(verus_keep_ghost, verus_spec(resume => ensures worker_reviving_sandbox_result(id, owner, observed, resume)))]
pub fn worker_reviving_sandbox_can_resume(
    id: &str,
    owner: &str,
    observed: Option<(&str, &str, SandboxStatus)>,
) -> bool {
    match observed {
        Some((actual_id, actual_owner, status)) => actual_id == id
            && actual_owner == owner
            && matches!(
                status,
                SandboxStatus::Active | SandboxStatus::Failed | SandboxStatus::Retiring | SandboxStatus::Retired
            ),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxOriginView<'a> {
    Manual,
    Trigger(&'a str),
    Lifecycle(&'a str),
}

// Rule — Require the right Sandbox origin and the requested machine lane while the frozen publisher is present.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_sandbox_origin_result(origin, reused, launch, publisher_deleted, requested_machine, image, allowed)))]
pub fn worker_sandbox_origin(
    origin: SandboxOriginView<'_>,
    reused: bool,
    launch: &str,
    publisher_deleted: bool,
    requested_machine: Option<bool>,
    image: Option<&str>,
) -> bool {
    if !publisher_deleted && matches!(requested_machine, Some(true)) != image.is_some() {
        return false;
    }
    match origin {
        SandboxOriginView::Trigger(source) if !reused => source == launch,
        SandboxOriginView::Trigger(source) | SandboxOriginView::Lifecycle(source) => {
            reused && worker_origin_text_allowed(source)
        }
        SandboxOriginView::Manual => reused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxProfileView<'a> {
    pub pin: LaunchProfilePin<'a>,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub runtime_image: Option<&'a str>,
    pub service_scopes: Vec<&'a str>,
    pub managed_model_access: bool,
    pub max_workspaces: u8,
    pub max_agents_per_workspace: u8,
    pub workspace_profiles: Vec<(&'a str, u32)>,
    pub software_install_commands: Vec<&'a str>,
    pub environment_variables: Vec<(&'a str, &'a str)>,
}

// Rule — A Sandbox must retain the frozen profile pin and every original setting, including ordered scopes, child profiles, commands and environment.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_sandbox_profile_result(expected, observed, allowed)))]
pub fn worker_sandbox_profile_matches(
    expected: &SandboxProfileView<'_>,
    observed: &SandboxProfileView<'_>,
) -> bool {
    if expected.pin.id != observed.pin.id
        || expected.pin.revision != observed.pin.revision
        || expected.pin.digest != observed.pin.digest
        || expected.cpu_millis != observed.cpu_millis
        || expected.memory_mib != observed.memory_mib
        || expected.runtime_image != observed.runtime_image
        || expected.managed_model_access != observed.managed_model_access
        || expected.max_workspaces != observed.max_workspaces
        || expected.max_agents_per_workspace != observed.max_agents_per_workspace
        || expected.workspace_profiles.len() != observed.workspace_profiles.len()
        || expected.environment_variables.len() != observed.environment_variables.len()
        || !matching_requirement_ids(&expected.service_scopes, &observed.service_scopes)
        || !matching_requirement_ids(&expected.software_install_commands, &observed.software_install_commands)
    {
        return false;
    }
    let mut workspace = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant workspace <= expected.workspace_profiles.len(),
            expected.workspace_profiles.len() == observed.workspace_profiles.len(),
            forall|i: int| 0 <= i < workspace ==> worker_workspace_agent_reference(#[trigger] expected.workspace_profiles@[i], observed.workspace_profiles@[i]),
        decreases expected.workspace_profiles.len() - workspace,
    ))]
    while workspace < expected.workspace_profiles.len() {
        if !worker_profile_reference_matches(expected.workspace_profiles[workspace], observed.workspace_profiles[workspace]) {
            return false;
        }
        workspace += 1;
    }
    let mut variable = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant variable <= expected.environment_variables.len(),
            expected.environment_variables.len() == observed.environment_variables.len(),
            forall|i: int| 0 <= i < variable ==> sandbox_environment_entry_matches(#[trigger] expected.environment_variables@[i], observed.environment_variables@[i]),
        decreases expected.environment_variables.len() - variable,
    ))]
    while variable < expected.environment_variables.len() {
        let (name, value) = expected.environment_variables[variable];
        let (observed_name, observed_value) = observed.environment_variables[variable];
        if name != observed_name || value != observed_value {
            return false;
        }
        variable += 1;
    }
    true
}

// Rule — The service reported by the Sandbox must appear exactly once in the Launch requirements.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_service_repair_scope_result(service, required, allowed)))]
pub fn worker_service_repair_allowed(service: &str, required: &[&str]) -> bool {
    let mut i = 0;
    let mut found = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= required.len(),
            worker_service_repair_prefix(service, required@, i as int, found),
        decreases required.len() - i,
    ))]
    while i < required.len() {
        if service == required[i] {
            if let Some(_previous) = found {
                proof! {
                    assert(required@[_previous as int]@ == service@);
                    assert(required@[i as int]@ == service@);
                    assert(exists|a: int, b: int| 0 <= a < b < required@.len()
                        && (#[trigger] required@[a])@ == service@
                        && (#[trigger] required@[b])@ == service@);
                }
                return false;
            }
            found = Some(i);
        }
        i += 1;
    }
    found.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerServiceStatus<T> {
    Satisfied,
    Unmet(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerServiceRepair<T> {
    Repair,
    Block(Option<T>),
}

// Rule — Only the exact satisfied service can authorize repair. Keep the exact unmet status of a matching service.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_service_repair_observation_result(service, observed, action)))]
pub fn worker_service_repair_observation<T: Copy>(
    service: &str,
    observed: &[(&str, WorkerServiceStatus<T>)],
) -> WorkerServiceRepair<T> {
    if observed.len() != 1 || observed[0].0 != service {
        return WorkerServiceRepair::Block(None);
    }
    match observed[0].1 {
        WorkerServiceStatus::Satisfied => WorkerServiceRepair::Repair,
        WorkerServiceStatus::Unmet(state) => WorkerServiceRepair::Block(Some(state)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerResourceAssignment<T> {
    Pending,
    Reused(T),
    Created(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveSandboxAction<T> {
    Create,
    Revive(T),
    ReadReused(T),
    Refuse,
}

// Rule — A completed existing conversation keeps its three original reused IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures worker_existing_conversation_slots_result(sandbox, workspace, agent, delivery, target)))]
pub fn worker_existing_conversation_slots<S, W, A>(
    sandbox: WorkerResourceAssignment<S>,
    workspace: WorkerResourceAssignment<W>,
    agent: WorkerResourceAssignment<A>,
    delivery: FirstMessageDelivery,
) -> Option<(S, W, A)> {
    match (sandbox, workspace, agent, delivery) {
        (
            WorkerResourceAssignment::Reused(sandbox),
            WorkerResourceAssignment::Reused(workspace),
            WorkerResourceAssignment::Reused(agent),
            FirstMessageDelivery::Completed,
        ) => Some((sandbox, workspace, agent)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FrozenContextKeyView<'a> {
    pub launch: &'a str,
    pub frozen_revision: &'a str,
    pub existing: Option<(&'a str, &'a str, &'a str)>,
}

// Rule — Reuse cached context only for the same Launch, revision and complete existing conversation target.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures worker_frozen_context_key_result(cached, requested, same)))]
pub fn worker_frozen_context_key_matches(
    cached: FrozenContextKeyView<'_>,
    requested: FrozenContextKeyView<'_>,
) -> bool {
    cached.launch == requested.launch
        && cached.frozen_revision == requested.frozen_revision
        && match (cached.existing, requested.existing) {
            (None, None) => true,
            (Some((sandbox, workspace, agent)), Some((req_sandbox, req_workspace, req_agent))) => {
                sandbox == req_sandbox && workspace == req_workspace && agent == req_agent
            }
            _ => false,
        }
}

// Rule — Resume a retained Sandbox operation first. Revival and reused observation both retain the exact original Sandbox ID.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_resolve_sandbox_result(recorded, assignment, action)))]
pub fn worker_resolve_sandbox<T>(
    recorded: Option<WorkerEffectKind>,
    assignment: WorkerResourceAssignment<T>,
) -> ResolveSandboxAction<T> {
    match (recorded, assignment) {
        (Some(WorkerEffectKind::CreateSandbox), _) | (None, WorkerResourceAssignment::Pending) =>
            ResolveSandboxAction::Create,
        (Some(WorkerEffectKind::ReviveSandbox), WorkerResourceAssignment::Reused(id)) =>
            ResolveSandboxAction::Revive(id),
        (None, WorkerResourceAssignment::Reused(id)) => ResolveSandboxAction::ReadReused(id),
        _ => ResolveSandboxAction::Refuse,
    }
}

// Rule — A recovery read or write uses the original assigned resource and identifies whether it was reused.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures worker_assigned_resource_result(assignment, target)))]
pub fn worker_assigned_resource<T>(assignment: WorkerResourceAssignment<T>) -> Option<(T, bool)> {
    match assignment {
        WorkerResourceAssignment::Pending => None,
        WorkerResourceAssignment::Reused(id) => Some((id, true)),
        WorkerResourceAssignment::Created(id) => Some((id, false)),
    }
}

// Rule — Initial creation needs an unassigned resource. Replacement needs the exact prior reused resource.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures worker_new_resource_result(assignment, replacing, target)))]
pub fn worker_new_resource<T>(assignment: WorkerResourceAssignment<T>, replacing: bool) -> Result<Option<T>, ()> {
    match (replacing, assignment) {
        (false, WorkerResourceAssignment::Pending) => Ok(None),
        (true, WorkerResourceAssignment::Reused(previous)) => Ok(Some(previous)),
        _ => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveWorkspaceAction<T> {
    Create,
    ReadReused(T),
    Refuse,
}

// Rule — An outstanding Workspace effect takes precedence. Otherwise only Pending can create and Reused must read its assigned ID.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_resolve_workspace_result(recorded, assignment, action)))]
pub fn worker_resolve_workspace<T>(
    recorded: Option<WorkerEffectKind>,
    assignment: WorkerResourceAssignment<T>,
) -> ResolveWorkspaceAction<T> {
    match (recorded, assignment) {
        (Some(WorkerEffectKind::CreateWorkspace), _)
        | (None, WorkerResourceAssignment::Pending) => ResolveWorkspaceAction::Create,
        (None, WorkerResourceAssignment::Reused(id)) => ResolveWorkspaceAction::ReadReused(id),
        _ => ResolveWorkspaceAction::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitWorkspaceTarget<T> {
    Replace,
    Read { id: T, reused: bool },
    Refuse,
}

// Rule — During wait, a retained Workspace create resumes replacement. With no effect, inspect the assigned Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures worker_wait_workspace_target_result(recorded, assignment, target)))]
pub fn worker_wait_workspace_target<T>(
    recorded: Option<WorkerEffectKind>,
    assignment: WorkerResourceAssignment<T>,
) -> WaitWorkspaceTarget<T> {
    match recorded {
        Some(WorkerEffectKind::CreateWorkspace) => WaitWorkspaceTarget::Replace,
        Some(_) => WaitWorkspaceTarget::Refuse,
        None => match worker_assigned_resource(assignment) {
            Some((id, reused)) => WaitWorkspaceTarget::Read { id, reused },
            None => WaitWorkspaceTarget::Refuse,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitWorkspaceAction {
    Ready,
    Defer,
    Replace,
    Fail,
}

// Rule — Record a ready Workspace, defer while it prepares, and replace a terminal Workspace only if it was reused.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_wait_workspace_action_result(status, reused, action)))]
pub fn worker_wait_workspace_action(status: WorkspaceStatus, reused: bool) -> WaitWorkspaceAction {
    match status {
        WorkspaceStatus::Ready => WaitWorkspaceAction::Ready,
        WorkspaceStatus::Preparing => WaitWorkspaceAction::Defer,
        WorkspaceStatus::Failed | WorkspaceStatus::Removing | WorkspaceStatus::Removed => {
            if reused {
                WaitWorkspaceAction::Replace
            } else {
                WaitWorkspaceAction::Fail
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceOriginView<'a> {
    Manual,
    Profile(Option<(&'a str, u32)>),
    Trigger(&'a str),
    Lifecycle(&'a str),
}

// Rule — Created Workspaces name the current Launch. Reused Workspaces keep an eligible origin or the exact Sandbox profile reference.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_workspace_origin_result(origin, reused, launch, profile, allowed)))]
pub fn worker_workspace_origin(
    origin: WorkspaceOriginView<'_>,
    reused: bool,
    launch: &str,
    profile: (&str, u32),
) -> bool {
    match origin {
        WorkspaceOriginView::Trigger(source) if !reused => source == launch,
        WorkspaceOriginView::Trigger(source) | WorkspaceOriginView::Lifecycle(source) => {
            reused && worker_origin_text_allowed(source)
        }
        WorkspaceOriginView::Manual => reused,
        WorkspaceOriginView::Profile(Some(reference)) => {
            reused && worker_profile_reference_matches(profile, reference)
        }
        WorkspaceOriginView::Profile(None) => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerWorkspaceReuse {
    ReuseExisting,
    AlwaysNew,
}

// Rule — A pending Workspace may be discovered by reuse policy or an exact frozen profile of the new Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(discover => ensures worker_discover_workspace_result(workspace, reuse_policy, sandbox, target, nested, discover)))]
pub fn worker_discover_workspace<W, S>(
    workspace: WorkerResourceAssignment<W>,
    reuse_policy: WorkerWorkspaceReuse,
    sandbox: WorkerResourceAssignment<S>,
    target: (&str, u32),
    nested: &[(&str, u32)],
) -> bool {
    let pending = matches!(workspace, WorkerResourceAssignment::Pending);
    let reuse = matches!(reuse_policy, WorkerWorkspaceReuse::ReuseExisting);
    let created_sandbox = matches!(sandbox, WorkerResourceAssignment::Created(_));
    if !pending || !created_sandbox || reuse {
        return pending && reuse;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= nested.len(), workspace is Pending, !(reuse_policy is ReuseExisting), sandbox is Created,
            forall|j: int| 0 <= j < i ==> !worker_workspace_agent_reference(target, #[trigger] nested@[j]),
        decreases nested.len() - i,
    ))]
    while i < nested.len() {
        if worker_profile_reference_matches(target, nested[i]) {
            proof! {
                assert(exists|j: int| 0 <= j < nested@.len()
                    && worker_workspace_agent_reference(target, #[trigger] nested@[j]));
            }
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceLocationView<'a> {
    RepositorySnapshot {
        url: &'a str,
        reference: Option<&'a str>,
        connection_id: Option<&'a str>,
    },
    PublicRepositorySnapshot {
        url: &'a str,
        commit: &'a str,
        operation_id: &'a str,
    },
    GitRepository {
        url: &'a str,
        reference: Option<&'a str>,
    },
    Directory { name: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceProfileView<'a> {
    pub pin: LaunchProfilePin<'a>,
    pub name: &'a str,
    pub location: WorkspaceLocationView<'a>,
    pub setup_commands: Vec<&'a str>,
    pub agent_profiles: Vec<(&'a str, u32)>,
}

// Rule — A kept Workspace must have the exact frozen pin, source, name, ordered commands and ordered Agent profile references.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worker_workspace_profile_result(expected, actual, matches)))]
pub fn worker_workspace_profile_matches(
    expected: &WorkspaceProfileView<'_>,
    actual: &WorkspaceProfileView<'_>,
) -> bool {
    if expected.pin.id != actual.pin.id
        || expected.pin.revision != actual.pin.revision
        || expected.pin.digest != actual.pin.digest
        || expected.name != actual.name
        || expected.setup_commands.len() != actual.setup_commands.len()
        || expected.agent_profiles.len() != actual.agent_profiles.len()
    {
        return false;
    }
    use WorkspaceLocationView::*;
    let same_location = match (expected.location, actual.location) {
        (
            RepositorySnapshot { url, reference, connection_id },
            RepositorySnapshot { url: other_url, reference: other_reference, connection_id: other_connection },
        ) => url == other_url && reference == other_reference && connection_id == other_connection,
        (
            PublicRepositorySnapshot { url, commit, operation_id },
            PublicRepositorySnapshot { url: other_url, commit: other_commit, operation_id: other_operation },
        ) => url == other_url && commit == other_commit && operation_id == other_operation,
        (
            GitRepository { url, reference },
            GitRepository { url: other_url, reference: other_reference },
        ) => url == other_url && reference == other_reference,
        (Directory { name }, Directory { name: other_name }) => name == other_name,
        _ => false,
    };
    if !same_location {
        return false;
    }
    let mut command = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant command <= expected.setup_commands.len(),
            expected.setup_commands.len() == actual.setup_commands.len(),
            forall|i: int| 0 <= i < command ==> #[trigger] expected.setup_commands@[i]@ == actual.setup_commands@[i]@,
        decreases expected.setup_commands.len() - command,
    ))]
    while command < expected.setup_commands.len() {
        if expected.setup_commands[command] != actual.setup_commands[command] {
            return false;
        }
        command += 1;
    }
    let mut agent = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant agent <= expected.agent_profiles.len(),
            expected.agent_profiles.len() == actual.agent_profiles.len(),
            forall|i: int| 0 <= i < agent ==> worker_workspace_agent_reference(#[trigger] expected.agent_profiles@[i], actual.agent_profiles@[i]),
        decreases expected.agent_profiles.len() - agent,
    ))]
    while agent < expected.agent_profiles.len() {
        if !worker_profile_reference_matches(expected.agent_profiles[agent], actual.agent_profiles[agent]) {
            return false;
        }
        agent += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedAgentRecovery {
    Retire,
    KeepApplied,
    Record { reconcile: bool },
}

// Rule — After retained admission, keep applied evidence and use the reconciliation write only for a recovery-required effect.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures worker_retained_agent_recovery_result(state, action)))]
pub fn worker_retained_agent_recovery(state: Option<WorkerEffectState>) -> RetainedAgentRecovery {
    match state {
        None => RetainedAgentRecovery::Retire,
        Some(WorkerEffectState::Applied) => RetainedAgentRecovery::KeepApplied,
        Some(WorkerEffectState::RecoveryRequired) => RetainedAgentRecovery::Record { reconcile: true },
        Some(WorkerEffectState::Prepared | WorkerEffectState::Executing) => {
            RetainedAgentRecovery::Record { reconcile: false }
        }
    }
}

// Rule — An applied Agent effect must retain the exact admitted Agent ID. Earlier effect states have no result to compare.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worker_retained_agent_receipt_result(state, retained, admitted, matches)))]
pub fn worker_retained_agent_receipt_matches(
    state: WorkerEffectState,
    retained: Option<&str>,
    admitted: &str,
) -> bool {
    !matches!(state, WorkerEffectState::Applied) || retained == Some(admitted)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerLaunchStep {
    ResolveSandbox,
    WaitForSandbox,
    ResolveWorkspace,
    WaitForWorkspace,
    ResolveAgent,
    WaitForAgent,
    DeliverFirstMessage,
    WaitForFirstMessage,
    Finish,
    None,
}

// Rule — Only an Agent-resolution step with an already started Agent effect can look up an unassigned retained admission.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures worker_retained_admission_result(step, kind, state, allowed)))]
pub fn worker_retained_admission_allowed(
    step: WorkerLaunchStep,
    kind: WorkerEffectKind,
    state: WorkerEffectState,
) -> bool {
    matches!(step, WorkerLaunchStep::ResolveAgent)
        && matches!(kind, WorkerEffectKind::CreateAgent)
        && !matches!(state, WorkerEffectState::Prepared)
}

// Rule — A read of an assigned Agent must return the original requested identity.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures worker_assigned_agent_id_result(expected, observed, matches)))]
pub fn worker_assigned_agent_id_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

// Rule — New work and explicit starts require the current Launch service to be enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_enabled_result(enabled, disabled, r)))]
pub fn require_launch_enabled<E>(enabled: bool, disabled: E) -> Result<(), E> {
    if enabled {
        Ok(())
    } else {
        Err(disabled)
    }
}

// Rule — A machine target requires the owner's machine permission; other targets do not.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_machine_result(machine, permitted, forbidden, r)))]
pub fn require_launch_machine<E>(machine: bool, permitted: bool, forbidden: E) -> Result<(), E> {
    if machine && !permitted {
        Err(forbidden)
    } else {
        Ok(())
    }
}

// Rule — A public Trigger must be published; a retired Trigger returns the supplied typed refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_published_result(published, retired, r)))]
pub fn require_launch_published<E>(published: bool, retired: E) -> Result<(), E> {
    if published {
        Ok(())
    } else {
        Err(retired)
    }
}

// Rule — The exact already-admitted command returns a replay (created=false); conflicting fingerprints refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_replay_result(stored, requested, conflict, r)))]
pub fn launch_replay_created<E>(stored: &str, requested: &str, conflict: E) -> Result<bool, E> {
    if stored == requested {
        Ok(false)
    } else {
        Err(conflict)
    }
}

// Rule — An owner-scoped lookup returns the supplied record intact or the typed missing refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_lookup_result(observed, missing, r)))]
pub fn launch_lookup<T, E>(observed: Option<T>, missing: E) -> Result<T, E> {
    match observed {
        Some(value) => Ok(value),
        None => Err(missing),
    }
}

// Rule — Start requires a Draft Launch; no other state is startable.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_startable_result(draft, refusal, r)))]
pub fn require_launch_draft<E>(draft: bool, refusal: E) -> Result<(), E> {
    if draft {
        Ok(())
    } else {
        Err(refusal)
    }
}

// Rule — Start preserves recorded consent, requires new review when absent, and refuses replacement or missing publisher review distinctly.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_start_consent_mapping_result(decision, missing, replacement, r)))]
pub fn launch_start_consent_mapping<E>(
    decision: StartConsent,
    missing: E,
    replacement: E,
) -> Result<bool, E> {
    match decision {
        StartConsent::RequireReview => Ok(false),
        StartConsent::UseRecorded => Ok(true),
        StartConsent::RefuseMissingPublisherReview => Err(missing),
        StartConsent::RefuseReplacement => Err(replacement),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FrozenProfileObservation<'a> {
    pub id: &'a str,
    pub revision: u32,
    pub digest: &'a str,
    pub computed_digest: Option<&'a str>,
}

// Rule — The immutable revision and every ordered profile ID, revision and content digest must match.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures frozen_launch_inputs_result(revision, expected_revision, expected, observed, corrupt, r)))]
pub fn frozen_launch_inputs<E>(
    revision: &str,
    expected_revision: &str,
    expected: &[(&str, u32)],
    observed: &[FrozenProfileObservation],
    corrupt: E,
) -> Result<(), E> {
    if revision != expected_revision || expected.len() != observed.len() {
        return Err(corrupt);
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= expected.len(), expected.len() == observed.len(), revision@ == expected_revision@,
        forall|j: int| 0 <= j < i ==> frozen_profile_observation(#[trigger] expected@[j], observed@[j]),
        decreases expected.len() - i,
    ))]
    while i < expected.len() {
        let value = &observed[i];
        if expected[i].0 != value.id
            || expected[i].1 != value.revision
            || match value.computed_digest {
                Some(digest) => digest != value.digest,
                None => true,
            }
        {
            return Err(corrupt);
        }
        i += 1;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerResourceOrigin<'a> {
    Manual,
    Lifecycle { valid: bool },
    Profile { matches: bool },
    Trigger { launch: &'a str, valid: bool },
}

// Rule — Created resources bind to this Launch. Reused resources retain valid origins from earlier work.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures worker_resource_origin_result(origin, reused, launch, r)))]
pub fn worker_resource_origin(
    origin: WorkerResourceOrigin<'_>,
    reused: bool,
    launch: &str,
) -> bool {
    match origin {
        WorkerResourceOrigin::Manual => reused,
        WorkerResourceOrigin::Lifecycle { valid } => reused && valid,
        WorkerResourceOrigin::Profile { matches } => reused && matches,
        WorkerResourceOrigin::Trigger {
            launch: source,
            valid,
        } => {
            if reused {
                valid
            } else {
                source == launch
            }
        }
    }
}

// Rule — A retained origin ID is nonblank, fits in 128 UTF-8 bytes and contains no control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures worker_origin_text_result(value, r)))]
pub fn worker_origin_text_allowed(value: &str) -> bool {
    value.as_bytes().len() <= 128
        && value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == !c.is_whitespace()))]
            |c: char| !c.is_whitespace(),
        )
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures r == effect_id_control(c)))]
            |c: char| c <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&c),
        )
}

// Rule — If the origin is Trigger-scoped, it must name the same Trigger as well as an eligible Launch.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures worker_agent_origin_result(origin, reused, trigger, launch, r)))]
pub fn worker_agent_origin(
    origin: Option<(&str, &str)>,
    reused: bool,
    trigger: &str,
    launch: &str,
) -> bool {
    match origin {
        None => reused,
        Some((source_trigger, source_launch)) => {
            source_trigger == trigger
                && if reused {
                    worker_origin_text_allowed(source_launch)
                } else {
                    source_launch == launch
                }
        }
    }
}

// Rule — Ready Agent observations may retain a reused origin; other Agents need a matching Trigger origin and valid Launch identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures worker_ready_agent_origin_result(reused, origin, trigger, r)))]
pub fn worker_ready_agent_origin(
    reused: bool,
    origin: Option<(&str, &str)>,
    trigger: &str,
) -> bool {
    reused
        || match origin {
            Some((source, launch)) => source == trigger && worker_origin_text_allowed(launch),
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildMarkedTurnAction {
    Wait,
    RefuseWaiting,
    Interrupt,
    LiftAndTime,
    Time,
}

// Rule — Stops always refuse waiting commands; non-interrupting stops lift once a turn starts.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_marked_turn_result(waiting, stop, r)))]
pub fn guild_marked_turn_action(waiting: bool, stop: Option<bool>) -> GuildMarkedTurnAction {
    use GuildMarkedTurnAction::*;
    match (waiting, stop) {
        (true, None) => Wait,
        (true, Some(_)) => RefuseWaiting,
        (false, Some(true)) => Interrupt,
        (false, Some(false)) => LiftAndTime,
        (false, None) => Time,
    }
}

// Rule — Ordinary total exhaustion is finalized only once the grant has no unsettled use.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_exhaustion_settlement_result(total, open_use, r)))]
pub fn guild_exhaustion_settlement(total: u32, open_use: bool) -> Option<u32> {
    if open_use {
        None
    } else {
        Some(total)
    }
}

// Rule — Recorded stop refusal wins over a pending handover, which is a retryable unavailability.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_standing_refusal_result(withheld, handover, revoked, unavailable, r)))]
pub fn guild_standing_refusal<E>(
    withheld: bool,
    handover: bool,
    revoked: E,
    unavailable: E,
) -> Result<(), E> {
    if withheld {
        Err(revoked)
    } else if handover {
        Err(unavailable)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentCreationKind<'a> {
    Manual,
    Lifecycle(&'a str),
    WorkspaceProfile,
    Trigger,
}

// Rule — A byte prefix names the retained creation-key namespace only if every byte matches.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures launch_key_prefix_result(value, prefix, r)))]
pub fn launch_key_has_prefix(value: &[u8], prefix: &[u8]) -> bool {
    if prefix.len() > value.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        prefix.len() <= value.len(), i <= prefix.len(),
        forall|j: int| 0 <= j < i ==> #[trigger] value@[j] == prefix@[j],
        decreases prefix.len() - i,
    ))]
    while i < prefix.len() {
        if value[i] != prefix[i] {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — Agent creation keys use the namespace of their origin. A Trigger profile creation retains its distinct namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_creation_namespace_result(kind, key, r)))]
pub fn agent_creation_namespace(kind: AgentCreationKind<'_>, key: &[u8]) -> Option<&'static str> {
    match kind {
        AgentCreationKind::Manual => Some("manual:"),
        AgentCreationKind::Lifecycle(operation) => {
            if worker_origin_text_allowed(operation) {
                Some("lifecycle:")
            } else {
                None
            }
        }
        AgentCreationKind::WorkspaceProfile => Some("workspace-profile:"),
        AgentCreationKind::Trigger => {
            if launch_key_has_prefix(key, b"trigger-profile:") {
                Some("trigger-profile:")
            } else {
                Some("trigger:")
            }
        }
    }
}

// Rule — A derivation that failed cannot authorize reuse; an available key must equal the persisted key byte for byte.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_creation_key_result(expected, stored, r)))]
pub fn agent_creation_key_matches(expected: Option<&str>, stored: &str) -> bool {
    match expected {
        Some(key) => key == stored,
        None => false,
    }
}

// Rule — The retained key must be exactly the selected namespace followed by the derived suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures agent_creation_key_parts_result(stored, namespace, suffix, r)))]
pub fn agent_creation_key_parts_match(
    stored: &[u8],
    namespace: &[u8],
    suffix: Option<&[u8]>,
) -> bool {
    let Some(suffix) = suffix else {
        return false;
    };
    if stored.len() < namespace.len() {
        return false;
    }
    let (prefix, tail) = stored.split_at(namespace.len());
    prefix == namespace && tail == suffix
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FirstMessageCommandEvidence<'a> {
    pub launch: Option<&'a str>,
    pub agent: &'a str,
    pub command: &'a str,
    pub response: Option<&'a str>,
}

// Rule — A first-message command must name the exact Launch, Agent, command and response in its binding.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures worker_message_binding_result(expected, observed, r)))]
pub fn worker_message_binding_matches(
    expected: FirstMessageCommandEvidence,
    observed: FirstMessageCommandEvidence,
) -> bool {
    expected.launch == observed.launch
        && expected.agent == observed.agent
        && expected.command == observed.command
        && expected.response == observed.response
}

// Rule — A persisted command requires a recorded, exactly matching first-message binding.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures worker_required_message_binding_result(expected, observed, r)))]
pub fn worker_required_message_binding(
    expected: FirstMessageCommandEvidence<'_>,
    observed: Option<FirstMessageCommandEvidence<'_>>,
) -> bool {
    match observed {
        Some(binding) => worker_message_binding_matches(expected, binding),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FirstMessageObservation<'a> {
    pub record: &'a FirstMessageRecordView<'a>,
    pub computed_digest: Option<&'a str>,
}

// Rule — A present record must have passed stored-record validation and carry
// the exact origin and any still-retained prompt. Absence is allowed only when
// the publisher erased the prompt or when the published prompt was empty.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures worker_first_message_result(erased, prompt, key, observed, refusal, r)))]
pub fn worker_first_message<E>(
    erased: bool,
    prompt: &str,
    key: &str,
    observed: Option<FirstMessageObservation<'_>>,
    refusal: E,
) -> Result<(), E> {
    match observed {
        None if erased || prompt.is_empty() => Ok(()),
        Some(value)
            if valid_first_message_format(FirstMessageFormat::Record(
                value.record,
                value.computed_digest,
            )) && valid_first_message_shape(&value.record.delivery)
                && value.record.origin_key == key
                && (erased || (!prompt.is_empty() && value.record.text == prompt)) =>
        {
            Ok(())
        }
        _ => Err(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatisticsRowRefusal<'a> {
    ReadyExceedsLaunches,
    DuplicatePlacement,
    DuplicateUnattributed,
    UnknownPlacement(&'a str),
}

// Rule — Validate rows in observation order, preferring counter corruption, duplicate key, then unknown placement.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures statistics_row_result(key, counts, duplicate, known, r)))]
pub fn statistics_row_refusal(
    key: Option<&str>,
    counts: LaunchCounts,
    duplicate: bool,
    known: bool,
) -> Option<StatisticsRowRefusal<'_>> {
    if counts.ready > counts.launches {
        return Some(StatisticsRowRefusal::ReadyExceedsLaunches);
    }
    match key {
        Some(_) if duplicate => Some(StatisticsRowRefusal::DuplicatePlacement),
        Some(id) if !known => Some(StatisticsRowRefusal::UnknownPlacement(id)),
        None if duplicate => Some(StatisticsRowRefusal::DuplicateUnattributed),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatisticsTotalRefusal {
    LaunchOverflow,
    ReadyOverflow,
    CounterDrift,
}

// Verus uses the proof macro from its prelude. Ordinary Rust erases these proof hints.
mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    #[allow(unused_macros)]
    macro_rules! proof_decl {
        ($($tokens:tt)*) => {};
    }
    pub(super) use {proof, proof_decl};
}
#[allow(unused_imports)]
use proof_annotations::*;

// Rule — Sum validated placement counter rows with the persisted overflow precedence, then require the exact retained totals.
// reconcile_statistics checks every stored row with statistics_row_refusal before summing, and supplies zero counts for empty placements.
#[cfg_attr(verus_keep_ghost, verus_spec(
    r => requires forall|i:int| 0 <= i < rows@.len() ==> (#[trigger] rows@[i]).ready <= rows@[i].launches,
    ensures statistics_reconcile_counts_result(expected, rows, r),
))]
pub fn statistics_reconcile_counts(
    expected: LaunchCounts,
    rows: &[LaunchCounts],
) -> Result<(), StatisticsTotalRefusal> {
    let mut total = LaunchCounts {
        launches: 0,
        ready: 0,
    };
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= rows.len(),
        statistics_prefix_counts(rows@, i as nat) == (total.launches as int, total.ready as int),
        forall|j:int| 0 <= j < rows@.len() ==> (#[trigger] rows@[j]).ready <= rows@[j].launches,
        forall|j:nat| j <= i ==> #[trigger] statistics_prefix_fits(rows@, j),
        decreases rows.len() - i,
    ))]
    while i < rows.len() {
        proof! {
            assert(statistics_prefix_counts(rows@, (i+1) as nat) == (
                total.launches as int + rows@[i as int].launches as int,
                total.ready as int + rows@[i as int].ready as int,
            ));
        }
        match add_launch_counts(total, rows[i]) {
            Ok(sum) => total = sum,
            Err(CountOverflow::Launches) => {
                proof! {
                    let n = (i+1) as nat;
                    assert(statistics_first_overflow(rows@, n));
                    assert forall|j:nat| #[trigger] statistics_first_overflow(rows@,j) implies j == n by {
                        if j < n { assert(statistics_prefix_fits(rows@,j)); }
                        if j > n { assert(statistics_prefix_fits(rows@,n)); }
                    }
                    assert(statistics_prefix_counts(rows@, (i+1) as nat).0 > u64::MAX);
                    assert(exists|j:nat| statistics_first_overflow(rows@,j) && statistics_prefix_counts(rows@,j).0 > u64::MAX);
                }
                return Err(StatisticsTotalRefusal::LaunchOverflow);
            }
            Err(CountOverflow::ReadyAgents) => {
                proof! {
                    let n = (i+1) as nat;
                    assert(statistics_first_overflow(rows@, n));
                    assert forall|j:nat| #[trigger] statistics_first_overflow(rows@,j) implies j == n by {
                        if j < n { assert(statistics_prefix_fits(rows@,j)); }
                        if j > n { assert(statistics_prefix_fits(rows@,n)); }
                    }
                    assert(statistics_prefix_counts(rows@, (i+1) as nat).0 <= u64::MAX);
                    assert(statistics_prefix_counts(rows@, (i+1) as nat).1 > u64::MAX);
                    assert(exists|j:nat| statistics_first_overflow(rows@,j) && statistics_prefix_counts(rows@,j).0 <= u64::MAX && statistics_prefix_counts(rows@,j).1 > u64::MAX);
                }
                return Err(StatisticsTotalRefusal::ReadyOverflow);
            }
        }
        i += 1;
    }
    proof! {
        assert(forall|j: nat| !(#[trigger] statistics_first_overflow(rows@, j)));
    }
    if total.launches != expected.launches || total.ready != expected.ready {
        Err(StatisticsTotalRefusal::CounterDrift)
    } else {
        Ok(())
    }
}

// Rule — Metadata may omit requested services, but every returned row must have valid, unique guidance for an exact requested service.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures connection_metadata_rows_result(requested, rows, r)))]
pub fn connection_metadata_rows_valid(requested: &[&str], rows: &[(&str, bool)]) -> bool {
    if rows.len() > requested.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        rows.len() <= requested.len(), i <= rows.len(),
        forall|j:int| 0 <= j < i ==> #[trigger] connection_metadata_row(requested@, rows@, j),
        decreases rows.len() - i,
    ))]
    while i < rows.len() {
        let (service, valid) = rows[i];
        if !valid {
            proof! {
                assert(!connection_metadata_row(requested@, rows@, i as int));
                assert(exists|k:int| 0 <= k < rows@.len() && !(#[trigger] connection_metadata_row(requested@, rows@, k)));
            }
            return false;
        }
        let mut found = false;
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            rows.len() <= requested.len(), i < rows.len(), j <= requested.len(),
            service@ == rows@[i as int].0@, valid && rows@[i as int].1,
            forall|k:int| 0 <= k < i ==> #[trigger] connection_metadata_row(requested@, rows@, k),
            found == (exists|k:int| 0 <= k < j && #[trigger] requested@[k]@ == service@),
            decreases requested.len() - j,
        ))]
        while j < requested.len() {
            if requested[j] == service {
                found = true;
            }
            j += 1;
        }
        if !found {
            proof! {
                assert(!connection_metadata_row(requested@, rows@, i as int));
                assert(exists|k:int| 0 <= k < rows@.len() && !(#[trigger] connection_metadata_row(requested@, rows@, k)));
            }
            return false;
        }
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            rows.len() <= requested.len(), i < rows.len(), j <= i,
            service@ == rows@[i as int].0@, valid && rows@[i as int].1,
            exists|k:int| 0 <= k < requested@.len() && #[trigger] requested@[k]@ == service@,
            forall|k:int| 0 <= k < i ==> #[trigger] connection_metadata_row(requested@, rows@, k),
            forall|k:int| 0 <= k < j ==> (#[trigger] rows@[k]).0@ != service@,
            decreases i - j,
        ))]
        while j < i {
            if rows[j].0 == service {
                proof! {
                    assert(rows@[j as int].0@ == rows@[i as int].0@);
                    assert(!connection_metadata_row(requested@, rows@, i as int));
                    assert(exists|k:int| 0 <= k < rows@.len() && !(#[trigger] connection_metadata_row(requested@, rows@, k)));
                }
                return false;
            }
            j += 1;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HandoffProviderObservation<State, Error> {
    State(State),
    Missing,
    Refused,
    Dependency(Error),
}

// Rule — A missing or refused provider handoff is Failed; an actual provider state or dependency refusal is returned intact.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures handoff_provider_result(observed, failed, r)))]
pub fn handoff_provider_state<State, Error>(
    observed: HandoffProviderObservation<State, Error>,
    failed: State,
) -> Result<State, Error> {
    match observed {
        HandoffProviderObservation::State(state) => Ok(state),
        HandoffProviderObservation::Missing | HandoffProviderObservation::Refused => Ok(failed),
        HandoffProviderObservation::Dependency(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuildRunStart<Time> {
    Allowed,
    DailyLimit(Time),
    NotCovered,
    Expired,
    TotalLimit,
}

// Rule — Daily exhaustion preserves the next UTC retry time; permanent refusals keep their distinct stored codes.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_run_start_result(state, r)))]
pub fn guild_run_start<Time>(state: GuildRunStart<Time>) -> Result<Option<Time>, &'static str> {
    match state {
        GuildRunStart::Allowed => Ok(None),
        GuildRunStart::DailyLimit(retry_at) => Ok(Some(retry_at)),
        GuildRunStart::NotCovered => Err("guild_launch_grant_mismatch"),
        GuildRunStart::Expired => Err("guild_launch_grant_expired"),
        GuildRunStart::TotalLimit => Err("guild_launch_total_limit_reached"),
    }
}

// Rule — An owner-scoped Launch snapshot must carry both the requested Launch ID and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures owned_launch_snapshot_result(id, owner, observed_id, observed_owner, r)))]
pub fn owned_launch_snapshot(
    id: &str,
    owner: &str,
    observed_id: &str,
    observed_owner: &str,
) -> bool {
    id == observed_id && owner == observed_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStoppedCause {
    Withdrawn,
    ApprovalOverdue,
    Unreachable,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildStoppedRun {
    Silent,
    Waiting,
    GiveBack(&'static str),
    Interrupted,
}

// Rule — A withdrawn workspace receives no result unless it was itself stopped. Explicit stop reasons have priority over grant ending.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_stopped_run_result(cause, halted, grant_ended, r)))]
pub fn guild_stopped_run(
    cause: GuildStoppedCause,
    halted: bool,
    grant_ended: bool,
) -> GuildStoppedRun {
    use GuildStoppedCause::*;
    match cause {
        Withdrawn if halted => GuildStoppedRun::GiveBack("workspace_stopped"),
        Withdrawn => GuildStoppedRun::Silent,
        ApprovalOverdue => GuildStoppedRun::Waiting,
        Unreachable => GuildStoppedRun::GiveBack("unreachable"),
        Other if grant_ended => GuildStoppedRun::GiveBack("grant_ended"),
        Other => GuildStoppedRun::Interrupted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DiscoveredWorkspaceTarget<'a> {
    pub owner: &'a str,
    pub sandbox: Option<&'a str>,
    pub profile_id: &'a str,
    pub revision: u32,
}

// Rule — A discovered Workspace must belong to the target owner and Sandbox, have the requested profile revision, and remain present.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures discovered_workspace_target_result(expected, observed, status, r)))]
pub fn discovered_workspace_target(
    expected: DiscoveredWorkspaceTarget,
    observed: DiscoveredWorkspaceTarget,
    status: WorkspaceStatus,
) -> bool {
    !matches!(status, WorkspaceStatus::Removed)
        && expected.owner == observed.owner
        && expected.sandbox == observed.sandbox
        && expected.profile_id == observed.profile_id
        && expected.revision == observed.revision
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildTurnSettlement<'a> {
    Finished,
    Failed { code: &'a str, again: bool },
    GivenBack { why: &'a str, counts: bool },
}

// Rule — A rejected task is permanent; otherwise a stopped workspace or unstarted stop prevails over its returned reason.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_refused_run_result(refused, halted, unstarted, fallback, r)))]
pub fn guild_refused_run<'a>(
    refused: &str,
    halted: bool,
    unstarted: bool,
    fallback: (&'a str, bool),
) -> GuildTurnSettlement<'a> {
    if refused == "guild_launch_task_rejected" {
        GuildTurnSettlement::Failed {
            code: "task_rejected",
            again: false,
        }
    } else if halted {
        GuildTurnSettlement::GivenBack {
            why: "workspace_stopped",
            counts: false,
        }
    } else if unstarted {
        GuildTurnSettlement::GivenBack {
            why: "not_started",
            counts: false,
        }
    } else {
        GuildTurnSettlement::GivenBack {
            why: fallback.0,
            counts: fallback.1,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuildEndedOutcome<'a> {
    Completed {
        answer_usable: bool,
    },
    Failed {
        needs_person: bool,
        revoked: bool,
        budget_unavailable: bool,
        word: Option<&'a str>,
    },
    Interrupted,
}

// Rule — Completed work with a usable answer is done. A missing answer or interrupt never repeats; person-action and revocation stop retries, and transient budget observations remain private.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_ended_run_result(outcome, r)))]
pub fn guild_ended_run(outcome: GuildEndedOutcome<'_>) -> GuildTurnSettlement<'_> {
    match outcome {
        GuildEndedOutcome::Completed {
            answer_usable: true,
        } => GuildTurnSettlement::Finished,
        GuildEndedOutcome::Completed {
            answer_usable: false,
        } => GuildTurnSettlement::Failed {
            code: "output_incomplete",
            again: false,
        },
        GuildEndedOutcome::Interrupted => GuildTurnSettlement::Failed {
            code: "interrupted",
            again: false,
        },
        GuildEndedOutcome::Failed {
            needs_person,
            revoked,
            budget_unavailable,
            word,
        } => {
            let code = if needs_person {
                "needs_person"
            } else if budget_unavailable {
                "turn_failed"
            } else {
                word.unwrap_or("turn_failed")
            };
            GuildTurnSettlement::Failed {
                code,
                again: !needs_person && !revoked,
            }
        }
    }
}

// Rule — Observe duplicate stored keys and known placements by scanning equal-key groups.
// The caller sorts (key, original row index), with definition entries (None index) first.
#[cfg_attr(verus_keep_ghost, verus_spec(
    r => requires statistics_keys_grouped(entries@),
    ensures statistics_key_observations_result(entries, r),
))]
pub fn statistics_key_observations(entries: &[(Option<&str>, Option<usize>)]) -> Vec<(bool, bool)> {
    let mut observations: Vec<(bool, bool)> = Vec::new();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= entries.len(),
        observations@.len() == i,
        statistics_keys_grouped(entries@),
        forall|j:int| 0 <= j < i ==> statistics_key_observation(entries@, j, #[trigger] observations@[j]),
        decreases entries.len() - i,
    ))]
    while i < entries.len() {
        let mut flags = (false, false);
        if i > 0 {
            let same = match (entries[i - 1].0, entries[i].0) {
                (Some(left), Some(right)) => left == right,
                (None, None) => true,
                _ => false,
            };
            if same {
                let previous = observations[i - 1];
                let placement = entries[i - 1].1.is_none();
                flags = (previous.0 || !placement, previous.1 || placement);
            }
            proof! {
                let position = i as int;
                let previous = position - 1;
                assert(same == (statistics_key_view(entries@[previous].0) == statistics_key_view(entries@[position].0)));
                assert forall|j:int| 0 <= j < previous implies
                    (statistics_key_view(entries@[j].0) == statistics_key_view(entries@[position].0))
                    == (same && statistics_key_view(entries@[j].0) == statistics_key_view(entries@[previous].0)) by {
                    if statistics_key_view(entries@[j].0) == statistics_key_view(entries@[position].0) {
                        assert(statistics_keys_grouped(entries@));
                        assert(statistics_key_view(entries@[j].0) == statistics_key_view(entries@[previous].0));
                    }
                }
                assert(statistics_key_observation(entries@, previous, observations@[previous]));
                assert(statistics_key_observation(entries@, position, flags));
            }
        }
        proof! {
            if i == 0 {
                assert(statistics_key_observation(entries@, 0, flags));
            }
        }
        observations.push(flags);
        i += 1;
    }
    observations
}

// Rule — An unsettled use blocks the ending of only the exact grant it names.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_open_use_binding_result(grant, observed, r)))]
pub fn guild_open_use_binding(grant: &str, observed: Option<&str>) -> bool {
    match observed {
        Some(id) => id == grant,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildApprovalWait<'a> {
    Record,
    Resume(&'a str),
    Check(&'a str),
    Ignore,
}

// Rule — Track the approval wait for its exact begun turn and preserve the recorded wait instant.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_approval_wait_result(turn, awaiting, since, r)))]
pub fn guild_approval_wait(
    turn: Option<u64>,
    awaiting: Option<u64>,
    since: Option<&str>,
) -> GuildApprovalWait<'_> {
    let waiting = turn.is_some() && awaiting == turn;
    match (waiting, since) {
        (true, None) => GuildApprovalWait::Record,
        (false, Some(since)) => GuildApprovalWait::Resume(since),
        (true, Some(since)) => GuildApprovalWait::Check(since),
        (false, None) => GuildApprovalWait::Ignore,
    }
}

// Rule — A reversed clock is treated as zero elapsed seconds; the time limit is inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures guild_approval_overdue_result(now, since, limit, r)))]
pub fn guild_approval_overdue(now: u64, since: u64, limit: u64) -> bool {
    now.saturating_sub(since) >= limit
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidCredentialSource {
    Personal,
    OrganizationAllowed,
    Unspecified,
    OrganizationDenied,
}

// Rule — Denied sources rank last; among allowed sources prefer active, then personal, then organization, then unspecified.
#[cfg_attr(verus_keep_ghost, verus_spec(rank => ensures nyxid_service_rank_result(source, active, rank)))]
pub fn nyxid_service_rank(source: NyxidCredentialSource, active: bool) -> u8 {
    use NyxidCredentialSource::*;
    let priority = match source {
        Personal => 0,
        OrganizationAllowed => 1,
        Unspecified => 2,
        OrganizationDenied => return 6,
    };
    if active {
        priority
    } else {
        priority + 3
    }
}

// Rule — A listing is usable through one thousand rows inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures nyxid_user_service_rows_result(rows, r)))]
pub fn nyxid_user_service_rows_allowed(rows: usize) -> bool {
    rows <= 1000
}

// Rule — Match the entire supplied endpoint byte prefix in order.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures nyxid_path_prefix_result(bytes, prefix, r)))]
pub fn nyxid_path_prefix(bytes: &[u8], prefix: &[u8]) -> bool {
    if bytes.len() < prefix.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes.len() >= prefix.len(), index <= prefix.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] == prefix@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if bytes[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Only GET may repeat, and only for the two exact collection paths or a single nonempty credential path segment.
#[allow(
    clippy::byte_char_slices,
    reason = "Verus exposes the credential path prefix as literal scalar bytes to external clients"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures nyxid_retry_endpoint_result(get, path, r)))]
pub fn nyxid_retry_endpoint(get: bool, path: &[u8]) -> Option<&'static str> {
    if !get {
        return None;
    }
    let services: &[u8] = b"/api/v1/user-services";
    if path.len() == services.len() && nyxid_path_prefix(path, services) {
        return Some("user_services");
    }
    let readiness: &[u8] = b"/api/v1/assistant/readiness";
    if path.len() == readiness.len() && nyxid_path_prefix(path, readiness) {
        return Some("readiness");
    }
    let keys: &[u8] = &[
        b'/', b'a', b'p', b'i', b'/', b'v', b'1', b'/', b'k', b'e', b'y', b's', b'/',
    ];
    if path.len() <= keys.len() || !nyxid_path_prefix(path, keys) {
        return None;
    }
    let mut index = keys.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            get,
            !(path@ =~= b"/api/v1/user-services"@),
            !(path@ =~= b"/api/v1/assistant/readiness"@),
            keys@ =~= seq![b'/', b'a', b'p', b'i', b'/', b'v', b'1', b'/', b'k', b'e', b'y', b's', b'/'],
            path.len() > keys.len(),
            keys.len() <= index <= path.len(),
            forall|i: int| 0 <= i < keys.len() ==> #[trigger] path@[i] == keys@[i],
            forall|i: int| keys.len() <= i < index ==> #[trigger] path@[i] != b'/',
        decreases path.len() - index,
    ))]
    while index < path.len() {
        if path[index] == b'/' {
            return None;
        }
        index += 1;
    }
    Some("credential")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidHttpStatus {
    Success,
    NotFound,
    Unavailable,
    Refused,
}

// Rule — A 404 is a missing credential only for a read that opted into that mapping.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_http_status_result(status, missing_is_not_found, result)))]
pub fn nyxid_http_status(status: u16, missing_is_not_found: bool) -> NyxidHttpStatus {
    if matches!(status, 200..=299) {
        NyxidHttpStatus::Success
    } else if missing_is_not_found && status == 404 {
        NyxidHttpStatus::NotFound
    } else if matches!(status, 500..=599 | 408 | 425 | 429) {
        NyxidHttpStatus::Unavailable
    } else {
        NyxidHttpStatus::Refused
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct NyxidCredentialObservation<'a> {
    pub id: &'a str,
    pub slug: &'a str,
    pub source: NyxidCredentialSource,
    pub active: bool,
    pub missing: bool,
    pub connected: bool,
    pub status: &'a str,
    pub connection_status: Option<&'a str>,
    pub node_id: Option<&'a str>,
    pub node_status: Option<&'a str>,
    pub credential_type: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidCredentialDecision {
    Malformed,
    Unknown,
    Inactive,
    Missing,
    Satisfied,
    ReadGitHub,
}

// Rule — Bind the exact key and catalog slug before using live credential, node, or GitHub evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_credential_result(id, slug, github, value, result)))]
pub fn nyxid_credential_decision(
    id: &str,
    slug: &str,
    github: bool,
    value: NyxidCredentialObservation<'_>,
) -> NyxidCredentialDecision {
    use NyxidCredentialDecision::*;

    if value.id != id || value.slug != slug {
        return Malformed;
    }
    if matches!(value.source, NyxidCredentialSource::OrganizationDenied) {
        return Unknown;
    }
    if !value.active {
        return Inactive;
    }
    if value.missing
        || !value.connected
        || value.status == "pending_auth"
        || value.status == "expired"
        || value.status == "revoked"
        || value.status == "failed"
        || value.status == "refresh_failed"
        || value.connection_status == Some("expired")
        || value.connection_status == Some("revoked")
        || value.connection_status == Some("pending_auth")
    {
        return Missing;
    }
    if value.status != "active" {
        return Unknown;
    }
    if let Some(node) = value.node_id {
        if !node.is_empty() {
            if value.node_status == Some("online") {
                return Satisfied;
            }
            if value.node_status == Some("offline")
                || value.node_status == Some("stale")
                || value.node_status == Some("disconnected")
                || value.node_status == Some("draining")
            {
                return Inactive;
            }
            return Unknown;
        }
    }
    if value.credential_type == Some("node_managed") {
        return Missing;
    }
    if github {
        ReadGitHub
    } else {
        Satisfied
    }
}

// Rule — Require the exact readiness revision and a singleton row for the requested capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_readiness_row_result(revision, slug, rows, result)))]
pub fn nyxid_readiness_row<'a>(
    revision: &str,
    slug: &str,
    rows: &[(&str, &'a str)],
) -> Option<&'a str> {
    if revision != "nyxid-assistant-readiness.v1" {
        return None;
    }
    let mut found = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= rows.len(),
        revision@ == "nyxid-assistant-readiness.v1"@,
        (found is None) == (forall|j:int| 0 <= j < i ==> (#[trigger] rows@[j]).0@ != slug@),
        found is Some ==> exists|j:int| nyxid_readiness_single(slug,rows@,i as int,j) && found == Some(rows@[j].1),
        decreases rows.len() - i,
    ))]
    while i < rows.len() {
        let (id, state) = rows[i];
        if id == slug {
            if found.is_some() {
                proof! {
                    let prior = choose|j:int| nyxid_readiness_single(slug,rows@,i as int,j) && found == Some(rows@[j].1);
                    assert forall|j:int| 0 <= j < rows@.len() implies
                        !nyxid_readiness_single(slug,rows@,rows@.len() as int,j) by {
                        if j == i { assert(rows@[prior].0@ == slug@); }
                        else { assert(rows@[i as int].0@ == slug@); }
                    }
                }
                return None;
            }
            found = Some(state);
            proof! {
                assert(nyxid_readiness_single(slug,rows@,(i+1) as int,i as int));
                assert(exists|j:int| nyxid_readiness_single(slug,rows@,(i+1) as int,j) && found == Some(rows@[j].1));
            }
        }
        proof! {
            if id@ != slug@ && found is Some {
                let prior = choose|j:int| nyxid_readiness_single(slug,rows@,i as int,j) && found == Some(rows@[j].1);
                assert(nyxid_readiness_single(slug,rows@,(i+1) as int,prior));
                assert(exists|j:int| nyxid_readiness_single(slug,rows@,(i+1) as int,j) && found == Some(rows@[j].1));
            }
        }
        i += 1;
    }
    found
}

// Rule — Only a connected readiness row satisfies a GitHub requirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_readiness_state_result(state, result)))]
pub fn nyxid_readiness_state(state: &str) -> NyxidCredentialDecision {
    if state == "connected" {
        NyxidCredentialDecision::Satisfied
    } else if state == "connecting"
        || state == "disconnected"
        || state == "expired"
        || state == "revoked"
        || state == "verifying"
    {
        NyxidCredentialDecision::Missing
    } else {
        NyxidCredentialDecision::Unknown
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct NyxidServiceRowView<'a> {
    pub id: &'a str,
    pub slug: &'a str,
    pub rank: u8,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidServiceSelection {
    NoMatch,
    AmbiguousExactId,
    Selected(usize),
}

// Rule — Exact IDs outrank every slug match. Resolve slug matches by rank, ID bytes, then source order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_select_service_result(service, rows, result)))]
pub fn nyxid_select_service(
    service: &str,
    rows: &[NyxidServiceRowView<'_>],
) -> NyxidServiceSelection {
    let mut exact = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= rows.len(),
        exact is None ==> forall|j:int| 0 <= j < i ==> (#[trigger] rows@[j]).id@ != service@,
        exact is Some ==> nyxid_exact_single(service, rows@, i as int, exact->0 as int),
        decreases rows.len() - i,
    ))]
    while i < rows.len() {
        if rows[i].id == service {
            if exact.is_some() {
                proof! {
                    let previous = exact->0 as int;
                    assert(0 <= previous < i && rows@[previous].id@ == service@);
                    assert(rows@[i as int].id@ == service@);
                    assert(exists|j:int,k:int| 0 <= j < k < rows@.len()
                        && (#[trigger] rows@[j]).id@ == service@ && (#[trigger] rows@[k]).id@ == service@);
                }
                return NyxidServiceSelection::AmbiguousExactId;
            }
            exact = Some(i);
        }
        proof! {
            if exact is Some {
                assert(nyxid_exact_single(service, rows@, (i + 1) as int, exact->0 as int));
            }
        }
        i += 1;
    }
    proof! {
        assert forall|j:int,k:int| 0 <= j < k < rows@.len() implies
            (#[trigger] rows@[j]).id@ != service@ || (#[trigger] rows@[k]).id@ != service@ by {
            if exact is Some {
                let found = exact->0 as int;
                if j == found { assert(k != found); }
            }
        }
    }
    if let Some(index) = exact {
        return NyxidServiceSelection::Selected(index);
    }

    let mut best: Option<usize> = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= rows.len(),
        forall|j:int| 0 <= j < rows@.len() ==> (#[trigger] rows@[j]).id@ != service@,
        best is None ==> forall|j:int| 0 <= j < i ==> (#[trigger] rows@[j]).slug@ != service@,
        best is Some ==> nyxid_best_slug(service, rows@, i as int, best->0 as int),
        decreases rows.len() - i,
    ))]
    while i < rows.len() {
        let row = rows[i];
        if row.slug == service {
            let replace = match best {
                None => true,
                Some(index) => {
                    let previous = rows[index];
                    let id = row.id.as_bytes();
                    let prior_id = previous.id.as_bytes();
                    row.rank < previous.rank
                        || (row.rank == previous.rank
                            && id != prior_id
                            && discovery_bytes_less(id, prior_id))
                }
            };
            proof! {
                let new_index = i as int;
                if best is Some {
                    let old_index = best->0 as int;
                    if row.id.spec_bytes() =~= rows@[old_index].id.spec_bytes() {
                        nyxid_lex_order(row.id.spec_bytes(),row.id.spec_bytes(),row.id.spec_bytes());
                    }
                    assert(replace == nyxid_row_precedes(rows@[new_index], rows@[old_index]));
                    if replace {
                        nyxid_slug_replacement(service, rows@, new_index, old_index);
                    } else {
                        assert(nyxid_best_slug(service, rows@, new_index + 1, old_index));
                    }
                } else {
                    nyxid_lex_order(row.id.spec_bytes(),row.id.spec_bytes(),row.id.spec_bytes());
                    assert(nyxid_best_slug(service, rows@, new_index + 1, new_index));
                }
            }
            if replace {
                best = Some(i);
            }
        }
        proof! {
            if row.slug@ != service@ && best is Some {
                assert(nyxid_best_slug(service, rows@, (i + 1) as int, best->0 as int));
            }
        }
        i += 1;
    }
    match best {
        Some(index) => NyxidServiceSelection::Selected(index),
        None => NyxidServiceSelection::NoMatch,
    }
}

// Rule — A canonical catalog identifier can name exactly one observed service row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_select_catalog_result(id, rows, result)))]
pub fn nyxid_select_catalog_service(id: &str, rows: &[Option<&str>]) -> Option<usize> {
    let mut selected = None;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= rows.len(),
        selected is None ==> forall|j:int| 0 <= j < i ==> !nyxid_optional_text(#[trigger] rows@[j],id),
        selected is Some ==> nyxid_catalog_single(id,rows@,i as int,selected->0 as int),
        decreases rows.len() - i,
    ))]
    while i < rows.len() {
        if let Some(value) = rows[i] {
            if value == id {
                if selected.is_some() {
                    proof! {
                        let previous = selected->0 as int;
                        assert(nyxid_catalog_single(id,rows@,i as int,previous));
                        assert forall|j:int| 0 <= j < rows@.len() implies !(#[trigger] nyxid_catalog_single(id,rows@,rows@.len() as int,j)) by {
                            if j == i { assert(nyxid_optional_text(rows@[previous],id)); }
                            else { assert(nyxid_optional_text(rows@[i as int],id)); }
                        }
                    }
                    return None;
                }
                selected = Some(i);
            }
        }
        proof! {
            if selected is Some {
                assert(nyxid_catalog_single(id,rows@,(i + 1) as int,selected->0 as int));
            }
        }
        i += 1;
    }
    proof! {
        if selected is Some {
            assert(exists|j:int| #[trigger] nyxid_catalog_single(id,rows@,rows@.len() as int,j));
        }
        assert forall|j:usize| (selected == Some(j)) ==
            (#[trigger] nyxid_catalog_single(id,rows@,rows@.len() as int,j as int)) by {
            if nyxid_catalog_single(id,rows@,rows@.len() as int,j as int) {
                if selected is Some {
                    let previous = selected->0 as int;
                    if j != previous {
                        assert(nyxid_optional_text(rows@[previous],id));
                    }
                }
            }
        }
    }
    selected
}

// Rule — A slug alias belongs to a catalog service only when its canonical ID is present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_has_catalog_slug_result(catalog_id_present, catalog_slug, service, result)))]
pub fn nyxid_has_catalog_slug(
    catalog_id_present: bool,
    catalog_slug: Option<&str>,
    service: &str,
) -> bool {
    catalog_id_present && catalog_slug == Some(service)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidRequirement {
    Satisfied,
    Inactive,
    Missing,
    Unknown,
}

// Rule — A denied source or unset activity is unknown, and explicit activity decides allowed rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_row_requirement_result(source, active, result)))]
pub fn nyxid_row_requirement_state(
    source: NyxidCredentialSource,
    active: Option<bool>,
) -> NyxidRequirement {
    if matches!(source, NyxidCredentialSource::OrganizationDenied) {
        return NyxidRequirement::Unknown;
    }
    match active {
        Some(true) => NyxidRequirement::Satisfied,
        Some(false) => NyxidRequirement::Inactive,
        None => NyxidRequirement::Unknown,
    }
}

// Rule — No binding means missing; an ambiguous exact ID is unknown and has no authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_listing_requirement_result(selection, selected, result)))]
pub fn nyxid_listing_requirement_state(
    selection: NyxidServiceSelection,
    selected: Option<NyxidRequirement>,
) -> NyxidRequirement {
    match selection {
        NyxidServiceSelection::NoMatch => NyxidRequirement::Missing,
        NyxidServiceSelection::AmbiguousExactId => NyxidRequirement::Unknown,
        NyxidServiceSelection::Selected(_) => selected.unwrap_or(NyxidRequirement::Unknown),
    }
}

// Rule — Keep every exact ID in source order, or every exact slug when no ID matches.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_matching_services_result(service, rows, result)))]
pub fn nyxid_matching_service_indices(service: &str, rows: &[(&str, &str)]) -> Vec<usize> {
    let mut exact = Vec::new();
    let mut slug = Vec::new();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= rows.len(),
        nyxid_match_indices(service, rows@, i as int, true, exact@),
        nyxid_match_indices(service, rows@, i as int, false, slug@),
        decreases rows.len() - i,
    ))]
    while i < rows.len() {
        proof_decl! { let ghost before_exact = exact@; }
        proof_decl! { let ghost before_slug = slug@; }
        if rows[i].0 == service {
            exact.push(i);
        }
        if rows[i].1 == service {
            slug.push(i);
        }
        proof! {
            nyxid_match_indices_extend(service,rows@,i as int,true,before_exact,exact@);
            nyxid_match_indices_extend(service,rows@,i as int,false,before_slug,slug@);
        }
        i += 1;
    }
    if exact.is_empty() {
        proof! {
            assert forall|j:int| 0 <= j < rows@.len() implies (#[trigger] rows@[j]).0@ != service@ by {
                if rows@[j].0@ == service@ {
                    assert(exists|k:int| 0 <= k < exact@.len() && #[trigger] exact@[k] as int == j);
                }
            }
        }
        slug
    } else {
        proof! {
            assert(0 <= exact@[0] < rows@.len());
            assert(rows@[exact@[0] as int].0@ == service@);
            assert(exists|j:int| 0 <= j < rows@.len() && (#[trigger] rows@[j]).0@ == service@);
        }
        exact
    }
}

// Rule — Only an explicitly denied organization is disallowed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_source_allowed_result(source, result)))]
pub fn nyxid_source_allowed(source: NyxidCredentialSource) -> bool {
    !matches!(source, NyxidCredentialSource::OrganizationDenied)
}

// Rule — Connect tokens carry the exact provider label and 64 ASCII hexadecimal bytes.
#[allow(
    clippy::byte_char_slices,
    reason = "Verus exposes each literal prefix byte to the client contract"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_connect_token_result(value, result)))]
pub fn nyxid_valid_connect_token(value: &[u8]) -> bool {
    let prefix: &[u8] = &[b'n', b'y', b'x', b'_', b'c', b'l', b'k', b'_'];
    if value.len() != 72 || !nyxid_path_prefix(value, prefix) {
        return false;
    }
    let mut i = 8;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        value.len() == 72, 8 <= i <= value.len(),
        prefix@ =~= seq![b'n', b'y', b'x', b'_', b'c', b'l', b'k', b'_'],
        forall|j:int| 0 <= j < 8 ==> #[trigger] value@[j] == prefix@[j],
        forall|j:int| 8 <= j < i ==> hex_byte(#[trigger] value@[j]),
        decreases value.len() - i,
    ))]
    while i < value.len() {
        if !value[i].is_ascii_hexdigit() {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — A connect link uses exactly two path segments and names an exact provider token.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_connect_segments_result(segments, result)))]
pub fn nyxid_valid_connect_segments(segments: &[&[u8]]) -> bool {
    segments.len() == 2 && segments[0] == b"connect" && nyxid_valid_connect_token(segments[1])
}

// Rule — A provider ID is nonempty, at most 256 UTF-8 bytes, trimmed, and free of Unicode controls.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_provider_id_result(values, bytes, result)))]
pub fn nyxid_valid_provider_id(values: &[char], bytes: usize) -> bool {
    if values.is_empty() || bytes == 0 || bytes > 256 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= values.len(), 0 < bytes <= 256, values.len() > 0,
        forall|j:int| 0 <= j < i ==> #[trigger] nyxid_id_scalar(values@,j),
        decreases values.len() - i,
    ))]
    while i < values.len() {
        let scalar = values[i] as u32;
        if matches!(scalar, 0..=31 | 127..=159)
            || ((i == 0 || i == values.len() - 1)
                && matches!(scalar, 0x09..=0x0d | 0x20 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000))
        {
            proof! {
                assert(!nyxid_id_scalar(values@,i as int));
                assert(exists|j:int| 0 <= j < values@.len() && !(#[trigger] nyxid_id_scalar(values@,j)));
            }
            return false;
        }
        i += 1;
    }
    true
}

// Rule — Connected evidence must identify a real provider ID and a nonblank service slug.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_connected_service_result(id, bytes, slug, result)))]
pub fn nyxid_connected_service_valid(id: &[char], bytes: usize, slug: &[char]) -> bool {
    !slug.is_empty() && launch_nonblank(slug) && nyxid_valid_provider_id(id, bytes)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct NyxidBrowserOrigin<'a> {
    pub scheme: &'a str,
    pub has_host: bool,
    pub username: &'a str,
    pub has_password: bool,
    pub path: &'a str,
    pub has_query: bool,
    pub has_fragment: bool,
    pub serialized: &'a str,
}

// Rule — Accept only the exact canonical HTTPS origin, without credentials or any suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_browser_origin_result(input, observed, result)))]
pub fn nyxid_valid_browser_origin(input: &str, observed: NyxidBrowserOrigin<'_>) -> bool {
    observed.scheme == "https"
        && observed.has_host
        && observed.username.is_empty()
        && !observed.has_password
        && observed.path == "/"
        && !observed.has_query
        && !observed.has_fragment
        && observed.serialized == input
}

// Rule — A provider timestamp first needs a nonnegative epoch offset, then valid canonical rendering.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_timestamp_result(millis, canonical_ok, result)))]
pub fn nyxid_timestamp_usable(millis: i64, canonical_ok: bool) -> bool {
    millis >= 0 && canonical_ok
}

// Rule — An over-limit body is malformed; a read failure is unavailable, preserving the supplied errors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_body_failure_result(limit, malformed, unavailable, result)))]
pub fn nyxid_body_failure<E>(limit: bool, malformed: E, unavailable: E) -> E {
    if limit {
        malformed
    } else {
        unavailable
    }
}

// Rule — Only an active route with a supplied, nonempty canonical ID is usable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_catalog_route_result(id, active, result)))]
pub fn nyxid_catalog_route(id: Option<&str>, active: Option<bool>) -> Option<&str> {
    match id {
        Some(id) if !id.is_empty() && active == Some(true) => Some(id),
        _ => None,
    }
}

// Rule — Equal catalog keys are rejected, including duplicates whose rows are otherwise identical.
// Called with sorted borrowed keys, which puts all occurrences of each key in the same run.
#[cfg_attr(verus_keep_ghost, verus_spec(
    result => requires nyxid_catalog_keys_grouped(keys@),
    ensures nyxid_catalog_keys_result(keys, result),
))]
pub fn nyxid_catalog_keys_unique(keys: &[&str]) -> bool {
    let mut i = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        1 <= i,
        keys.len() == 0 ==> i == 1,
        keys.len() > 0 ==> i <= keys.len(),
        nyxid_catalog_keys_grouped(keys@),
        forall|left:int,right:int| 0 <= left < right < i && right < keys@.len()
            ==> #[trigger] keys@[left]@ != #[trigger] keys@[right]@,
        decreases keys.len() - i,
    ))]
    while i < keys.len() {
        if keys[i - 1] == keys[i] {
            proof! {
                assert(exists|left:int,right:int| 0 <= left < right < keys@.len() && keys@[left]@ == keys@[right]@);
            }
            return false;
        }
        proof! {
            assert forall|left:int| 0 <= left < i implies #[trigger] keys@[left]@ != keys@[i as int]@ by {
                if left < i-1 && keys@[left]@ == keys@[i as int]@ {
                    assert(keys@[i as int - 1]@ == keys@[left]@);
                }
            }
        }
        i += 1;
    }
    true
}

// Rule — Require a nonblank, bounded catalog label without control scalars;
// slug inputs must additionally have no leading or trailing whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_catalog_text_result(values, bytes, limit, trimmed, result)))]
pub fn nyxid_catalog_text(values: &[char], bytes: usize, limit: usize, trimmed: bool) -> bool {
    if bytes > limit || values.is_empty() || !launch_nonblank(values) {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= values.len(), bytes <= limit, values.len() > 0,
        launch_text_has_nonblank(values),
        forall|j:int| 0 <= j < i ==> nyxid_catalog_scalar(values@, j, trimmed),
        decreases values.len() - i,
    ))]
    while i < values.len() {
        let scalar = values[i] as u32;
        if matches!(scalar, 0..=31 | 127..=159)
            || (trimmed
                && (i == 0 || i == values.len() - 1)
                && matches!(scalar, 0x09..=0x0d | 0x20 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000))
        {
            proof! {
                assert(!nyxid_catalog_scalar(values@,i as int,trimmed));
                assert(exists|j:int| 0 <= j < values@.len() && !nyxid_catalog_scalar(values@,j,trimmed));
            }
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidCatalogSetup<'a> {
    Repair(&'a str),
    Hosted,
    Manual,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NyxidCatalogGuidance<'a> {
    pub display: Option<&'a str>,
    pub setup: NyxidCatalogSetup<'a>,
}

// Rule — Repair the existing exact binding if one is selected; only active HTTP/SSH catalog
// rows supply new connection guidance. An existing row without a catalog name uses its slug.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_catalog_guidance_result(existing, slug, name, active, kind, result)))]
pub fn nyxid_catalog_guidance<'a>(
    existing: Option<&'a str>,
    slug: &'a str,
    name: Option<&'a str>,
    active: Option<bool>,
    kind: Option<&str>,
) -> NyxidCatalogGuidance<'a> {
    if let Some(id) = existing {
        return NyxidCatalogGuidance {
            display: Some(name.unwrap_or(slug)),
            setup: NyxidCatalogSetup::Repair(id),
        };
    }
    let setup = if active == Some(true) && kind == Some("http") {
        NyxidCatalogSetup::Hosted
    } else if active == Some(true) && kind == Some("ssh") {
        NyxidCatalogSetup::Manual
    } else {
        NyxidCatalogSetup::Unknown
    };
    NyxidCatalogGuidance {
        display: name,
        setup,
    }
}
