verus! {

broadcast use {vstd::bits::lemma_u64_shl_is_mul, vstd::bits::lemma_u64_pow2_no_overflow};

pub open spec fn choice_allowed_result(policy: RepeatPolicy, request: RepeatRequest, result: bool) -> bool {
    result == (!(request is Resume || request is New) || policy is Ask)
}

pub open spec fn repeat_result(policy: RepeatPolicy, request: RepeatRequest, available: bool, result: RepeatDecision) -> bool {
    let applicable = request is Unspecified || policy is Ask;
    let resume = available && (policy is ResumeExisting || request is Resume);
    let choose = available && policy is Ask && request is Unspecified;
    &&& (result is Refuse) == (!applicable || (request is Resume && !available))
    &&& (result is Reuse) == (applicable && resume)
    &&& (result is RequireChoice) == choose
    &&& (result is ResolveNew) == (applicable && !(request is Resume) && !resume && !choose)
}

pub open spec fn landing_result(explicit_start: bool, publisher_review: bool, result: bool) -> bool {
    result == (explicit_start && !publisher_review)
}

pub open spec fn start_consent_result(recorded: bool, publisher_review: bool, acknowledgements: bool, result: StartConsent) -> bool {
    &&& (result is RequireReview) == !recorded
    &&& (result is UseRecorded) == (recorded && !publisher_review && !acknowledgements)
    &&& (result is RefuseMissingPublisherReview) == (recorded && publisher_review)
    &&& (result is RefuseReplacement) == (recorded && !publisher_review && acknowledgements)
}

pub open spec fn failure_result(ready: bool, retryable: bool, applied: bool, result: FailureDisposition) -> bool {
    &&& (result is DeferReady) == ready
    &&& (result is DeferApplied) == (!ready && retryable && applied)
    &&& (result is Retry) == (!ready && retryable && !applied)
    &&& (result is Fail) == (!ready && !retryable)
}

pub open spec fn power_of_two(n: int) -> int {
    vstd::arithmetic::power2::pow2(n as nat) as int
}

pub open spec fn bounded_product(base: u64, exponent: int, cap: u64) -> int {
    let delay = base as int * power_of_two(exponent);
    if delay <= cap { delay } else { cap as int }
}

pub open spec fn retry_delay_result(base: u64, attempts: u32, cap: u64, result: u64) -> bool {
    result as int == bounded_product(base, if attempts < 30 { attempts as int } else { 30 }, cap)
}

pub open spec fn requirement_identity_result(expected: &[&str], actual: &[&str], result: bool) -> bool {
    result == (expected@.len() == actual@.len()
        && forall|i: int| 0 <= i < expected@.len() ==> #[trigger] expected@[i]@ == actual@[i]@)
}

pub open spec fn resolve_agent_result(effect: RecordedAgentEffect, resolution: AgentResolution, result: ResolveAgentAction) -> bool {
    &&& (result is Create) == (effect is CreateAgent || (effect is Absent && resolution is Pending))
    &&& (result is ReadReused) == (effect is Absent && resolution is Reused)
    &&& (result is Refuse) == (effect is Other || (effect is Absent && resolution is Created))
}

pub open spec fn policy_projection_result(enabled: bool, paused: bool, visitor_limit: u32, result: LaunchPolicy) -> bool {
    result.enabled == enabled && result.orchestration_paused == paused
        && result.visitor_launches_per_day == visitor_limit
}

pub open spec fn boundary_result(paused: bool, blocked: LaunchBlock, result: BoundaryAction) -> bool {
    &&& (result is BlockPaused) == paused
    &&& (result is ResumePaused) == (!paused && blocked is Paused)
    &&& (result is RefreshConnection) == (!paused && blocked is Connection)
    &&& (result is ReadReviving) == (!paused && blocked is Reviving)
    &&& (result is RefuseRecovery) == (!paused && blocked is Recovery)
    &&& (result is Continue) == (!paused && blocked is None)
}

pub open spec fn start_requirements_result(missing: bool, stored_review_matches: bool, submitted_digest_matches: bool, result: StartRequirements) -> bool {
    &&& (result is RefreshMissing) == missing
    &&& (result is RefuseCorruptReview) == (!missing && !stored_review_matches)
    &&& (result is RefreshTrustMismatch) == (!missing && stored_review_matches && !submitted_digest_matches)
    &&& (result is Continue) == (!missing && stored_review_matches && submitted_digest_matches)
}

pub open spec fn launch_authority_result(launch: bool, create_sandbox: bool, result: bool) -> bool {
    !result == (!launch && !create_sandbox)
}

pub open spec fn visitor_allowance_result(used: u32, limit: u32, result: bool) -> bool {
    !result == (used < limit)
}

pub open spec fn profile_digests_result(sandbox: bool, nested: bool, workspace: bool, agent: bool, result: bool) -> bool {
    !result == (!sandbox || !nested || !workspace || !agent)
}

pub open spec fn connection_request_result(service_nonblank: bool, service_len: usize, intent_nonblank: bool, intent_len: usize, launch_prefixed: bool, launch_len: usize, result: bool) -> bool {
    !result == (!service_nonblank || service_len > 128 || !intent_nonblank || intent_len > 256 || !launch_prefixed || launch_len <= 4)
}

pub open spec fn origin_result(length: usize, web_scheme: bool, host: bool, credentials: bool, query: bool, fragment: bool, root_path: bool, result: bool) -> bool {
    !result == (length > 512 || !web_scheme || !host || credentials || query || fragment || !root_path)
}

pub open spec fn hex_byte(byte: u8) -> bool {
    (0x30 <= byte <= 0x39) || (0x41 <= byte <= 0x46) || (0x61 <= byte <= 0x66)
}

pub open spec fn digest_result(bytes: &[u8], result: bool) -> bool {
    result == (bytes@.len() == 64 && forall|i: int| 0 <= i < bytes@.len() ==> hex_byte(#[trigger] bytes@[i]))
}

pub open spec fn start_request_result(digest_valid: bool, acknowledgement_count: usize, acknowledgements_valid: bool, result: bool) -> bool {
    !result == (!digest_valid || acknowledgement_count > 32 || !acknowledgements_valid)
}

pub open spec fn retryable_error_result(code: &str, detail: &str, result: LaunchResourceError) -> bool {
    result.code@ == code@ && result.safe_detail@ == detail@ && result.retryable
}

pub open spec fn terminal_error_result(code: &str, detail: &str, result: LaunchResourceError) -> bool {
    result.code@ == code@ && result.safe_detail@ == detail@ && !result.retryable
}

pub open spec fn counter_addition_result(total: LaunchCounts, row: LaunchCounts, result: Result<LaunchCounts, CountOverflow>) -> bool {
    let launches = total.launches as int + row.launches as int;
    let ready = total.ready as int + row.ready as int;
    match result {
        Err(CountOverflow::Launches) => launches > u64::MAX,
        Err(CountOverflow::ReadyAgents) => launches <= u64::MAX && ready > u64::MAX,
        Ok(sum) => sum.launches as int == launches && sum.ready as int == ready,
    }
}

pub open spec fn checkpoint_observation_result(creates_child: bool, applied: bool, result: bool) -> bool {
    !result == (!creates_child || applied)
}

pub open spec fn workspace_discovery_result(pending: bool, reuse_workspace: bool, created_sandbox: bool, contains_profile: bool, result: bool) -> bool {
    result == ((pending && reuse_workspace) || (pending && created_sandbox && contains_profile))
}

pub open spec fn publisher_recheck_result(code: &str, retryable: bool, result: bool) -> bool {
    result == (!retryable && (code@ == "sandbox_launch_rejected"@ || code@ == "workspace_launch_rejected"@ || code@ == "agent_launch_rejected"@))
}

pub open spec fn resource_id_result(prefixed: bool, length: usize, prefix_length: usize, has_controls: bool, result: bool) -> bool {
    !result == (!prefixed || length <= prefix_length || length > 256 || has_controls)
}

pub open spec fn origin_id_result(nonblank: bool, length: usize, has_controls: bool, result: bool) -> bool {
    !result == (!nonblank || length > 128 || has_controls)
}

pub open spec fn admission_choice_result(first: Option<&str>, second: Option<&str>, result: AdmissionChoice) -> bool {
    let both = first is Some && second is Some;
    let same = match (first, second) { (Some(first), Some(second)) => first@ == second@, _ => false };
    &&& (result is Missing) == (first is None && second is None)
    &&& (result is First) == (first is Some && second is None)
    &&& (result is Second) == (second is Some && (first is None || same))
    &&& (result is RefuseDifferent) == (both && !same)
}

pub open spec fn discovery_page_result(count: usize, bound: usize, strictly_ordered: bool, next_present: bool, next_matches_tail: bool, result: DiscoveryPage) -> bool {
    let fits = count <= bound;
    let valid_cursor = !next_present || next_matches_tail;
    &&& (result is RefuseBound) == !fits
    &&& (result is RefuseOrder) == (fits && !strictly_ordered)
    &&& (result is RefuseCursor) == (fits && strictly_ordered && !valid_cursor)
    &&& (result is Accept) == (fits && strictly_ordered && valid_cursor)
}

pub open spec fn discovery_rank_result(current_time: Option<u64>, candidate_time: u64, candidate_id_greater: bool, result: bool) -> bool {
    result == !match current_time {
        None => false,
        Some(current) => current > candidate_time || (current == candidate_time && !candidate_id_greater),
    }
}

pub open spec fn lower_hex(byte: u8) -> bool {
    0x30 <= byte <= 0x39 || 0x61 <= byte <= 0x66
}

pub open spec fn admission_receipt_result(id_matches: bool, owner_matches: bool, key_matches: bool, fingerprint: &[u8], result: bool) -> bool {
    result == (id_matches && owner_matches && key_matches && fingerprint@.len() == 64
        && forall|i: int| 0 <= i < fingerprint@.len() ==> lower_hex(#[trigger] fingerprint@[i]))
}

pub open spec fn admission_lineage_result(owner_matches: bool, sandbox_matches: bool, workspace_matches: bool, receipt_matches: Option<bool>, origin_matches: bool, creation_key_matches: bool, result: bool) -> bool {
    let authority = receipt_matches == Some(true) || (receipt_matches is None && origin_matches && creation_key_matches);
    result == (owner_matches && sandbox_matches && workspace_matches && authority)
}

pub open spec fn handoff_expiry_result(now: u64, expires: u64, result: bool) -> bool {
    !result == (now < expires)
}

pub open spec fn handoff_update_result(current_pending: bool, observed_pending: bool, current_revision: u64, result: HandoffUpdate) -> bool {
    let transition = current_pending && !observed_pending;
    match result {
        HandoffUpdate::Keep => !transition,
        HandoffUpdate::Overflow => transition && current_revision == u64::MAX,
        HandoffUpdate::Save { revision } => transition && revision as int == current_revision as int + 1,
    }
}

pub open spec fn handoff_replay_result(stored: &str, requested: &str, result: bool) -> bool {
    result == (stored@ == requested@)
}

pub open spec fn driver_failure_code(kind: DriverFailureKind) -> &'static str {
    match kind {
        DriverFailureKind::DependencyUnavailable => "launch_dependency_unavailable",
        DriverFailureKind::ResourceCorrupt => "launch_resource_invalid",
        DriverFailureKind::SandboxNotReady => "launch_sandbox_not_ready",
        DriverFailureKind::MissingFrozenProfile => "frozen_profile_missing",
        DriverFailureKind::ConnectionRefused => "service_connection_refused",
        DriverFailureKind::CredentialSetupRequired => "sandbox_credential_setup_required",
        DriverFailureKind::GlobalSandboxCapacity => "sandbox_capacity_unavailable",
        DriverFailureKind::SandboxChanged => "sandbox_state_changed",
        DriverFailureKind::SandboxLimit => "sandbox_limit_reached",
        DriverFailureKind::SandboxRejected => "sandbox_launch_rejected",
        DriverFailureKind::WorkspaceLimit => "workspace_limit_reached",
        DriverFailureKind::WorkspaceRejected => "workspace_launch_rejected",
        DriverFailureKind::AgentLimit => "agent_limit_reached",
        DriverFailureKind::AgentRejected => "agent_launch_rejected",
    }
}

pub open spec fn driver_failure_detail(kind: DriverFailureKind) -> &'static str {
    match kind {
        DriverFailureKind::DependencyUnavailable => "A launch dependency is temporarily unavailable",
        DriverFailureKind::ResourceCorrupt => "Stored launch resource data is not usable",
        DriverFailureKind::SandboxNotReady => "The Sandbox is not ready for launch creation",
        DriverFailureKind::MissingFrozenProfile => "A profile revision required by this launch is unavailable",
        DriverFailureKind::ConnectionRefused => "Service connection status could not be verified",
        DriverFailureKind::CredentialSetupRequired => "Sign in to CMA with this same account before starting a new Launch",
        DriverFailureKind::GlobalSandboxCapacity => "Sandbox capacity is temporarily unavailable; the original Launch will retry",
        DriverFailureKind::SandboxChanged => "Sandbox state changed while launch work was running",
        DriverFailureKind::SandboxLimit => "Sandbox capacity is unavailable for this launch",
        DriverFailureKind::SandboxRejected => "Sandbox creation or recovery was rejected",
        DriverFailureKind::WorkspaceLimit => "Workspace capacity is unavailable for this launch",
        DriverFailureKind::WorkspaceRejected => "Workspace creation was rejected",
        DriverFailureKind::AgentLimit => "Agent capacity is unavailable for this launch",
        DriverFailureKind::AgentRejected => "Agent creation was rejected",
    }
}

pub open spec fn driver_failure_result(kind: DriverFailureKind, result: LaunchResourceError) -> bool {
    &&& result.code@ == driver_failure_code(kind)@
    &&& result.safe_detail@ == driver_failure_detail(kind)@
    &&& result.retryable == (kind is DependencyUnavailable || kind is SandboxNotReady || kind is GlobalSandboxCapacity || kind is SandboxChanged)
}

pub open spec fn command_replay_result(stored: &str, requested: &str, result: bool) -> bool {
    result == (stored@ == requested@)
}

pub open spec fn admission_recovery_result<T, E>(original: E, replay: Result<Option<T>, E>, result: Result<T, E>) -> bool {
    &&& replay is Ok ==> (match replay->Ok_0 { Some(value) => result == Ok(value), None => result == Err(original) })
    &&& replay is Err ==> result == Err(replay->Err_0)
}

pub open spec fn prepared_agent_result(lineage_matches: bool, live: bool, prepared_origin: bool, warm_conversation: bool, result: PreparedAgentAction) -> bool {
    let eligible = live && prepared_origin && warm_conversation;
    &&& (result is RefuseLineage) == !lineage_matches
    &&& (result is Skip) == (lineage_matches && !eligible)
    &&& (result is ValidateConversation) == (lineage_matches && eligible)
}

pub open spec fn agent_source_authority_result(allowed: bool, caller: &str, owner: &str, result: AgentSourceAuthority) -> bool {
    &&& (result is Forbidden) == !allowed
    &&& (result is NotFound) == (allowed && caller@ != owner@)
    &&& (result is Read) == (allowed && caller@ == owner@)
}

pub open spec fn agent_source_binding_result(expected: SourceLaunchIdentity, actual: SourceLaunchIdentity, resolved_agent: Option<&str>, agent: &str, result: bool) -> bool {
    let foreign = expected.launch_id@ != actual.launch_id@ || expected.owner@ != actual.owner@ || expected.trigger_id@ != actual.trigger_id@;
    let wrong_agent = resolved_agent is Some && resolved_agent->0@ != agent@;
    !result == (foreign || wrong_agent)
}

pub open spec fn launch_hash_parts_result(domain: LaunchHashDomain, value: &[u8], result: [&[u8]; 3]) -> bool {
    let namespace: Seq<u8> = if domain is CommandKey { b"cma.trigger-launch.command-key.v1"@ } else { b"cma.trigger-launch.request-fingerprint.v1"@ };
    &&& result@[0]@ == namespace
    &&& result@[1]@.len() == 1
    &&& result@[1]@[0] == 0
    &&& result@[2]@ == value@
}

pub open spec fn publisher_permission_result<E>(allowed: bool, forbidden: E, result: Result<(), E>) -> bool {
    &&& allowed ==> result == Ok(())
    &&& !allowed ==> result == Err(forbidden)
}

pub open spec fn publisher_standing_result<E>(standing: Result<bool, E>, result: Result<(), &'static str>) -> bool {
    &&& (result == Ok(())) == (standing == Ok(false))
    &&& standing == Ok(true) ==> result is Err && result->Err_0@ == "publisher is unavailable"@
    &&& standing is Err ==> result is Err && result->Err_0@ == "publisher standing is unavailable"@
}

pub open spec fn unmet_requirement_result(service: &str, requirements: &[(&str, bool)], result: bool) -> bool {
    result == exists|i: int| 0 <= i < requirements@.len() && (#[trigger] requirements@[i]).0@ == service@ && requirements@[i].1
}

pub open spec fn publisher_retired_result(result: LaunchResourceError) -> bool {
    &&& result.code@ == "trigger_retired"@
    &&& result.safe_detail@ == "The Trigger publisher is unavailable; choose another Trigger to start a new Launch"@
    &&& !result.retryable
}

pub open spec fn publisher_recheck_observation_result(original: Option<LaunchResourceError>, erasure: Result<bool, LaunchResourceError>, result: Result<LaunchResourceError, &'static str>) -> bool {
    &&& erasure == Ok(true) ==> result is Ok
        && result->Ok_0.code@ == "trigger_retired"@
        && result->Ok_0.safe_detail@ == "The Trigger publisher is unavailable; choose another Trigger to start a new Launch"@
        && !result->Ok_0.retryable
    &&& erasure == Ok(false) && original is Some ==> result == Ok(original->0)
    &&& erasure == Ok(false) && original is None ==> result is Err && result->Err_0@ == "frozen Trigger revision is unexpectedly missing"@
    &&& erasure is Err && erasure->Err_0.retryable ==> result == Ok(erasure->Err_0)
    &&& erasure is Err && !erasure->Err_0.retryable ==> result is Err && result->Err_0@ == "publisher erasure evidence is not usable"@
}

pub open spec fn same_optional_resource(expected: Option<&str>, actual: Option<&str>) -> bool {
    &&& (expected is Some) == (actual is Some)
    &&& expected is Some ==> expected->0@ == actual->0@
}

pub open spec fn launch_resource_identity_result(expected: LaunchResourceIdentity, actual: LaunchResourceIdentity, result: bool) -> bool {
    result == (expected.owner@ == actual.owner@
        && same_optional_resource(expected.sandbox, actual.sandbox)
        && same_optional_resource(expected.workspace, actual.workspace)
        && same_optional_resource(expected.agent, actual.agent))
}

pub open spec fn frozen_resource_pin_result(expected: LaunchProfilePin, actual: LaunchProfilePin, content_matches: bool, result: bool) -> bool {
    !result == (expected.id@ != actual.id@ || expected.revision != actual.revision || expected.digest@ != actual.digest@ || !content_matches)
}

pub open spec fn worker_fence_result(holder: &str, lease: Option<(&str, u64)>, result: Option<u64>) -> bool {
    let held = lease is Some && (lease->0).0@ == holder@;
    &&& (result is Some) == held
    &&& held ==> result == Some((lease->0).1)
}

pub open spec fn create_request_validation_result(key_valid: bool, origin: Option<&str>, result: CreateRequestValidation) -> bool {
    &&& (result is RefuseKey) == !key_valid
    &&& (result is Accept) == (key_valid && origin is None)
    &&& (result is ValidateOrigin) == (key_valid && origin is Some)
    &&& match result { CreateRequestValidation::ValidateOrigin(value) => value@ == origin->0@, _ => true }
}

pub open spec fn guild_grant_readiness_result<T>(request_workspace: &str, share_workspace: &str, active: bool, grant: Option<T>, result: GuildGrantReadiness<T>) -> bool {
    let belongs = request_workspace@ == share_workspace@;
    &&& (result is CheckGrant) == (belongs && active && grant is Some)
    &&& (result is GrantMissing) == (belongs && active && grant is None)
    &&& (result is ShareInactive) == (belongs && !active)
    &&& (result is WorkspaceMismatch) == !belongs
    &&& match result {
        GuildGrantReadiness::CheckGrant(value) => Some(value) == grant,
        GuildGrantReadiness::WorkspaceMismatch(value) | GuildGrantReadiness::ShareInactive(value) => value == grant,
        GuildGrantReadiness::GrantMissing => true,
    }
}

pub open spec fn guild_share_change_result(closed: bool, current: u64, expected: u64, result: GuildShareChange) -> bool {
    &&& (result is Proceed) == (!closed && expected == current)
    &&& (result is VersionConflict) == (!closed && expected != current)
    &&& (result is Closed) == closed
}

pub open spec fn guild_agent_owned_result(owner: &str, observed_owner: &str, present: bool, result: bool) -> bool {
    !result == (!present || owner@ != observed_owner@)
}

pub open spec fn guild_policy_limits_result<T>(enabled: bool, daily: Option<T>, total: Option<T>, result: Result<(T,T), GuildPolicyRefusal>) -> bool {
    &&& (result == Err(GuildPolicyRefusal::Disabled)) == !enabled
    &&& (result == Err(GuildPolicyRefusal::LimitsUnconfigured)) == (enabled && (daily is None || total is None))
    &&& (result is Ok) == (enabled && daily is Some && total is Some)
    &&& result is Ok ==> result->Ok_0 == (daily->0, total->0)
}

pub open spec fn guild_cool_seconds_result(step: u32, result: u64) -> bool {
    &&& step == 0 ==> result == 300
    &&& step == 1 ==> result == 600
    &&& step == 2 ==> result == 1200
    &&& step == 3 ==> result == 2400
    &&& step >= 4 ==> result == 3600
}

pub open spec fn guild_stop_origin_result(ended: Option<u64>, marked: Option<u64>, result: Option<u64>) -> bool {
    &&& (result is None) == (ended is None && marked is None)
    &&& result is Some ==> {
        &&& ended is Some ==> result->0 <= ended->0
        &&& marked is Some ==> result->0 <= marked->0
        &&& result == ended || result == marked
    }
}

pub open spec fn guild_question_hold_result(held: bool, halted: bool, fence: u64, result: bool) -> bool {
    !result == (!held || halted || fence == 0)
}

pub open spec fn guild_question_scope_result(expected: GuildQuestionTarget, observed: GuildQuestionObservation, result: bool) -> bool {
    let wrong = expected.owner@ != observed.owner@
        || expected.agent@ != observed.agent@
        || expected.share@ != observed.share@
        || expected.run@ != observed.run@
        || observed.turn != Some(expected.turn);
    !result == (wrong || !observed.started || observed.stopped)
}

pub open spec fn guild_question_grant_result(enabled: bool, handover: bool, grant_agent: &str, record_agent: &str, grant_owner: &str, record_owner: &str, grant_workspace: &str, workspace: &str, result: bool) -> bool {
    !result == (!enabled || handover || grant_agent@ != record_agent@ || grant_owner@ != record_owner@ || grant_workspace@ != workspace@)
}

pub open spec fn guild_question_text_result(bytes: &[u8], result: bool) -> bool {
    result == (0 < bytes@.len() <= 4096 && forall|i: int| 0 <= i < bytes@.len() ==> #[trigger] bytes@[i] != 0)
}

pub open spec fn guild_stop_target_result(grant: &str, recorded_grant: Option<&str>, started: bool, recorded_turn: Option<u64>, target_turn: Option<u64>, result: bool) -> bool {
    result == (started
        && recorded_grant is Some && recorded_grant->0@ == grant@
        && target_turn is Some && target_turn == recorded_turn)
}

pub open spec fn guild_gate_stop_result(interrupts: Option<bool>, waiting: bool, result: bool) -> bool {
    result == (interrupts is Some && (waiting || interrupts->0))
}

pub open spec fn guild_renewal_result(claiming_or_held: bool, confirmed: bool, result: bool) -> bool {
    !result == (!claiming_or_held || !confirmed)
}

pub open spec fn guild_retry_window_result(requested: u64, seconds_left: u64, renewal_due: bool, result: u64) -> bool {
    let waiting = renewal_due && seconds_left > 0;
    let deadline: int = if seconds_left > 15 { seconds_left as int - 15 } else { seconds_left as int };
    let end = if requested == 0 { 1 } else { requested as int };
    &&& result >= 1
    &&& result <= end
    &&& waiting ==> result <= deadline
    &&& result == end || waiting && result == deadline
}

pub open spec fn guild_question_replay_result<T>(requested_run: &str, observed_run: &str, previous: Option<(&str, T)>, fingerprint: &str, result: Result<T, GuildQuestionReplayError>) -> bool {
    let same_run = requested_run@ == observed_run@;
    &&& (result == Err(GuildQuestionReplayError::Lost)) == (!same_run || previous is None)
    &&& match previous {
        None => true,
        Some((stored, receipt)) => {
            &&& (result == Err(GuildQuestionReplayError::Conflict)) == (same_run && stored@ != fingerprint@)
            &&& (result == Ok(receipt)) == (same_run && stored@ == fingerprint@)
        }
    }
}

pub open spec fn stop_window_power(window: nat) -> int
    decreases window,
{
    if window == 0 { 1 } else { 2 * stop_window_power((window - 1) as nat) }
}

pub open spec fn guild_stop_window_result(since: u64, now: u64, r: u64) -> bool {
    let elapsed = if now >= since { now as int - since as int } else { 0 };
    let bucket = elapsed / 10 + 1;
    stop_window_power(r as nat) <= bucket < 2 * stop_window_power(r as nat)
}

pub open spec fn guild_ended_stop_result(ended: bool, end: Option<(bool, &str)>, result: Option<&str>) -> bool {
    &&& match end {
        Some((exhausted, at)) => {
            &&& (result is Some) == (ended && !exhausted)
            &&& result is Some ==> result->0 == at
        }
        None => result is None,
    }
}

pub open spec fn guild_owner_standing_result<Owner, Grant>(owner: Owner, grant: Grant, asked_at: &str, answer: Option<(bool, bool)>, result: GuildOwnerStanding<Owner, Grant>) -> bool {
    &&& (result is Unavailable) == (answer is None)
    &&& match answer {
        None => true,
        Some((present, disabled_since)) => {
            &&& (result == GuildOwnerStanding::WithdrawOwner { owner, asked_at }) == !present
            &&& (result == GuildOwnerStanding::WithdrawGrant { grant, asked_at }) == (present && disabled_since)
            &&& (result is Stands) == (present && !disabled_since)
        }
    }
}

pub open spec fn guild_retry_stop_result(receipt: GuildStopReceipt, asked_in: u64, window: u64, result: bool) -> bool {
    !result == ((receipt is InFlight) || (receipt is Delivered) || asked_in >= window)
}

pub open spec fn guild_stop_refusal_result(
    failure: GuildStopFailure,
    result: GuildStopDisposition,
) -> bool {
    &&& (result is Settled) == (
        failure is LedgerNotAdmissible || failure is LedgerNotFound || failure is LedgerStaleClaim
        || failure is LedgerIdempotencyConflict || failure is AccountDeletionInProgress
        || failure is AccessNotFound
    )
    &&& (result is Unavailable) == (
        failure is LedgerUnavailable || failure is LedgerCorrupt || failure is OwnerAgentSandboxMissing
        || failure is AccessForbidden || failure is AccessRevalidationRequired
        || failure is AccessUnsafeInteractiveShare || failure is AccessStore
        || failure is AccessMembership || failure is Authority
    )
}

pub open spec fn guild_share_refresh_result(share_version: u64, grant_version: Option<u64>, result: bool) -> bool {
    result == (grant_version is Some && share_version < grant_version->0)
}

pub open spec fn guild_share_moved_result(grant_version: u64, observed: Option<(u64, bool)>, result: bool) -> bool {
    !result == (observed is Some && ((observed->0).0 < grant_version || (observed->0).1))
}

pub open spec fn guild_exhaustion_limit_result(used_total: u64, total: Option<u32>, result: Option<u32>) -> bool {
    &&& (result is Some) == (total is Some && used_total >= total->0 as u64)
    &&& result is Some ==> result == total
}

pub open spec fn nyxid_service_rank_result(source: NyxidCredentialSource, active: bool, rank: u8) -> bool {
    &&& (rank == 6) == (source is OrganizationDenied)
    &&& !(source is OrganizationDenied) ==> {
        &&& rank < 6
        &&& (rank < 3) == active
        &&& (rank % 3 == 0) == (source is Personal)
        &&& (rank % 3 == 1) == (source is OrganizationAllowed)
        &&& (rank % 3 == 2) == (source is Unspecified)
    }
}

pub open spec fn nyxid_user_service_rows_result(rows: usize, result: bool) -> bool {
    !result == (rows > 1000)
}

pub open spec fn nyxid_path_prefix_result(bytes: &[u8], prefix: &[u8], result: bool) -> bool {
    result == (bytes@.len() >= prefix@.len()
        && forall|i: int| 0 <= i < prefix@.len() ==> #[trigger] bytes@[i] == prefix@[i])
}

pub open spec fn nyxid_retry_endpoint_result(get: bool, path: &[u8], result: Option<&str>) -> bool {
    let bytes = path@;
    let service = bytes =~= b"/api/v1/user-services"@;
    let readiness = bytes =~= b"/api/v1/assistant/readiness"@;
    let prefix = seq![b'/', b'a', b'p', b'i', b'/', b'v', b'1', b'/', b'k', b'e', b'y', b's', b'/'];
    let key = bytes.len() > prefix.len()
        && (forall|i: int| 0 <= i < prefix.len() ==> #[trigger] bytes[i] == prefix[i])
        && (forall|i: int| prefix.len() <= i < bytes.len() ==> #[trigger] bytes[i] != b'/');
    &&& (result == Some("user_services")) == (get && service)
    &&& (result == Some("readiness")) == (get && readiness)
    &&& (result == Some("credential")) == (get && !service && !readiness && key)
    &&& (result is None) == (!get || (!service && !readiness && !key))
}
}
