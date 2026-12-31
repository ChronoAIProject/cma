//! Pure decisions made from the observations at the operation boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A native claim proves warm creation only with a current attached generation and no cleanup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures warm_path_rule(claimed, cleanup, cleaned, attached, generation, expected, result)))]
pub fn classify_runtime_facts(
    claimed: bool,
    cleanup: bool,
    cleaned: bool,
    attached: bool,
    generation: Option<u64>,
    expected: u64,
) -> &'static str {
    if claimed && !cleanup && !cleaned && attached && generation == Some(expected) {
        "warm"
    } else {
        "unknown"
    }
}

// Rule — Admit the exact persisted create class only if both desktop facts are known.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_class_rule(desktop, machine, result)))]
pub fn lifecycle_class(desktop: Option<bool>, machine: Option<bool>) -> &'static str {
    match (desktop, machine) {
        (Some(desktop), Some(machine)) if desktop || machine => "desktop",
        (Some(false), Some(false)) => "plain",
        _ => "unknown",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementPlan {
    KeepHold,
    Settle {
        input: u64,
        output: u64,
        over_limit: bool,
    },
}

// Rule — Settle exactly the completed matching response's unsigned usage, with refusal after settlement when either bound is exceeded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settlement_rule(status, error_null, model, held_model, input, output, input_bound, output_bound, result)))]
#[allow(clippy::too_many_arguments)]
pub fn settlement_plan(
    status: Option<&str>,
    error_null: bool,
    model: Option<&str>,
    held_model: &str,
    input: Option<u64>,
    output: Option<u64>,
    input_bound: u64,
    output_bound: u64,
) -> SettlementPlan {
    if status != Some("completed") || !error_null || model != Some(held_model) {
        return SettlementPlan::KeepHold;
    }
    match (input, output) {
        (Some(input), Some(output)) => SettlementPlan::Settle {
            input,
            output,
            over_limit: input > input_bound || output > output_bound,
        },
        _ => SettlementPlan::KeepHold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyLimits {
    OwnerOutOfRange,
    VisitorOutOfRange,
    Limits {
        owner: u16,
        visitor: u16,
        retention_seconds: u64,
    },
}

// Rule — Refuse an unrepresentable owner limit first, then visitor limit; retain the exact limits and whole retention days.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures policy_limits_rule(owner, visitor, days, result)))]
pub fn policy_limits(owner: u32, visitor: u32, days: u32) -> PolicyLimits {
    if owner > u16::MAX as u32 {
        return PolicyLimits::OwnerOutOfRange;
    }
    if visitor > u16::MAX as u32 {
        return PolicyLimits::VisitorOutOfRange;
    }
    PolicyLimits::Limits {
        owner: owner as u16,
        visitor: visitor as u16,
        retention_seconds: days as u64 * 86_400,
    }
}

// Rule — Automatic pause starts at the inclusive, saturating end of a known enablement grace interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_grace_rule(enabled, started, now, grace, result)))]
pub fn automatic_pause_grace(
    enabled: bool,
    started: Option<u64>,
    now: Option<u64>,
    grace: u64,
) -> bool {
    match (started, now) {
        (Some(started), Some(now)) => enabled && now >= started.saturating_add(grace),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosedAdmission {
    Proceed,
    Hold,
    Probe,
}

// Rule — Only the exact reserved Agent may proceed with its current token; otherwise grant one new probe after both deadlines and only with permission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closed_admission_rule(sandbox, agent, existing, permit, may_start, probe_due, reselect_due, result)))]
pub fn closed_admission(
    sandbox: &str,
    agent: &str,
    existing: Option<(&str, &str, u64)>,
    permit: Option<u64>,
    may_start: bool,
    probe_due: bool,
    reselect_due: bool,
) -> ClosedAdmission {
    if let Some((held_sandbox, held_agent, token)) = existing {
        if held_sandbox == sandbox && held_agent == agent && permit == Some(token) {
            return ClosedAdmission::Proceed;
        }
    }
    if !may_start || permit.is_some() || !probe_due || !reselect_due {
        ClosedAdmission::Hold
    } else {
        ClosedAdmission::Probe
    }
}

// Rule — Only a nonempty runtime and nonempty process with a positive generation can seed a startup hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_binding_rule(runtime, process, generation, result)))]
pub fn startup_binding(
    runtime: &str,
    process: Option<&str>,
    generation: Option<u64>,
) -> Option<u64> {
    match (process, generation) {
        (Some(process), Some(generation))
            if !runtime.is_empty() && !process.is_empty() && generation > 0 =>
        {
            Some(generation)
        }
        _ => None,
    }
}

// Rule — A startup probe qualifies only its exact Sandbox, runtime and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_identity_rule(sandbox, runtime, generation, observed_sandbox, observed_runtime, observed_generation, result)))]
pub fn same_runtime_identity(
    sandbox: &str,
    runtime: &str,
    generation: u64,
    observed_sandbox: &str,
    observed_runtime: &str,
    observed_generation: u64,
) -> bool {
    sandbox == observed_sandbox && runtime == observed_runtime && generation == observed_generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectionHeader {
    Matching,
    AuthorityChanged,
    UnsupportedImage,
}

// Rule — Evidence must be running with exact retained identity before its contract version is considered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_header_rule(sandbox, runtime, generation, observed_sandbox, observed_runtime, observed_generation, running, contract, supported_contract, result)))]
#[allow(clippy::too_many_arguments)]
pub fn inspection_header(
    sandbox: &str,
    runtime: &str,
    generation: u64,
    observed_sandbox: &str,
    observed_runtime: &str,
    observed_generation: u64,
    running: bool,
    contract: &str,
    supported_contract: &str,
) -> InspectionHeader {
    if !same_runtime_identity(
        sandbox,
        runtime,
        generation,
        observed_sandbox,
        observed_runtime,
        observed_generation,
    ) || !running
    {
        return InspectionHeader::AuthorityChanged;
    }
    if contract != supported_contract {
        InspectionHeader::UnsupportedImage
    } else {
        InspectionHeader::Matching
    }
}

// Rule — A stopped retained source can be considered only for non-reopening recovery with no child records, and still requires exact native suspension evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspension_scope_rule(reopening, child_count, result)))]
pub fn suspension_scope(reopening: bool, child_count: usize) -> bool {
    !reopening && child_count == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryProcess {
    Quiet,
    ChildActivity,
    EvidenceUnavailable,
}

// Rule — Any live Agent process refuses recovery first; reopening also requires ready credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_process_rule(processes, reopening, credential_ready, result)))]
pub fn recovery_process(
    processes: u16,
    reopening: bool,
    credential_ready: bool,
) -> RecoveryProcess {
    if processes != 0 {
        return RecoveryProcess::ChildActivity;
    }
    if reopening && !credential_ready {
        RecoveryProcess::EvidenceUnavailable
    } else {
        RecoveryProcess::Quiet
    }
}

// Rule — A recovery status is usable only after installation and completed restoration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_status_rule(restore_pending, installation_ready, result)))]
pub fn recovery_status_ready(restore_pending: bool, installation_ready: bool) -> bool {
    !restore_pending && installation_ready
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlRequest<'a> {
    pub operation: &'a str,
    pub fence: u64,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlReply<'a> {
    pub operation: &'a str,
    pub fence: u64,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlProvenance<'a> {
    pub origin_fence: u64,
    pub generation: u64,
    pub sandbox: &'a str,
    pub home: &'a str,
    pub boot: &'a str,
    pub workspace: Option<&'a str>,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlValidation {
    Valid,
    OperationMismatch,
    InvalidProvenance,
}

// Rule — Match the admitted operation and fence first; then require exact nonempty provenance and a positive origin no later than the reply fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_rule(request, reply, provenance, result)))]
pub fn validate_control(
    request: ControlRequest<'_>,
    reply: ControlReply<'_>,
    provenance: Option<ControlProvenance<'_>>,
) -> ControlValidation {
    if request.operation.is_empty()
        || request.operation != reply.operation
        || request.fence != reply.fence
    {
        return ControlValidation::OperationMismatch;
    }
    let Some(p) = provenance else {
        return ControlValidation::InvalidProvenance;
    };
    if p.origin_fence == 0
        || p.origin_fence > reply.fence
        || p.generation == 0
        || p.sandbox.is_empty()
        || p.home.is_empty()
        || p.boot.is_empty()
        || match p.workspace {
            Some(value) => value.is_empty(),
            None => true,
        }
    {
        ControlValidation::InvalidProvenance
    } else {
        ControlValidation::Valid
    }
}

// Rule — Stop acknowledges the exact nonempty admitted slot with zero live processes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_receipt_rule(requested, received, processes, result)))]
pub fn stop_receipt_valid(requested: &str, received: &str, processes: u32) -> bool {
    !requested.is_empty() && requested == received && processes == 0
}

// Rule — Restart acknowledges the exact nonempty Agent and conversation originally admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_receipt_rule(agent, conversation, received_agent, received_conversation, result)))]
pub fn restart_receipt_valid(
    agent: &str,
    conversation: &str,
    received_agent: &str,
    received_conversation: &str,
) -> bool {
    !agent.is_empty()
        && !conversation.is_empty()
        && agent == received_agent
        && conversation == received_conversation
}

// Rule — Classify interruption as out-of-memory only with explicit evidence within the attachment's observation interval.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interruption_rule(explicit, finished, bound, now, result)))]
pub fn is_out_of_memory(
    explicit: bool,
    finished: Option<u64>,
    bound: Option<u64>,
    now: Option<u64>,
) -> bool {
    match (finished, bound, now) {
        (Some(finished), Some(bound), Some(now)) => {
            explicit && finished >= bound && finished <= now
        }
        _ => false,
    }
}

// Rule — Use the durable-wall timing basis exactly when both samples exist, with only a nonnegative signed representable elapsed time reported.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_time_rule(admission, ready, result)))]
pub fn completion_timing(
    admission: Option<i64>,
    ready: Option<i64>,
) -> (&'static str, bool, Option<u64>) {
    match (admission, ready) {
        (Some(start), Some(end)) => match end.checked_sub(start) {
            Some(elapsed) if elapsed >= 0 => ("persisted_wall_ms", true, Some(elapsed as u64)),
            _ => ("persisted_wall_ms", false, None),
        },
        _ => ("unavailable", false, None),
    }
}

// Rule — A retained directory tombstone must belong to the exact home with a nonempty incarnation and an absolute path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures tombstone_rule(home, expected_home, incarnation, path, result)))]
pub fn tombstone_valid(home: &str, expected_home: &str, incarnation: &str, path: &[u8]) -> bool {
    home == expected_home && !incarnation.is_empty() && !path.is_empty() && path[0] == b'/'
}

// Rule — A history digest is exactly 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_digest_rule(digest, result)))]
#[allow(clippy::manual_range_contains, clippy::manual_is_ascii_check)]
pub fn history_digest_valid(digest: &[u8]) -> bool {
    if digest.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        digest.len() == 64,
        0 <= index <= digest.len(),
        forall|j: int| 0 <= j < index ==> lower_hex(digest@[j]),
        decreases digest.len() - index,
    ))]
    while index < digest.len() {
        let byte = digest[index];
        if !(b'0' <= byte && byte <= b'9' || b'a' <= byte && byte <= b'f') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SettingsReadFailure {
    RuntimeUnavailable(String),
    Other(String),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SettingsStoreFailure {
    Unavailable(String),
    Malformed(String),
}

// Rule — Only runtime unavailability is retryable. Preserve the original detail in either result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures policy_settings_error_rule(failure, result)))]
pub fn policy_settings_error(failure: SettingsReadFailure) -> SettingsStoreFailure {
    match failure {
        SettingsReadFailure::RuntimeUnavailable(detail) => SettingsStoreFailure::Unavailable(detail),
        SettingsReadFailure::Other(detail) => SettingsStoreFailure::Malformed(detail),
    }
}

// Rule — A reusable proof has unconsumed capacity, is fresh, and covers the requested Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proof_current_rule(remaining, fresh, exact, sandbox, result)))]
pub fn proof_current(remaining: usize, fresh: bool, exact: Option<&str>, sandbox: &str) -> bool {
    remaining > 0
        && fresh
        && match exact {
            Some(id) => id == sandbox,
            None => true,
        }
}

// Rule — A directed proof expires only while it has unconsumed capacity for that exact candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_expiry_rule(remaining, exact, sandbox, expired, result)))]
pub fn candidate_expired(
    remaining: usize,
    exact: Option<&str>,
    sandbox: &str,
    expired: bool,
) -> bool {
    remaining > 0 && exact == Some(sandbox) && expired
}

// Rule — A fleet proof expires independently of the remaining count, but only when not scoped to a candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fleet_expiry_rule(exact, expired, result)))]
pub fn fleet_expired(exact: Option<&str>, expired: bool) -> bool {
    exact.is_none() && expired
}

// Rule — The startup hold accepts a returned refresh only for the unchanged entry and observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_refresh_rule(same_binding, same_observation, result)))]
pub fn hold_refresh_current(same_binding: bool, same_observation: bool) -> bool {
    same_binding && same_observation
}

// Rule — Keep a held entry while its probe is outstanding or while its observation remains fresh.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_keep_rule(permit, fresh, result)))]
pub fn keep_closed_hold(permit: Option<u64>, fresh: bool) -> bool {
    permit.is_some() || fresh
}

// Rule — Alternate the one-item directed probe lane without modifying the previous turn on all other pages.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures probe_lane_rule(limit, candidate, previous, result)))]
pub fn directed_probe_lane(limit: u16, candidate: bool, previous: bool) -> (bool, bool) {
    if limit == 1 && candidate {
        (!previous, !previous)
    } else {
        (previous, candidate)
    }
}

// Rule — Derive the Agent resume stagger from its stable position in the 30-second window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_delay_rule(hash, result)))]
pub fn resume_delay_millis(hash: u64) -> u64 {
    hash % 30_000
}

// Rule — A nonempty protected byte sequence occurs exactly when a contiguous matching window exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures contains_bytes_rule(haystack, needle, result)))]
pub fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= start <= haystack.len() - needle.len() + 1,
        needle.len() > 0,
        needle.len() <= haystack.len(),
        forall|offset: int| 0 <= offset < start ==> !matching_window(haystack@, needle@, offset),
        decreases haystack.len() - needle.len() + 1 - start,
    ))]
    while start <= haystack.len() - needle.len() {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            0 <= index <= needle.len(),
            start + needle.len() <= haystack.len(),
            needle.len() > 0,
            forall|j: int| 0 <= j < index ==> haystack@[start as int + j] == needle@[j],
            decreases needle.len() - index,
        ))]
        while index < needle.len() && haystack[start + index] == needle[index] {
            index += 1;
        }
        if index == needle.len() {
            return window_found(haystack, needle, start);
        }
        start += 1;
    }
    false
}

// Rule — A protected response contains the exact nonempty bearer or proxy value as contiguous bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures protected_model_payload_rule(payload, bearer, proxy, result)))]
pub fn protected_model_payload(payload: &[u8], bearer: &[u8], proxy: Option<&[u8]>) -> bool {
    contains_bytes(payload, bearer)
        || match proxy {
            Some(secret) => contains_bytes(payload, secret),
            None => false,
        }
}

/// Admit a serialized suggestion request at most 20 KiB only when it contains neither configured value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_request_body_rule(body, bearer, proxy, result)))]
pub fn suggestion_request_body_allowed(body: &[u8], bearer: &[u8], proxy: Option<&[u8]>) -> bool {
    body.len() <= 20 * 1024 && !protected_model_payload(body, bearer, proxy)
}

// Rule — Header names and values both undergo the same bearer and proxy check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures protected_model_headers_rule(headers, bearer, proxy, result)))]
pub fn protected_model_headers(
    headers: &[(&[u8], &[u8])],
    bearer: &[u8],
    proxy: Option<&[u8]>,
) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= headers.len(),
            forall|i: int| 0 <= i < index ==> !protected_header(#[trigger] headers@[i], bearer, proxy),
        decreases headers.len() - index,
    ))]
    while index < headers.len() {
        let (name, value) = headers[index];
        if protected_model_payload(name, bearer, proxy) || protected_model_payload(value, bearer, proxy) {
            return true;
        }
        index += 1;
    }
    false
}

// HTTP 200 is StatusCode::OK in http 1.5.0, src/status.rs:342.
// Rule — Only the exact HTTP 200 response is eligible for model output.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_model_success_rule(status, result)))]
pub fn exact_model_success(status: u16) -> bool {
    status == 200
}

// Rule — Confirm an exact candidate offset after the caller has compared all bytes in its window.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires window_already_compared(haystack, needle, start),
    ensures got_window_rule(haystack, needle, start, result),
))]
#[doc(hidden)]
pub fn window_found(haystack: &[u8], needle: &[u8], start: usize) -> bool {
    start <= haystack.len() && !needle.is_empty() && needle.len() <= haystack.len() - start
}

// Rule — Reserve only a JSON request with a model string and unsigned output limit; preserve the exact supplied model, limit and byte length.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserve_rule(model, output, body_len, result)))]
pub fn reserve_request_terms(
    model: Option<&str>,
    output: Option<u64>,
    body_len: usize,
) -> Option<(&str, u64, u64)> {
    match (model, output) {
        (Some(model), Some(output)) => Some((model, body_len as u64, output)),
        _ => None,
    }
}

// Rule — A terminal response reports a completed request and no error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completed_response_rule(status, error_null, result)))]
pub fn completed_response(status: Option<&str>, error_null: bool) -> bool {
    status == Some("completed") && error_null
}

// Rule — Quota refusal or an HTTP client refusal other than timeout and rate limiting is permanent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_failure_rule(status, quota, result)))]
pub fn title_failure_permanent(status: u16, quota: bool) -> bool {
    quota || (matches!(status, 400..=499) && status != 408 && status != 429)
}

// Rule — A bounded model response may append only the portion that fits the exact byte cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_limit_rule(current, chunk, limit, result)))]
pub fn body_fits(current: usize, chunk: usize, limit: usize) -> bool {
    current <= limit && chunk <= limit - current
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldObservation {
    Stale,
    Extend,
    Replace,
}

// Rule — A stale observation cannot alter a hold; a current observation of the same closed binding extends its deadline, otherwise replace the hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_observation_rule(stale, same_binding, closed, result)))]
pub fn hold_observation(stale: bool, same_binding: bool, closed: bool) -> HoldObservation {
    if stale {
        HoldObservation::Stale
    } else if same_binding && closed {
        HoldObservation::Extend
    } else {
        HoldObservation::Replace
    }
}

// Rule — A serving observation only releases the exact unchanged closed binding, no earlier than the hold observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures serving_rule(same_binding, current, closed, result)))]
pub fn serving_releases_hold(same_binding: bool, current: bool, closed: bool) -> bool {
    same_binding && current && closed
}

// Rule — A new hold may occupy a free entry; a full cache refuses a new Sandbox without evicting another hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_capacity_rule(entries, limit, result)))]
pub fn hold_has_capacity(entries: usize, limit: usize) -> bool {
    entries < limit
}

// Rule — The reserved token is the current next token, advanced modulo the unsigned token range for the next reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures probe_token_rule(token, result)))]
pub fn next_probe_token(token: u64) -> (u64, u64) {
    (token, token.wrapping_add(1))
}

// Rule — Release only the currently held reservation token.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_token_rule(permit, token, result)))]
pub fn release_probe_token(permit: Option<u64>, token: u64) -> bool {
    permit == Some(token)
}

// Rule — Suppress repeated optional maintenance discovery only when its complete observation and desired revision remain current before retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maintenance_hold_rule(candidate_equal, revision, desired, before_retry, result)))]
pub fn skip_unchanged_maintenance(
    candidate_equal: bool,
    revision: u64,
    desired: u64,
    before_retry: bool,
) -> bool {
    candidate_equal && revision == desired && before_retry
}

// Rule — Recovery of a replaced Active runtime process requires an explicit differing-process proof; an absent or failed comparison is unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replaced_process_rule(active, matches, result)))]
pub fn replaced_process_proved(active: bool, matches: Option<bool>) -> bool {
    active && matches == Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedObservation {
    Running,
    VerifiedStopped,
    Unknown,
}

// Rule — Only a successful exact suspension probe in the empty non-reopening scope certifies stopped; missing, failed and nonrunning observations are otherwise unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_observation_rule(running, exact_suspension, reopening, children, result)))]
pub fn retained_observation(
    running: Option<bool>,
    exact_suspension: bool,
    reopening: bool,
    children: usize,
) -> RetainedObservation {
    if exact_suspension && suspension_scope(reopening, children) {
        RetainedObservation::VerifiedStopped
    } else if running == Some(true) {
        RetainedObservation::Running
    } else {
        RetainedObservation::Unknown
    }
}

// Rule — A fresh direct Open requires an Active Sandbox, positive current generation, exact nonempty handle, boot and home identities, and valid boot evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_open_rule(active, expected_generation, expected_boot, expected_home, actual_runtime, actual_generation, actual_boot, actual_home, valid_boot, result)))]
#[allow(clippy::too_many_arguments)]
pub fn fresh_open_ready(
    active: bool,
    expected_generation: u64,
    expected_boot: &str,
    expected_home: &str,
    actual_runtime: &str,
    actual_generation: Option<u64>,
    actual_boot: Option<&str>,
    actual_home: &str,
    valid_boot: bool,
) -> bool {
    active
        && expected_generation > 0
        && !expected_boot.is_empty()
        && !expected_home.is_empty()
        && !actual_runtime.is_empty()
        && actual_generation == Some(expected_generation)
        && valid_boot
        && actual_boot == Some(expected_boot)
        && actual_home == expected_home
}

// Rule — Accepted boot evidence is the original boot only when the observed identity equals the recorded boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_boot_rule(expected, observed, result)))]
pub fn original_boot_present(expected: &str, observed: &str) -> bool {
    expected == observed
}

// Rule — Preserve the whole store page when resuming a gap; otherwise preserve the leading requested prefix before promotion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requested_prefix_rule(page, resume, result)))]
pub fn requested_prefix<T>(page: &[(bool, T)], resume: bool) -> usize {
    if resume {
        return page.len();
    }
    let mut prefix = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= prefix <= page.len(),
        forall|j: int| 0 <= j < prefix ==> page@[j].0,
        decreases page.len() - prefix,
    ))]
    while prefix < page.len() && page[prefix].0 {
        prefix += 1;
    }
    prefix
}

// Rule — A visited request is promoted only beyond the preserved store-order prefix; its completion must resume at the first gap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures promoted_visit_rule(requested, index, prefix, result)))]
pub fn visit_promoted(requested: bool, index: usize, prefix: usize) -> bool {
    requested && index >= prefix
}

// Rule — Scoped model proxies use their relative Responses route; all other proxy bases use the v1 route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures responses_path_rule(base_path, result)))]
pub fn responses_path_suffix(base_path: &str) -> &'static str {
    if base_path == "/api/v1/proxy/s/chrono-llm-public" || base_path == "/api/v1/proxy/s/chrono-llm"
    {
        "/responses"
    } else {
        "/v1/responses"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshAction {
    Keep,
    Resume,
    Remove,
}

// Rule — A current equal binding leaves the hold unchanged, a changed binding starts staggered resumption, an absent binding removes the hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_action_rule(same_binding, result)))]
pub fn refresh_action(same_binding: Option<bool>) -> RefreshAction {
    match same_binding {
        Some(true) => RefreshAction::Keep,
        Some(false) => RefreshAction::Resume,
        None => RefreshAction::Remove,
    }
}

// Rule — Each qualified release spends exactly one remaining observation slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires remaining > 0, ensures consume_proof_rule(remaining, result)))]
#[doc(hidden)]
pub fn consume_proof_count(remaining: usize) -> usize {
    remaining - 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Inventory,
    Authority,
    OrphanInventory,
    OrphanAuthority,
    Runtimes,
    HomeInventory,
    PlatformSpend,
    Policy,
    Candidates,
    Profiles,
    ManualUpdate,
    IdlePause,
    Complete,
}

impl Phase {
    // Rule — Project each fixed telemetry phase to its exact distinct event tag.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures phase_name_rule(self, result)))]
    pub fn name(self) -> &'static str {
        match self {
            Self::Inventory => "runtime_inventory",
            Self::Authority => "authority",
            Self::OrphanInventory => "orphan_inventory",
            Self::OrphanAuthority => "orphan_authority",
            Self::Runtimes => "runtime_cleanup",
            Self::HomeInventory => "home_inventory",
            Self::PlatformSpend => "platform_spend",
            Self::Policy => "policy",
            Self::Candidates => "maintenance_candidates",
            Self::Profiles => "profiles",
            Self::ManualUpdate => "manual_update",
            Self::IdlePause => "idle_pause",
            Self::Complete => "complete",
        }
    }

    // Rule — Only dedicated orphan inventory, authority, runtime and home phases are orphan scans.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures orphan_phase_rule(self, result)))]
    pub fn is_orphan_scan(self) -> bool {
        matches!(
            self,
            Self::OrphanInventory | Self::OrphanAuthority | Self::Runtimes | Self::HomeInventory
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Default)]
pub struct StartupPhaseDurations {
    pub open_conversation_ms: Option<u64>,
    pub open_context_ms: Option<u64>,
    pub open_intent_ms: Option<u64>,
    pub open_runtime_ms: Option<u64>,
}

// Rule — Record the low 64 bits of the total millisecond sample and keep each recorded subphase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finish_startup_phases_rule(before, elapsed, result)))]
pub fn finish_startup_phases(
    mut before: StartupPhaseDurations,
    elapsed: u128,
) -> StartupPhaseDurations {
    before.open_conversation_ms = Some((elapsed % (u64::MAX as u128 + 1)) as u64);
    before
}

// Rule — Store the new duration only in the named phase and preserve every other admitted duration.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_phase_rule(before, phase, elapsed, result)))]
pub fn record_startup_phase(
    mut before: StartupPhaseDurations,
    phase: &str,
    elapsed: u64,
) -> StartupPhaseDurations {
    if phase == "open_context" {
        before.open_context_ms = Some(elapsed);
    } else if phase == "open_intent" {
        before.open_intent_ms = Some(elapsed);
    } else if phase == "open_runtime" {
        before.open_runtime_ms = Some(elapsed);
    }
    before
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillStep {
    Skip,
    New {
        current: bool,
        retain_receipt: bool,
    },
    Upgrade {
        current: bool,
        retain_receipt: bool,
        sequence: u64,
    },
}

// Rule — Reconstruct material-bearing skill history in order, selecting caller material only for the last entry and retaining receipts only for installed historical entries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => requires index < count, ensures skill_step_rule(index, count, material, previous, installed, result)))]
pub fn skill_step(
    index: usize,
    count: usize,
    material: bool,
    previous: bool,
    installed: bool,
) -> SkillStep {
    if !material {
        return SkillStep::Skip;
    }
    let current = index + 1 == count;
    let retain_receipt = !current && installed;
    if previous {
        SkillStep::Upgrade {
            current,
            retain_receipt,
            sequence: (index + 1) as u64,
        }
    } else {
        SkillStep::New {
            current,
            retain_receipt,
        }
    }
}

// Rule — Require an HTTP(S) URL with a host, no user information, query or fragment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures model_endpoint_rule(scheme, host, username_empty, password, query, fragment, result)))]
pub fn model_endpoint_valid(
    scheme: &str,
    host: bool,
    username_empty: bool,
    password: bool,
    query: bool,
    fragment: bool,
) -> bool {
    (scheme == "http" || scheme == "https")
        && host
        && username_empty
        && !password
        && !query
        && !fragment
}

// Rule — Suggestions require a nonblank bounded model identifier and a nonblank bearer credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_identity_rule(model_nonblank, model_bytes, bearer_nonblank, result)))]
pub fn suggestion_identity_valid(
    model_nonblank: bool,
    model_bytes: usize,
    bearer_nonblank: bool,
) -> bool {
    model_nonblank && model_bytes <= 128 && bearer_nonblank
}

// Rule — Recover only a positive generation recorded on the retained binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_generation_rule(generation, result)))]
pub fn retained_generation(generation: Option<u64>) -> Option<u64> {
    match generation {
        Some(generation) if generation > 0 => Some(generation),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedBindingSource {
    Suspended,
    Current,
    Refused,
}

// Rule — The exact suspended binding has precedence, otherwise only the current binding is authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_binding_rule(suspended, current, result)))]
pub fn retained_binding_source(suspended: bool, current: bool) -> RetainedBindingSource {
    if suspended {
        RetainedBindingSource::Suspended
    } else if current {
        RetainedBindingSource::Current
    } else {
        RetainedBindingSource::Refused
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainedRequestRoute {
    Rendered,
    Scoped,
    Historical(u64),
    InvalidCredential,
    Foreign,
}

// Rule — Only an exact suspended binding with a positive current generation needs credential validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_credential_validation_rule(source, generation, result)))]
pub fn retained_credential_validation_needed(
    source: RetainedBindingSource,
    generation: Option<u64>,
) -> bool {
    matches!(source, RetainedBindingSource::Suspended) && retained_generation(generation).is_some()
}

// Rule — Current uses rendered reaches, foreign refuses, and suspended needs positive validated custody before choosing the reaches source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_request_route_rule(source, generation, validation, has_scope, result)))]
pub fn retained_request_route(
    source: RetainedBindingSource,
    generation: Option<u64>,
    validation: Option<bool>,
    has_scope: bool,
) -> RetainedRequestRoute {
    match source {
        RetainedBindingSource::Current => RetainedRequestRoute::Rendered,
        RetainedBindingSource::Refused => RetainedRequestRoute::Foreign,
        RetainedBindingSource::Suspended => match retained_generation(generation) {
            Some(generation) if validation == Some(true) => {
                if has_scope {
                    RetainedRequestRoute::Scoped
                } else {
                    RetainedRequestRoute::Historical(generation)
                }
            }
            _ => RetainedRequestRoute::InvalidCredential,
        },
    }
}

// Rule — A retained grant belongs to the old suspended credential only if its generation floor strictly precedes the current credential generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_grant_rule(floor, generation, result)))]
pub fn retained_grant(floor: u64, generation: u64) -> bool {
    floor < generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservedGeneration {
    ForeignSandbox,
    InvalidGeneration,
    Exact(u64),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryInspectionField<'a> {
    Text(&'a str),
    Counter(u64),
    Flag(bool),
    Absent,
}

// Rule — Recovery uses observations of the same exact authority before and after the history read. Every projected field must match in type, position, and value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unchanged_recovery_inspection_rule(before, after, result)))]
pub fn unchanged_recovery_inspection(
    before: &[RecoveryInspectionField<'_>],
    after: &[RecoveryInspectionField<'_>],
) -> bool {
    if before.len() != after.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= before.len(),
            before.len() == after.len(),
            forall|i: int| 0 <= i < index ==> recovery_inspection_field_eq(#[trigger] before@[i], after@[i]),
        decreases before.len() - index,
    ))]
    while index < before.len() {
        use RecoveryInspectionField::*;
        let equal = match (&before[index], &after[index]) {
            (Text(a), Text(b)) => *a == *b,
            (Counter(a), Counter(b)) => *a == *b,
            (Flag(a), Flag(b)) => *a == *b,
            (Absent, Absent) => true,
            _ => false,
        };
        if !equal {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Select the positions of all live Agents in input order for retained history inspection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_live_agents_rule(live, result)))]
pub fn retained_live_agents(live: &[bool]) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= live.len(),
            selected@ == live_recovery_positions(live@.take(index as int)),
        decreases live.len() - index,
    ))]
    while index < live.len() {
        if live[index] {
            selected.push(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = live@.take(index as int + 1);
            assert(prefix.drop_last() =~= live@.take(index as int));
            assert(prefix.last() == live@[index as int]);
            reveal_with_fuel(live_recovery_positions, 2);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(live@.take(index as int) =~= live@);
    }
    selected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RuntimeBindingEvidence<'a> {
    pub boot: Option<&'a str>,
    pub handle: &'a str,
    pub version: &'a str,
    pub generation: Option<u64>,
    pub bound_at: &'a str,
}

// Rule — Override only an explicitly selected image, with the exact version in the retained binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_request_image_rule(selected, retained, result)))]
pub fn retained_request_image<'a>(selected: Option<&str>, retained: &'a str) -> Option<&'a str> {
    if selected.is_some() {
        Some(retained)
    } else {
        None
    }
}

// Rule — A newer provider source generation is usable only for the actual suspended binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_recovery_source_generation_rule(source, requested, suspended, result)))]
pub fn exact_recovery_source_generation(
    source: u64,
    requested: RuntimeBindingEvidence<'_>,
    suspended: Option<RuntimeBindingEvidence<'_>>,
) -> Option<u64> {
    if retained_binding_exact(suspended, Some(requested)) {
        Some(source)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryGenerationRefusal {
    InvalidAllocation,
    ForeignSource,
}

// Rule — Keep the request generation when no saved recovery exists. A validated recovery may override it only for the exact suspended source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_request_generation_rule(base, observed, requested, suspended, result)))]
pub fn recovery_request_generation(
    base: u64,
    observed: Option<Result<u64, ()>>,
    requested: RuntimeBindingEvidence<'_>,
    suspended: Option<RuntimeBindingEvidence<'_>>,
) -> Result<u64, RecoveryGenerationRefusal> {
    match observed {
        None => Ok(base),
        Some(Err(())) => Err(RecoveryGenerationRefusal::InvalidAllocation),
        Some(Ok(source)) => match exact_recovery_source_generation(source, requested, suspended) {
            Some(generation) => Ok(generation),
            None => Err(RecoveryGenerationRefusal::ForeignSource),
        },
    }
}

// Rule — An absent update target leaves the retained image unchanged. A present target must equal the binding version exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserved_recovery_image_rule(target, retained, result)))]
pub fn reserved_recovery_image_matches(target: Option<&str>, retained: &str) -> bool {
    target.is_none() || target == Some(retained)
}

// Rule — Every returned recovery history must carry a canonical 64-byte lowercase hexadecimal digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_history_digests_rule(digests, result)))]
pub fn recovery_history_digests(digests: &[&[u8]]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= digests.len(),
            forall|i: int| 0 <= i < index ==> history_digest_rule(#[trigger] digests@[i], true),
        decreases digests.len() - index,
    ))]
    while index < digests.len() {
        if !history_digest_valid(digests[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Provider plan evidence must retain the exact computed digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_plan_digest_rule(computed, reported, result)))]
pub fn recovery_plan_digest(computed: &str, reported: &str) -> bool {
    computed == reported
}

// Rule — Only the reopening path may publish a reusable retained recovery proof.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_proof_publication_rule(reopening, result)))]
pub fn retained_proof_publication(reopening: bool) -> bool {
    reopening
}

// Rule — Compare the whole runtime binding, including the recorded boot and binding time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_binding_exact_rule(left, right, result)))]
pub fn retained_binding_exact(
    left: Option<RuntimeBindingEvidence<'_>>,
    right: Option<RuntimeBindingEvidence<'_>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.boot == b.boot
                && a.handle == b.handle
                && a.version == b.version
                && a.generation == b.generation
                && a.bound_at == b.bound_at
        }
        _ => false,
    }
}

// Rule — Qualify the exact suspended binding first, otherwise the exact current binding, or refuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_retained_binding_source_rule(requested, suspended, current, result)))]
pub fn exact_retained_binding_source(
    requested: RuntimeBindingEvidence<'_>,
    suspended: Option<RuntimeBindingEvidence<'_>>,
    current: Option<RuntimeBindingEvidence<'_>>,
) -> RetainedBindingSource {
    let suspended = retained_binding_exact(suspended, Some(requested));
    let current = !suspended && retained_binding_exact(current, Some(requested));
    retained_binding_source(suspended, current)
}

// Rule — An observed generation can supplement a legacy binding only for the exact Sandbox with a positive generation; foreign identity is refused first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_generation_rule(sandbox, observed_sandbox, generation, result)))]
pub fn observed_generation(
    sandbox: &str,
    observed_sandbox: &str,
    generation: u64,
) -> ObservedGeneration {
    if sandbox != observed_sandbox {
        ObservedGeneration::ForeignSandbox
    } else if generation == 0 {
        ObservedGeneration::InvalidGeneration
    } else {
        ObservedGeneration::Exact(generation)
    }
}

// Rule — A fresh hydration authority requires both records to be Active and the exact owner, runtime binding, home and runtime generation high-water mark.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hydration_authority_rule(active, expected_active, owner, expected_owner, binding_equal, home_equal, high_water, expected_high_water, result)))]
#[allow(clippy::too_many_arguments)]
pub fn hydration_authority(
    active: bool,
    expected_active: bool,
    owner: &str,
    expected_owner: &str,
    binding_equal: bool,
    home_equal: bool,
    high_water: u64,
    expected_high_water: u64,
) -> bool {
    active
        && expected_active
        && owner == expected_owner
        && binding_equal
        && home_equal
        && high_water == expected_high_water
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryRead {
    History,
    VerifySuspension,
    EvidenceUnavailable,
}

// Rule — Only a positively running observation may read history. Other observations permit a suspension verification only for recovery without children; absence is never sufficient by itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_read_rule(running, reopening, children, result)))]
pub fn recovery_read(running: Option<bool>, reopening: bool, children: usize) -> RecoveryRead {
    if running == Some(true) {
        RecoveryRead::History
    } else if suspension_scope(reopening, children) {
        RecoveryRead::VerifySuspension
    } else {
        RecoveryRead::EvidenceUnavailable
    }
}

// Rule — The sorted identity sets must agree agent by agent and conversation by conversation, and every reported history row must have a distinct identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures history_identity_rule(expected, actual, reported_count, result)))]
pub fn history_identities_match(
    expected: &[(&str, &str)],
    actual: &[(&str, &str)],
    reported_count: usize,
) -> bool {
    if expected.len() != actual.len() || actual.len() != reported_count {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= expected.len(),
        expected.len() == actual.len(),
        actual.len() == reported_count,
        forall|j: int| 0 <= j < index ==> history_identity_equal(expected@[j], actual@[j]),
        decreases expected.len() - index,
    ))]
    while index < expected.len() {
        if expected[index].0 != actual[index].0 || expected[index].1 != actual[index].1 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum FreshOpenFailure<'a> {
    AccessRevoked,
    Unavailable(&'a [u8]),
    Rejected(&'a [u8]),
    Other,
}

// Rule — A complete byte prefix occupies the beginning of the input without omitting any prefix byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures byte_prefix_rule(message, prefix, result)))]
pub fn byte_prefix(message: &[u8], prefix: &[u8]) -> bool {
    if prefix.len() > message.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= prefix.len(),
        prefix.len() <= message.len(),
        forall|j: int| 0 <= j < index ==> message@[j] == prefix@[j],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if message[index] != prefix[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InspectionGeneration {
    Recorded(u64),
    Discover { no_list: bool },
}

// Rule — Use the recorded generation as-is. A missing generation on a native handle permits only a named observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_generation_rule(recorded, handle, result)))]
pub fn inspection_generation(recorded: Option<u64>, handle: &[u8]) -> InspectionGeneration {
    match recorded {
        Some(generation) => InspectionGeneration::Recorded(generation),
        None => InspectionGeneration::Discover {
            no_list: byte_prefix(handle, b"agent-sandbox:"),
        },
    }
}

// Rule — Select the earliest observation with the exact requested handle, if present.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_observed_handle_rule(handles, requested, result)))]
pub fn first_observed_handle(handles: &[&str], requested: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= handles.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] handles@[i]@ != requested@,
        decreases handles.len() - index,
    ))]
    while index < handles.len() {
        if handles[index] == requested {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — Reinspect after revocation, a cache miss, or a mutation identity refusal; all other Open results retain their original outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fresh_open_recheck_rule(failure, result)))]
pub fn fresh_open_recheck(failure: FreshOpenFailure<'_>) -> bool {
    match failure {
        FreshOpenFailure::AccessRevoked => true,
        FreshOpenFailure::Unavailable(message) => byte_prefix(message, b"unknown runtime "),
        FreshOpenFailure::Rejected(message) => byte_prefix(message, b"runtime_mutation_identity:"),
        FreshOpenFailure::Other => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundProcessVerdict {
    Ready,
    MissingStatus,
    InvalidIdentity,
    Replaced,
}

// Rule — An attached home requires positive current process proof; missing, invalid and replaced evidence have distinct refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_process_rule(home_required, process, result)))]
pub fn bound_process_verdict(
    home_required: bool,
    process: Option<Result<bool, ()>>,
) -> BoundProcessVerdict {
    if !home_required {
        return BoundProcessVerdict::Ready;
    }
    match process {
        None => BoundProcessVerdict::MissingStatus,
        Some(Err(())) => BoundProcessVerdict::InvalidIdentity,
        Some(Ok(false)) => BoundProcessVerdict::Replaced,
        Some(Ok(true)) => BoundProcessVerdict::Ready,
    }
}

// Rule — A retained journal policy belongs only to the exact attached home; carry both enabled and disabled values verbatim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_journal_rule(home, evidence_home, enabled, result)))]
pub fn retained_journal_policy(
    home: Option<&str>,
    evidence_home: &str,
    enabled: bool,
) -> Option<bool> {
    match home {
        Some(home) if home == evidence_home => Some(enabled),
        _ => None,
    }
}

// Rule — For a retained native pool request, the persisted current or suspended binding selects the actual image; without a binding use the original pool image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_pool_image_rule(pool_image, binding_image, result)))]
pub fn retained_pool_image<'a>(pool_image: &'a str, binding_image: Option<&'a str>) -> &'a str {
    match binding_image {
        Some(image) => image,
        None => pool_image,
    }
}
