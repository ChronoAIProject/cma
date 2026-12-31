use cma_sandbox_domain::first_message_shape::{first_message_format_matches, first_message_shape_matches, FirstMessageFormat};
use vstd::prelude::{proof, proof_decl};
use vstd::string::StringSliceAdditionalSpecFns;
nyxid_lemmas! {}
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

pub open spec fn failure_result(
    state: WorkerLaunchState, retryable: bool, effect: Option<WorkerEffectState>, result: FailureDisposition,
) -> bool {
    let ready = state is Ready;
    let applied = effect is Some && effect->0 is Applied;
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

pub open spec fn resolve_agent_result<T>(
    effect: Option<WorkerEffectKind>, resolution: AgentResolution<T>, result: ResolveAgentAction<T>,
) -> bool {
    let agent_effect = effect is Some && effect->0 is CreateAgent;
    &&& (result is Create) == (agent_effect || (effect is None && resolution is Pending))
    &&& (result is ReadReused) == (effect is None && resolution is Reused)
    &&& match (resolution, result) {
        (AgentResolution::Reused(expected), ResolveAgentAction::ReadReused(observed)) => observed == expected,
        _ => true,
    }
    &&& (result is Refuse) == ((effect is Some && !agent_effect) || (effect is None && resolution is Created))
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

pub open spec fn worker_resolution_failure_result(observed: ResolutionFailure, result: LaunchResourceError) -> bool {
    match observed {
        ResolutionFailure::Unavailable => driver_failure_result(DriverFailureKind::DependencyUnavailable, result),
        ResolutionFailure::Corrupt => driver_failure_result(DriverFailureKind::ResourceCorrupt, result),
    }
}

pub open spec fn worker_connection_failure_result(observed: ConnectionLookupFailure, result: LaunchResourceError) -> bool {
    if observed is Unavailable {
        driver_failure_result(DriverFailureKind::DependencyUnavailable, result)
    } else if observed is Malformed {
        driver_failure_result(DriverFailureKind::ResourceCorrupt, result)
    } else {
        driver_failure_result(DriverFailureKind::ConnectionRefused, result)
    }
}

pub open spec fn worker_sandbox_failure_result(observed: SandboxDriverFailure, result: LaunchResourceError) -> bool {
    &&& observed is CredentialSetupRequired ==> driver_failure_result(DriverFailureKind::CredentialSetupRequired, result)
    &&& observed is GlobalCapacity ==> driver_failure_result(DriverFailureKind::GlobalSandboxCapacity, result)
    &&& observed is Unavailable ==> driver_failure_result(DriverFailureKind::DependencyUnavailable, result)
    &&& observed is InvalidState ==> driver_failure_result(DriverFailureKind::SandboxChanged, result)
    &&& observed is Limit ==> driver_failure_result(DriverFailureKind::SandboxLimit, result)
    &&& observed is Other ==> driver_failure_result(DriverFailureKind::SandboxRejected, result)
}

pub open spec fn worker_workspace_failure_result(observed: WorkspaceDriverFailure, result: LaunchResourceError) -> bool {
    &&& observed is Unavailable ==> driver_failure_result(DriverFailureKind::DependencyUnavailable, result)
    &&& observed is SandboxNotReady ==> driver_failure_result(DriverFailureKind::SandboxNotReady, result)
    &&& observed is Limit ==> driver_failure_result(DriverFailureKind::WorkspaceLimit, result)
    &&& observed is Other ==> driver_failure_result(DriverFailureKind::WorkspaceRejected, result)
}

pub open spec fn worker_agent_service_failure_result(observed: AgentDriverFailure, result: LaunchResourceError) -> bool {
    if observed is Unavailable || observed is WorkspaceNotReady || observed is ControlConflict {
        driver_failure_result(DriverFailureKind::DependencyUnavailable, result)
    } else if observed is SandboxNotReady {
        driver_failure_result(DriverFailureKind::SandboxNotReady, result)
    } else {
        driver_failure_result(if observed is Limit { DriverFailureKind::AgentLimit } else { DriverFailureKind::AgentRejected }, result)
    }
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

pub open spec fn worker_source_launch_identity_result(
    trigger: &str, source_trigger: &str, source: LaunchResourceIdentity,
    observed: LaunchResourceIdentity, matches: bool,
) -> bool {
    let hierarchy = launch_resource_identity_result(source, observed, true);
    &&& matches ==> trigger@ == source_trigger@ && hierarchy
    &&& trigger@ == source_trigger@ && hierarchy ==> matches
}

pub open spec fn worker_existing_agent_origin_result(
    origin: ExistingAgentOrigin, launch_trigger: &str, action: ExistingAgentOriginAction,
) -> bool {
    &&& (action is ReadSource) == (origin == ExistingAgentOrigin::WorkspaceProfile { warm: true })
    &&& match origin {
        ExistingAgentOrigin::Trigger { trigger, launch } => {
            let admitted = trigger@ == launch_trigger@ && worker_origin_text_result(launch, true);
            &&& (action is Validate) == admitted
            &&& (action is Refuse) == !admitted
        },
        _ => !(action is Validate || action is Refuse),
    }
}

pub open spec fn worker_profile_reference_result(
    expected: (&str, u32), loaded: (&str, u32), reuse: bool,
) -> bool {
    !reuse == (expected.0@ != loaded.0@ || expected.1 != loaded.1)
}

pub open spec fn worker_profile_digest_result(recorded: &str, computed: Option<&str>, matches: bool) -> bool {
    matches == (computed is Some && computed->0@ == recorded@)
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

pub open spec fn reusable_workspace_result(state: ReusableWorkspaceState, failed: bool, ready: Option<bool>, has_commit: bool, removed: bool, result: bool) -> bool {
    let live = !(state is Removed) && !removed;
    let coherent = failed == (state is Failed) && ready != Some(false);
    result == (live && coherent
        && ((state is Preparing) ==> ready is None)
        && ((state is Ready) ==> ready == Some(true) && has_commit))
}

pub open spec fn reusable_agent_result(state: ReusableAgentState, ready: Option<bool>, failure: bool, stopped: bool, stop_reason: bool, deleted: bool, result: bool) -> bool {
    let clean = !failure && !stopped && !stop_reason && !deleted;
    let established = state is Ready || state is Working || state is WaitingApproval || state is Paused;
    result == (clean && ((state is Starting && ready is None) || (established && ready == Some(true))))
}

pub open spec fn trigger_origin_match_result(expected: &str, origin: Option<(&str, bool)>, result: Result<bool, &str>) -> bool {
    let matches = origin is Some && (origin->0).0@ == expected@;
    &&& (result == Ok(false)) == !matches
    &&& (result == Ok(true)) == (matches && (origin->0).1)
    &&& (result == Err("matching Agent has an invalid Trigger launch origin")) == (matches && !(origin->0).1)
}

pub open spec fn live_placement_match_result(requested: &str, observed: &str, retired: bool, result: bool) -> bool {
    !result == (retired || requested@ != observed@)
}

pub open spec fn guild_authorization_route_result(grant: bool, request: GuildAuthorizationRequest, result: GuildAuthorizationRoute) -> bool {
    &&& (result is ExistingAuthorizer) == !grant
    &&& (result is Revoked) == (grant && request is Caller)
    &&& (result is GrantAuthorizer) == (grant && !(request is Caller))
}

pub open spec fn check_create_validation_result<E>(decision: CreateRequestValidation, invalid_key: E, result: Result<Option<&str>, E>) -> bool {
    &&& (result == Err(invalid_key)) == (decision is RefuseKey)
    &&& (result == Ok(None)) == (decision is Accept)
    &&& match decision { CreateRequestValidation::ValidateOrigin(origin) => result == Ok(Some(origin)), _ => true }
}

pub open spec fn discovery_lex_less(left: Seq<u8>, right: Seq<u8>) -> bool {
    ||| exists|i: int| 0 <= i < left.len() && i < right.len()
        && #[trigger] left[i] < right[i]
        && (forall|j: int| 0 <= j < i ==> #[trigger] left[j] == right[j])
    ||| left.len() < right.len()
        && (forall|i: int| 0 <= i < left.len() ==> #[trigger] left[i] == right[i])
}

pub open spec fn discovery_byte_order_result(left: &[u8], right: &[u8], result: bool) -> bool {
    result == discovery_lex_less(left@, right@)
}

pub open spec fn discovery_page_ids_result(ids: &[&[u8]], next: Option<&[u8]>, after: Option<&[u8]>, bound: usize, result: DiscoveryPage) -> bool {
    let fits = ids@.len() <= bound;
    let starts_after = after is None || ids@.len() == 0 || discovery_lex_less(after->0@, ids@[0]@);
    let ordered = starts_after && forall|i: int| 1 <= i < ids@.len() ==> discovery_lex_less(ids@[i-1]@, #[trigger] ids@[i]@);
    let valid_cursor = next is None || (ids@.len() > 0 && next->0@ =~= ids@[ids@.len()-1]@);
    &&& (result is RefuseBound) == !fits
    &&& (result is RefuseOrder) == (fits && !ordered)
    &&& (result is RefuseCursor) == (fits && ordered && !valid_cursor)
    &&& (result is Accept) == (fits && ordered && valid_cursor)
}

pub open spec fn launch_whitespace(value: u32) -> bool {
    (9 <= value <= 13) || (8192 <= value <= 8202)
        || set![32u32, 133, 160, 5760, 8232, 8233, 8239, 8287, 12288].contains(value)
}

pub open spec fn launch_text_has_nonblank(values: &[char]) -> bool {
    exists|i: int| 0 <= i < values@.len() && !launch_whitespace(#[trigger] values@[i] as u32)
}

pub open spec fn launch_nonblank_result(values: &[char], result: bool) -> bool {
    result == launch_text_has_nonblank(values)
}

pub open spec fn optional_launch_digest_result(digest: Option<&[u8]>, result: bool) -> bool {
    match digest {
        None => result,
        Some(bytes) => digest_result(bytes, result),
    }
}

pub open spec fn launch_acknowledgement_item(item: (&[char], usize)) -> bool {
    item.1 <= 128 && launch_text_has_nonblank(item.0)
}

pub open spec fn launch_acknowledgement_result(items: &[(&[char], usize)], result: bool) -> bool {
    result == (items@.len() <= 32
        && forall|i: int| 0 <= i < items@.len() ==> launch_acknowledgement_item(#[trigger] items@[i]))
}

pub open spec fn launch_connection_text_result(service: (&[char], usize), intent: (&[char], usize), launch_id: &[u8], result: bool) -> bool {
    let labelled = launch_id@.len() > 4 && launch_id@.subrange(0, 4) =~= seq![b'l', b'c', b'h', b'_'];
    result == (labelled && launch_text_has_nonblank(service.0) && service.1 <= 128
        && launch_text_has_nonblank(intent.0) && intent.1 <= 256)
}

pub open spec fn effect_id_control(c: char) -> bool {
    (c as u32) < 32 || 127 <= (c as u32) < 160
}

pub open spec fn effect_result_id_result(kind: WorkerEffectKind, value: &str, result: bool) -> bool {
    let bytes = value.spec_bytes();
    let prefix = match kind {
        WorkerEffectKind::CreateWorkspace => seq![b'w', b'k', b's', b'_'],
        WorkerEffectKind::CreateAgent => seq![b'a', b'g', b't', b'_'],
        _ => seq![b's', b'b', b'x', b'_'],
    };
    let eligible = 4 < bytes.len() <= 256 && bytes.subrange(0, 4) =~= prefix;
    let has_control = exists|i: int| 0 <= i < value@.len() && effect_id_control(#[trigger] value@[i]);
    &&& result ==> eligible
    &&& eligible && !has_control ==> result
    &&& result ==> !has_control
}

pub open spec fn effect_checkpoint_result(expected_id: &str, expected_owner: &str, observed_id: &str, observed_owner: &str, status: SandboxStatus, capture: bool, result: bool) -> bool {
    !result == (status != SandboxStatus::Active || !capture || expected_id@ != observed_id@ || expected_owner@ != observed_owner@)
}

pub open spec fn worker_dispatch_result(state: WorkerEffectState, result: bool) -> bool {
    !result == (state is Prepared || state is Applied)
}

pub open spec fn worker_effect_settlement_result(
    state: WorkerEffectState, action: Option<WorkerEffectSettlement>,
) -> bool {
    &&& (action is None) == (state is Prepared || state is Applied)
    &&& state is Executing ==> action == Some(WorkerEffectSettlement::MarkApplied)
    &&& state is RecoveryRequired ==> action == Some(WorkerEffectSettlement::Reconcile)
}

pub open spec fn worker_effect_kind_result(
    recorded: Option<WorkerEffectKind>, requested: WorkerEffectKind, allowed: bool,
) -> bool {
    !allowed == (recorded is Some && recorded->0 != requested)
}

pub open spec fn worker_effect_checkpoint_read_result(
    kind: WorkerEffectKind, state: Option<WorkerEffectState>, read: bool,
) -> bool {
    read == ((kind is CreateWorkspace || kind is CreateAgent)
        && state != Some(WorkerEffectState::Applied))
}

pub open spec fn worker_effect_readback_result(
    kind: WorkerEffectKind, input_protocol_present: bool, read: bool,
) -> bool {
    !read == (!(kind is CreateAgent) || !input_protocol_present)
}

pub open spec fn worker_effect_binding_revision_result(
    revision: u64, before: Option<&str>, after: Option<&str>, result: AgentBindingRevision,
) -> bool {
    let added = before is None && after is Some;
    &&& (result is Unchanged) == !added
    &&& (result is Exhausted) == (added && revision == u64::MAX)
    &&& (result is Added) == (added && revision < u64::MAX)
    &&& match result {
        AgentBindingRevision::Added(next) => next as int == revision as int + 1,
        _ => true,
    }
}

pub open spec fn worker_recorded_effect_result<T>(
    effect: Option<(WorkerEffectState, Option<T>)>, action: RecordedEffect<T>,
) -> bool {
    let applied = effect is Some && (effect->0).0 is Applied;
    &&& (action is Replay) == applied
    &&& (action is Begin) == (effect is Some && (effect->0).0 is Prepared)
    &&& applied ==> action == RecordedEffect::Replay((effect->0).1)
}

pub open spec fn worker_effect_recheck_checkpoint_result(code: &str, read: bool) -> bool {
    read == (code@ == "launch_sandbox_not_ready"@)
}

pub open spec fn worker_publisher_revision_result<T>(
    original: LaunchResourceError, revision: Result<Option<T>, LaunchResourceError>,
    action: PublisherRevisionCheck,
) -> bool {
    &&& (action is ReadErasure) == (revision is Ok)
    &&& revision is Ok && revision->Ok_0 is Some ==> action == PublisherRevisionCheck::ReadErasure(Some(original))
    &&& revision is Ok && revision->Ok_0 is None ==> action == PublisherRevisionCheck::ReadErasure(None)
    &&& revision is Err && revision->Err_0.retryable ==> action == PublisherRevisionCheck::Retry(revision->Err_0)
    &&& (action is Corrupt) == (revision is Err && !revision->Err_0.retryable)
}

pub open spec fn worker_wait_sandbox_effect_result(
    recorded: Option<WorkerEffectKind>, action: WaitSandboxAction,
) -> bool {
    &&& (action is Inspect) == (recorded is None)
    &&& (action is Replace) == (recorded == Some(WorkerEffectKind::CreateSandbox))
    &&& (action is Refuse) == (recorded == Some(WorkerEffectKind::CreateWorkspace)
        || recorded == Some(WorkerEffectKind::CreateAgent))
    &&& recorded == Some(WorkerEffectKind::ReviveSandbox)
        ==> action == WaitSandboxAction::Recover(SandboxRecoveryOperation::Revive)
    &&& recorded == Some(WorkerEffectKind::RepairSandboxServiceGrant)
        ==> action == WaitSandboxAction::Recover(SandboxRecoveryOperation::RepairServiceGrant)
}

pub open spec fn sandbox_grant_service_text(detail: &str) -> bool {
    let service = detail@;
    detail.spec_bytes().len() <= 256
        && (exists|i: int| 0 <= i < service.len() && !(#[trigger] service[i]).is_whitespace())
        && !(exists|i: int| 0 <= i < service.len() && effect_id_control(#[trigger] service[i]))
}

pub open spec fn worker_wait_sandbox_progress_result(
    status: SandboxStatus, reused: bool, failure: Option<(&str, &str)>, action: WaitSandboxProgress,
) -> bool {
    let terminal = status is Failed || status is Retiring || status is Retired;
    let repair = status is Failed && !reused && match failure {
        Some((class, detail)) => class@ == "service_not_granted"@ && sandbox_grant_service_text(detail),
        None => false,
    };
    &&& (action is RecordReady) == (status is Active)
    &&& (action is Revive) == (status is Paused)
    &&& (action is BlockReviving) == (status is Reviving)
    &&& (action is Replace) == (terminal && reused)
    &&& (action is RepairGrant) == repair
    &&& (action is Fail) == (terminal && !reused && !repair)
    &&& match (action, failure) {
        (WaitSandboxProgress::RepairGrant(id), Some((_, detail))) => id@ == detail@,
        _ => true,
    }
}

pub open spec fn worker_frozen_profile_source_result(publisher_deleted: bool, source: FrozenProfileSource) -> bool {
    (source is RetainedAdmission) == publisher_deleted
}

pub open spec fn worker_catalogue_profile_recheck_result(
    catalogue: bool, publisher_deleted: bool, code: &str, recheck: bool,
) -> bool {
    &&& recheck ==> catalogue && !publisher_deleted && code@ == "frozen_profile_missing"@
    &&& catalogue && !publisher_deleted && code@ == "frozen_profile_missing"@ ==> recheck
}

pub open spec fn worker_frozen_revision_observation_result<T, E>(
    observed: Result<Option<T>, E>, choice: FrozenRevisionObservation<T, E>,
) -> bool {
    &&& (choice is CheckErasure) == (observed is Ok && observed->Ok_0 is None)
    &&& observed is Ok && observed->Ok_0 is Some ==> choice == FrozenRevisionObservation::Found(observed->Ok_0->0)
    &&& observed is Err ==> choice == FrozenRevisionObservation::Refuse(observed->Err_0)
}

pub open spec fn worker_poll_delay_floor_result(
    state: WorkerLaunchState, configured_seconds: u64, floor: Option<u64>,
) -> bool {
    let raise = state is Ready && configured_seconds < 30;
    &&& (floor is Some) == raise
    &&& raise ==> floor == Some(30u64)
}

pub open spec fn worker_pause_observation_result(state: WorkerLaunchState, read: bool) -> bool {
    read == !(state is Ready)
}

pub open spec fn worker_control_failure_result<S, B>(
    block: Option<RetainedControlBlock<S, B>>, action: ControlReadFailure<S, B>,
) -> bool {
    &&& (action is Settle) == (block is None)
    &&& (action is RefreshAndReblock) == (block is Some && block->0 is Connection)
    &&& match block {
        Some(RetainedControlBlock::Connection(service)) => action == ControlReadFailure::RefreshAndReblock(service),
        Some(RetainedControlBlock::Other(reason)) => action == ControlReadFailure::Reblock(reason),
        None => true,
    }
}

pub open spec fn worker_sandbox_recovery_result(expected: &str, observed: &str, matches: bool) -> bool {
    matches == (expected@ == observed@)
}

pub open spec fn worker_caller_authority_result<T>(owner: T, authority: WorkerLaunchAuthority, caller: (T, Capability)) -> bool {
    &&& caller.0 == owner
    &&& authority is Visitor ==> caller.1 is LaunchTriggers
    &&& authority is SandboxCreator ==> caller.1 is CreateSandbox
}

pub open spec fn worker_sandbox_read_deferred_result(status: SandboxStatus, defer: bool) -> bool {
    &&& defer ==> status is Pausing
    &&& status is Pausing ==> defer
}

pub open spec fn worker_reviving_sandbox_result(
    id: &str, owner: &str, observed: Option<(&str, &str, SandboxStatus)>, resume: bool,
) -> bool {
    let available = observed is Some;
    let exact = available && (observed->0).0@ == id@ && (observed->0).1@ == owner@;
    let status = (observed->0).2;
    let settled = status is Active || status is Failed || status is Retiring || status is Retired;
    &&& resume ==> exact && settled
    &&& exact && settled ==> resume
}

pub open spec fn worker_sandbox_origin_result(
    origin: SandboxOriginView, reused: bool, launch: &str, publisher_deleted: bool,
    requested_machine: Option<bool>, image: Option<&str>, allowed: bool,
) -> bool {
    let lane = publisher_deleted || ((requested_machine == Some(true)) == (image is Some));
    let custody = match origin {
        SandboxOriginView::Manual => reused,
        SandboxOriginView::Lifecycle(operation) => reused && worker_origin_text_result(operation, true),
        SandboxOriginView::Trigger(source) => (reused && worker_origin_text_result(source, true))
            || (!reused && source@ == launch@),
    };
    &&& allowed ==> lane && custody
    &&& lane && custody ==> allowed
}

pub open spec fn sandbox_environment_entry_matches(expected: (&str, &str), observed: (&str, &str)) -> bool {
    expected.0@ == observed.0@ && expected.1@ == observed.1@
}

pub open spec fn ordered_sandbox_profile_text(expected: Seq<&str>, observed: Seq<&str>) -> bool {
    expected.len() == observed.len()
        && forall|i: int| 0 <= i < expected.len() ==> #[trigger] expected[i]@ == observed[i]@
}

pub open spec fn worker_sandbox_profile_result(
    expected: &SandboxProfileView, observed: &SandboxProfileView, allowed: bool,
) -> bool {
    let child_profiles = expected.workspace_profiles@;
    let actual_child_profiles = observed.workspace_profiles@;
    let variables = expected.environment_variables@;
    let actual_variables = observed.environment_variables@;
    let same_settings = frozen_resource_pin_result(expected.pin, observed.pin, true, true)
        && expected.cpu_millis == observed.cpu_millis
        && expected.memory_mib == observed.memory_mib
        && same_optional_resource(expected.runtime_image, observed.runtime_image)
        && expected.max_workspaces == observed.max_workspaces
        && expected.max_agents_per_workspace == observed.max_agents_per_workspace
        && ordered_sandbox_profile_text(expected.service_scopes@, observed.service_scopes@)
        && ordered_sandbox_profile_text(expected.software_install_commands@, observed.software_install_commands@)
        && child_profiles.len() == actual_child_profiles.len()
        && (forall|i: int| 0 <= i < child_profiles.len() ==> worker_workspace_agent_reference(#[trigger] child_profiles[i], actual_child_profiles[i]))
        && variables.len() == actual_variables.len()
        && (forall|i: int| 0 <= i < variables.len() ==> sandbox_environment_entry_matches(#[trigger] variables[i], actual_variables[i]));
    let same_access = expected.managed_model_access == observed.managed_model_access;
    &&& allowed ==> same_settings && same_access
    &&& same_settings && same_access ==> allowed
}

pub open spec fn worker_service_repair_prefix(
    service: &str, required: Seq<&str>, end: int, found: Option<usize>,
) -> bool {
    &&& found is Some ==> (found->0 as int) < end && required[found->0 as int]@ == service@
    &&& forall|i: int| 0 <= i < end && (#[trigger] required[i])@ == service@
        ==> found is Some && found->0 as int == i
}

pub open spec fn worker_service_repair_scope_result(service: &str, required: &[&str], allowed: bool) -> bool {
    let present = exists|i: int| 0 <= i < required@.len() && (#[trigger] required@[i])@ == service@;
    let duplicate = exists|i: int, j: int| 0 <= i < j < required@.len()
        && (#[trigger] required@[i])@ == service@ && (#[trigger] required@[j])@ == service@;
    &&& allowed ==> present && !duplicate
    &&& present && !duplicate ==> allowed
}

pub open spec fn worker_service_repair_observation_result<T>(
    service: &str, observed: &[(&str, WorkerServiceStatus<T>)], action: WorkerServiceRepair<T>,
) -> bool {
    let exact = observed@.len() == 1 && observed@[0].0@ == service@;
    &&& (action is Repair) == (exact && observed@[0].1 is Satisfied)
    &&& !exact ==> action == WorkerServiceRepair::Block(None)
    &&& match observed@[0].1 {
        WorkerServiceStatus::Unmet(state) => exact ==> action == WorkerServiceRepair::Block(Some(state)),
        _ => true,
    }
}

pub open spec fn worker_existing_conversation_slots_result<S, W, A>(
    sandbox: WorkerResourceAssignment<S>, workspace: WorkerResourceAssignment<W>,
    agent: WorkerResourceAssignment<A>, delivery: FirstMessageDelivery, target: Option<(S, W, A)>,
) -> bool {
    let retained = sandbox is Reused && workspace is Reused && agent is Reused && delivery is Completed;
    &&& (target is Some) == retained
    &&& match (sandbox, workspace, agent) {
        (WorkerResourceAssignment::Reused(s), WorkerResourceAssignment::Reused(w), WorkerResourceAssignment::Reused(a)) =>
            retained ==> target == Some((s, w, a)),
        _ => true,
    }
}

pub open spec fn worker_frozen_context_key_result(
    cached: FrozenContextKeyView, requested: FrozenContextKeyView, same: bool,
) -> bool {
    let same_target = match (cached.existing, requested.existing) {
        (None, None) => true,
        (Some((s, w, a)), Some((other_s, other_w, other_a))) =>
            s@ == other_s@ && w@ == other_w@ && a@ == other_a@,
        _ => false,
    };
    &&& same ==> cached.launch@ == requested.launch@ && cached.frozen_revision@ == requested.frozen_revision@ && same_target
    &&& cached.launch@ == requested.launch@ && cached.frozen_revision@ == requested.frozen_revision@ && same_target ==> same
}

pub open spec fn worker_resolve_sandbox_result<T>(
    recorded: Option<WorkerEffectKind>, assignment: WorkerResourceAssignment<T>,
    action: ResolveSandboxAction<T>,
) -> bool {
    let revival = recorded == Some(WorkerEffectKind::ReviveSandbox) && assignment is Reused;
    let assigned_read = recorded is None && assignment is Reused;
    &&& (action is Create) == (recorded == Some(WorkerEffectKind::CreateSandbox)
        || recorded is None && assignment is Pending)
    &&& (action is Revive) == revival
    &&& (action is ReadReused) == assigned_read
    &&& match assignment {
        WorkerResourceAssignment::Reused(id) =>
            (revival ==> action == ResolveSandboxAction::Revive(id))
                && (assigned_read ==> action == ResolveSandboxAction::ReadReused(id)),
        _ => true,
    }
}

pub open spec fn worker_assigned_resource_result<T>(
    assignment: WorkerResourceAssignment<T>, target: Option<(T, bool)>,
) -> bool {
    &&& (target is None) == (assignment is Pending)
    &&& match assignment {
        WorkerResourceAssignment::Reused(id) => target == Some((id, true)),
        WorkerResourceAssignment::Created(id) => target == Some((id, false)),
        WorkerResourceAssignment::Pending => true,
    }
}

pub open spec fn worker_new_resource_result<T>(
    assignment: WorkerResourceAssignment<T>, replacing: bool, target: Result<Option<T>, ()>,
) -> bool {
    &&& (target is Ok) == (replacing && assignment is Reused || !replacing && assignment is Pending)
    &&& !replacing && target is Ok ==> target == Ok(None)
    &&& match assignment {
        WorkerResourceAssignment::Reused(id) => replacing ==> target == Ok(Some(id)),
        _ => true,
    }
}

pub open spec fn worker_resolve_workspace_result<T>(
    recorded: Option<WorkerEffectKind>, assignment: WorkerResourceAssignment<T>,
    action: ResolveWorkspaceAction<T>,
) -> bool {
    &&& (action is Create) == (recorded == Some(WorkerEffectKind::CreateWorkspace)
        || recorded is None && assignment is Pending)
    &&& (action is ReadReused) == (recorded is None && assignment is Reused)
    &&& match assignment {
        WorkerResourceAssignment::Reused(id) => recorded is None ==> action == ResolveWorkspaceAction::ReadReused(id),
        _ => true,
    }
}

pub open spec fn worker_wait_workspace_target_result<T>(
    recorded: Option<WorkerEffectKind>, assignment: WorkerResourceAssignment<T>,
    target: WaitWorkspaceTarget<T>,
) -> bool {
    &&& (target is Replace) == (recorded == Some(WorkerEffectKind::CreateWorkspace))
    &&& (target is Read) == (recorded is None && !(assignment is Pending))
    &&& match assignment {
        WorkerResourceAssignment::Reused(id) => recorded is None ==> target == WaitWorkspaceTarget::Read { id, reused: true },
        WorkerResourceAssignment::Created(id) => recorded is None ==> target == WaitWorkspaceTarget::Read { id, reused: false },
        WorkerResourceAssignment::Pending => true,
    }
}

pub open spec fn worker_wait_workspace_action_result(
    status: WorkspaceStatus, reused: bool, action: WaitWorkspaceAction,
) -> bool {
    let terminal = status is Failed || status is Removing || status is Removed;
    &&& (action is Ready) == (status is Ready)
    &&& (action is Defer) == (status is Preparing)
    &&& (action is Replace) == (terminal && reused)
    &&& (action is Fail) == (terminal && !reused)
}

pub open spec fn worker_workspace_origin_result(
    origin: WorkspaceOriginView, reused: bool, launch: &str, profile: (&str, u32), allowed: bool,
) -> bool {
    if reused {
        match origin {
            WorkspaceOriginView::Manual => allowed,
            WorkspaceOriginView::Profile(reference) => allowed == (reference is Some
                && (reference->0).0@ == profile.0@ && (reference->0).1 == profile.1),
            WorkspaceOriginView::Trigger(value) | WorkspaceOriginView::Lifecycle(value) =>
                worker_origin_text_result(value, allowed),
        }
    } else {
        allowed == match origin {
            WorkspaceOriginView::Trigger(value) => value@ == launch@,
            _ => false,
        }
    }
}

pub open spec fn worker_discover_workspace_result<W, S>(
    workspace: WorkerResourceAssignment<W>, reuse_policy: WorkerWorkspaceReuse,
    sandbox: WorkerResourceAssignment<S>, target: (&str, u32),
    nested: &[(&str, u32)], discover: bool,
) -> bool {
    let installed = exists|i: int| 0 <= i < nested@.len()
        && worker_workspace_agent_reference(target, #[trigger] nested@[i]);
    discover == (workspace is Pending && (reuse_policy is ReuseExisting || (sandbox is Created && installed)))
}

pub open spec fn workspace_locations_equal(
    expected: WorkspaceLocationView, actual: WorkspaceLocationView,
) -> bool {
    match (expected, actual) {
        (WorkspaceLocationView::RepositorySnapshot { url, reference, connection_id },
         WorkspaceLocationView::RepositorySnapshot { url: loaded_url, reference: loaded_ref, connection_id: loaded_connection }) =>
            url@ == loaded_url@ && same_optional_resource(reference, loaded_ref)
                && same_optional_resource(connection_id, loaded_connection),
        (WorkspaceLocationView::PublicRepositorySnapshot { url, commit, operation_id },
         WorkspaceLocationView::PublicRepositorySnapshot { url: loaded_url, commit: loaded_commit, operation_id: loaded_operation }) =>
            url@ == loaded_url@ && commit@ == loaded_commit@ && operation_id@ == loaded_operation@,
        (WorkspaceLocationView::GitRepository { url, reference },
         WorkspaceLocationView::GitRepository { url: loaded_url, reference: loaded_ref }) =>
            url@ == loaded_url@ && same_optional_resource(reference, loaded_ref),
        (WorkspaceLocationView::Directory { name }, WorkspaceLocationView::Directory { name: loaded_name }) =>
            name@ == loaded_name@,
        _ => false,
    }
}

pub open spec fn worker_workspace_agent_reference(expected: (&str, u32), loaded: (&str, u32)) -> bool {
    expected.0@ == loaded.0@ && expected.1 == loaded.1
}

pub open spec fn worker_workspace_profile_result(
    expected: &WorkspaceProfileView, actual: &WorkspaceProfileView, matches: bool,
) -> bool {
    let commands = expected.setup_commands@;
    let actual_commands = actual.setup_commands@;
    let agents = expected.agent_profiles@;
    let actual_agents = actual.agent_profiles@;
    let same_content = frozen_resource_pin_result(expected.pin, actual.pin, true, true)
        && expected.name@ == actual.name@
        && commands.len() == actual_commands.len()
        && (forall|i: int| 0 <= i < commands.len() ==> #[trigger] commands[i]@ == actual_commands[i]@)
        && agents.len() == actual_agents.len()
        && (forall|i: int| 0 <= i < agents.len() ==> worker_workspace_agent_reference(#[trigger] agents[i], actual_agents[i]));
    let same_location = workspace_locations_equal(expected.location, actual.location);
    &&& same_content && same_location ==> matches
    &&& matches ==> same_content && same_location
}

pub open spec fn worker_retained_agent_recovery_result(
    state: Option<WorkerEffectState>, action: RetainedAgentRecovery,
) -> bool {
    &&& (action is Retire) == (state is None)
    &&& (action is KeepApplied) == (state == Some(WorkerEffectState::Applied))
    &&& (action == RetainedAgentRecovery::Record { reconcile: true })
        == (state == Some(WorkerEffectState::RecoveryRequired))
}

pub open spec fn worker_retained_agent_receipt_result(
    state: WorkerEffectState, retained: Option<&str>, admitted: &str, matches: bool,
) -> bool {
    !matches == (state is Applied && (retained is None || retained->0@ != admitted@))
}

pub open spec fn worker_retained_admission_result(
    step: WorkerLaunchStep, kind: WorkerEffectKind, state: WorkerEffectState, allowed: bool,
) -> bool {
    allowed == (step is ResolveAgent && kind is CreateAgent
        && (state is Applied || state is RecoveryRequired || state is Executing))
}

pub open spec fn worker_assigned_agent_id_result(expected: &str, observed: &str, matches: bool) -> bool {
    matches == (expected@ == observed@)
}

pub open spec fn launch_enabled_result<E>(enabled: bool, disabled: E, result: Result<(), E>) -> bool {
    &&& (result == Ok(())) == enabled
    &&& (result == Err(disabled)) == !enabled
}

pub open spec fn launch_machine_result<E>(machine: bool, permitted: bool, forbidden: E, result: Result<(), E>) -> bool {
    let denied = machine && !permitted;
    &&& (result == Err(forbidden)) == denied
    &&& (result == Ok(())) == !denied
}

pub open spec fn launch_published_result<E>(published: bool, retired: E, result: Result<(),E>) -> bool {
    &&& (result == Ok(())) == published
    &&& (result == Err(retired)) == !published
}

pub open spec fn launch_replay_result<E>(stored: &str, requested: &str, conflict: E, result: Result<bool,E>) -> bool {
    &&& (result == Ok(false)) == (stored@ == requested@)
    &&& (result == Err(conflict)) == (stored@ != requested@)
}

pub open spec fn launch_lookup_result<T,E>(observed: Option<T>, missing: E, result: Result<T,E>) -> bool {
    &&& (result == Err(missing)) == (observed is None)
    &&& observed is Some ==> result == Ok(observed->0)
}

pub open spec fn launch_startable_result<E>(draft: bool, refusal: E, result: Result<(),E>) -> bool {
    &&& (result == Ok(())) == draft
    &&& (result == Err(refusal)) == !draft
}

pub open spec fn launch_start_consent_mapping_result<E>(decision: StartConsent, missing: E, replacement: E, result: Result<bool,E>) -> bool {
    &&& (result == Ok(false)) == (decision is RequireReview)
    &&& (result == Ok(true)) == (decision is UseRecorded)
    &&& (decision is RefuseMissingPublisherReview) ==> result == Err(missing)
    &&& (decision is RefuseReplacement) ==> result == Err(replacement)
}


pub open spec fn frozen_profile_observation(expected: (&str, u32), value: FrozenProfileObservation) -> bool {
    &&& expected.0@ == value.id@
    &&& expected.1 == value.revision
    &&& value.computed_digest is Some && value.computed_digest->0@ == value.digest@
}

pub open spec fn frozen_launch_inputs_result<E>(revision: &str, expected_revision: &str, expected: &[(&str, u32)], observed: &[FrozenProfileObservation], corrupt: E, result: Result<(), E>) -> bool {
    let exact = revision@ == expected_revision@ && expected@.len() == observed@.len()
        && forall|i: int| 0 <= i < expected@.len() ==> frozen_profile_observation(#[trigger] expected@[i], observed@[i]);
    &&& (result == Ok(())) == exact
    &&& (result == Err(corrupt)) == !exact
}


pub open spec fn worker_resource_origin_result(origin: WorkerResourceOrigin, reused: bool, launch: &str, result: bool) -> bool {
    let same_launch = match origin { WorkerResourceOrigin::Trigger { launch: source, .. } => source@ == launch@, _ => false };
    let retainable = match origin {
        WorkerResourceOrigin::Manual => true,
        WorkerResourceOrigin::Lifecycle { valid } | WorkerResourceOrigin::Trigger { valid, .. } => valid,
        WorkerResourceOrigin::Profile { matches } => matches,
    };
    result == (reused && retainable || !reused && same_launch)
}

pub open spec fn worker_origin_text_result(value: &str, result: bool) -> bool {
    let scalars = value@;
    let nonblank = exists|i: int| 0 <= i < scalars.len() && !(#[trigger] scalars[i]).is_whitespace();
    let control = exists|i: int| 0 <= i < scalars.len() && effect_id_control(#[trigger] scalars[i]);
    result == (value.spec_bytes().len() <= 128 && nonblank && !control)
}

pub open spec fn worker_agent_origin_result(
    origin: Option<(&str, &str)>, reused: bool, trigger: &str, launch: &str, result: bool,
) -> bool {
    match origin {
        None => result == reused,
        Some((scope, source)) => {
            if scope@ != trigger@ {
                !result
            } else if reused {
                worker_origin_text_result(source, result)
            } else {
                result == (source@ == launch@)
            }
        },
    }
}

pub open spec fn worker_ready_agent_origin_result(
    reused: bool, origin: Option<(&str, &str)>, trigger: &str, result: bool,
) -> bool {
    if reused {
        result
    } else {
        match origin {
            Some((scope, source)) if scope@ == trigger@ => worker_origin_text_result(source, result),
            _ => !result,
        }
    }
}


pub open spec fn guild_marked_turn_result(waiting: bool, stop: Option<bool>, result: GuildMarkedTurnAction) -> bool {
    &&& (result is Wait) == (waiting && stop is None)
    &&& (result is RefuseWaiting) == (waiting && stop is Some)
    &&& (result is Interrupt) == (!waiting && stop == Some(true))
    &&& (result is LiftAndTime) == (!waiting && stop == Some(false))
    &&& (result is Time) == (!waiting && stop is None)
}

pub open spec fn guild_exhaustion_settlement_result(total: u32, open_use: bool, result: Option<u32>) -> bool {
    &&& (result is None) == open_use
    &&& result is Some ==> result == Some(total)
}

pub open spec fn guild_standing_refusal_result<E>(withheld: bool, handover: bool, revoked: E, unavailable: E, result: Result<(),E>) -> bool {
    &&& (result == Ok(())) == (!withheld && !handover)
    &&& withheld ==> result == Err(revoked)
    &&& !withheld && handover ==> result == Err(unavailable)
}


pub open spec fn launch_key_prefix_result(value: &[u8], prefix: &[u8], result: bool) -> bool {
    result == (prefix@.len() <= value@.len() && forall|i: int| 0 <= i < prefix@.len() ==> #[trigger] value@[i] == prefix@[i])
}

pub open spec fn agent_creation_namespace_result(
    kind: AgentCreationKind<'_>, key: &[u8], result: Option<&str>,
) -> bool {
    match kind {
        AgentCreationKind::Manual => result == Some("manual:"),
        AgentCreationKind::Lifecycle(operation) => {
            &&& worker_origin_text_result(operation, result is Some)
            &&& (result is Some) ==> result == Some("lifecycle:")
        },
        AgentCreationKind::WorkspaceProfile => result == Some("workspace-profile:"),
        AgentCreationKind::Trigger => {
            let profile = launch_key_prefix_result(key, b"trigger-profile:", true);
            result == Some(if profile { "trigger-profile:" } else { "trigger:" })
        },
    }
}

pub open spec fn agent_creation_key_result(expected: Option<&str>, stored: &str, result: bool) -> bool {
    result == (expected is Some && expected->0@ == stored@)
}


pub open spec fn agent_creation_key_parts_result(
    stored: &[u8], namespace: &[u8], suffix: Option<&[u8]>, result: bool,
) -> bool {
    result == (suffix is Some
        && stored@.len() >= namespace@.len()
        && stored@.take(namespace@.len() as int) =~= namespace@
        && stored@.skip(namespace@.len() as int) =~= suffix->0@)
}

pub open spec fn worker_message_binding_result(expected: FirstMessageCommandEvidence, observed: FirstMessageCommandEvidence, result: bool) -> bool {
    result == (same_optional_resource(expected.launch, observed.launch) && expected.agent@ == observed.agent@ && expected.command@ == observed.command@ && same_optional_resource(expected.response, observed.response))
}

pub open spec fn worker_required_message_binding_result(
    expected: FirstMessageCommandEvidence<'_>, observed: Option<FirstMessageCommandEvidence<'_>>, result: bool,
) -> bool {
    match observed {
        Some(binding) => worker_message_binding_result(expected, binding, result),
        None => !result,
    }
}

pub open spec fn worker_first_message_result<E>(erased: bool, prompt: &str, key: &str,
    observed: Option<FirstMessageObservation<'_>>, refusal: E, result: Result<(), E>,
) -> bool {
    let allowed = match observed {
        None => erased || prompt@.len() == 0,
        Some(evidence) => first_message_format_matches(FirstMessageFormat::Record(evidence.record, evidence.computed_digest), true)
            && first_message_shape_matches(&evidence.record.delivery, true)
            && evidence.record.origin_key@ == key@
            && (erased || (prompt@.len() > 0 && evidence.record.text@ == prompt@)),
    };
    &&& (result == Ok(())) == allowed
    &&& (result == Err(refusal)) == !allowed
}

pub open spec fn statistics_row_result(key: Option<&str>, counts: LaunchCounts, duplicate: bool, known: bool, result: Option<StatisticsRowRefusal>) -> bool {
    let eligible = counts.ready <= counts.launches;
    &&& (result == Some(StatisticsRowRefusal::ReadyExceedsLaunches)) == !eligible
    &&& (result == Some(StatisticsRowRefusal::DuplicatePlacement)) == (eligible && duplicate && key is Some)
    &&& (result == Some(StatisticsRowRefusal::DuplicateUnattributed)) == (eligible && duplicate && key is None)
    &&& (result is None) == (eligible && !duplicate && (key is None || known))
    &&& eligible && !duplicate && !known && key is Some ==> result == Some(StatisticsRowRefusal::UnknownPlacement(key->0))
}


pub open spec fn statistics_prefix_counts(rows: Seq<LaunchCounts>, count: nat) -> (int,int)
    decreases count,
{
    if count == 0 { (0, 0) } else {
        let previous = statistics_prefix_counts(rows,(count-1) as nat);
        (previous.0 + rows[count-1].launches as int, previous.1 + rows[count-1].ready as int)
    }
}

pub open spec fn statistics_prefix_fits(rows: Seq<LaunchCounts>, count: nat) -> bool {
    let total = statistics_prefix_counts(rows,count);
    total.0 <= u64::MAX && total.1 <= u64::MAX
}

pub open spec fn statistics_first_overflow(rows: Seq<LaunchCounts>, i: nat) -> bool {
    0 < i <= rows.len() && !statistics_prefix_fits(rows,i)
        && forall|j:nat| j < i ==> #[trigger] statistics_prefix_fits(rows, j)
}

pub open spec fn statistics_reconcile_counts_result(expected: LaunchCounts, rows: &[LaunchCounts], result: Result<(), StatisticsTotalRefusal>) -> bool {
    let all_fit = forall|i:nat| i <= rows@.len() ==> #[trigger] statistics_prefix_fits(rows@, i);
    let totals = statistics_prefix_counts(rows@, rows@.len());
    let matched = totals == (expected.launches as int, expected.ready as int);
    &&& (result == Ok(())) == (all_fit && matched)
    &&& (result == Err(StatisticsTotalRefusal::CounterDrift)) == (all_fit && !matched)
    &&& (result == Err(StatisticsTotalRefusal::LaunchOverflow)) == (exists|i:nat| #[trigger] statistics_first_overflow(rows@,i) && statistics_prefix_counts(rows@,i).0 > u64::MAX)
    &&& (result == Err(StatisticsTotalRefusal::ReadyOverflow)) == (exists|i:nat| #[trigger] statistics_first_overflow(rows@,i) && statistics_prefix_counts(rows@,i).0 <= u64::MAX && statistics_prefix_counts(rows@,i).1 > u64::MAX)
}


pub open spec fn connection_metadata_row(requested: Seq<&str>, rows: Seq<(&str,bool)>, i: int) -> bool {
    let id = rows[i].0@;
    &&& rows[i].1
    &&& exists|j:int| 0 <= j < requested.len() && #[trigger] requested[j]@ == id
    &&& forall|j:int| 0 <= j < i ==> (#[trigger] rows[j]).0@ != id
}

pub open spec fn connection_metadata_rows_result(requested: &[&str], rows: &[(&str,bool)], result: bool) -> bool {
    result == (rows@.len() <= requested@.len() && forall|i:int| 0 <= i < rows@.len() ==> #[trigger] connection_metadata_row(requested@,rows@,i))
}

pub open spec fn handoff_provider_result<State,Error>(observed: HandoffProviderObservation<State,Error>, failed: State, result: Result<State,Error>) -> bool {
    match observed {
        HandoffProviderObservation::State(state) => result == Ok(state),
        HandoffProviderObservation::Missing | HandoffProviderObservation::Refused => result == Ok(failed),
        HandoffProviderObservation::Dependency(error) => result == Err(error),
    }
}


pub open spec fn guild_run_start_result<Time>(state: GuildRunStart<Time>, result: Result<Option<Time>,&str>) -> bool {
    &&& (result == Ok(None)) == (state is Allowed)
    &&& (result == Err("guild_launch_grant_mismatch")) == (state is NotCovered)
    &&& (result == Err("guild_launch_grant_expired")) == (state is Expired)
    &&& (result == Err("guild_launch_total_limit_reached")) == (state is TotalLimit)
    &&& match state { GuildRunStart::DailyLimit(at) => result == Ok(Some(at)), _ => true }
}


pub open spec fn owned_launch_snapshot_result(id: &str, owner: &str, observed_id: &str, observed_owner: &str, result: bool) -> bool {
    !result == (id@ != observed_id@ || owner@ != observed_owner@)
}


pub open spec fn guild_stopped_run_result(cause: GuildStoppedCause, halted: bool, grant_ended: bool, result: GuildStoppedRun) -> bool {
    &&& (result is Silent) == (cause is Withdrawn && !halted)
    &&& (result is Waiting) == (cause is ApprovalOverdue)
    &&& (result == GuildStoppedRun::GiveBack("workspace_stopped")) == (cause is Withdrawn && halted)
    &&& (result == GuildStoppedRun::GiveBack("unreachable")) == (cause is Unreachable)
    &&& (result == GuildStoppedRun::GiveBack("grant_ended")) == (cause is Other && grant_ended)
    &&& (result is Interrupted) == (cause is Other && !grant_ended)
}


pub open spec fn discovered_workspace_target_result(expected: DiscoveredWorkspaceTarget, observed: DiscoveredWorkspaceTarget, status: WorkspaceStatus, result: bool) -> bool {
    !result == (status == WorkspaceStatus::Removed || expected.owner@ != observed.owner@ || !same_optional_resource(expected.sandbox, observed.sandbox) || expected.profile_id@ != observed.profile_id@ || expected.revision != observed.revision)
}


pub open spec fn guild_refused_run_result(refused: &str, halted: bool, unstarted: bool, fallback: (&str,bool), result: GuildTurnSettlement) -> bool {
    let task_rejected = refused@ == "guild_launch_task_rejected"@;
    &&& task_rejected ==> result == GuildTurnSettlement::Failed { code: "task_rejected", again: false }
    &&& !task_rejected && halted ==> result == GuildTurnSettlement::GivenBack { why: "workspace_stopped", counts: false }
    &&& !task_rejected && !halted && unstarted ==> result == GuildTurnSettlement::GivenBack { why: "not_started", counts: false }
    &&& !task_rejected && !halted && !unstarted ==> result == GuildTurnSettlement::GivenBack { why: fallback.0, counts: fallback.1 }
}

pub open spec fn guild_ended_run_result(outcome: GuildEndedOutcome, result: GuildTurnSettlement) -> bool {
    match outcome {
        GuildEndedOutcome::Completed { answer_usable } => {
            &&& (result is Finished) == answer_usable
            &&& !answer_usable ==> result == GuildTurnSettlement::Failed { code: "output_incomplete", again: false }
        }
        GuildEndedOutcome::Interrupted => result == GuildTurnSettlement::Failed { code: "interrupted", again: false },
        GuildEndedOutcome::Failed { needs_person, revoked, budget_unavailable, word } => {
            let again = !needs_person && !revoked;
            &&& needs_person ==> result == GuildTurnSettlement::Failed { code: "needs_person", again }
            &&& !needs_person && (budget_unavailable || word is None) ==> result == GuildTurnSettlement::Failed { code: "turn_failed", again }
            &&& !needs_person && !budget_unavailable && word is Some ==> result == GuildTurnSettlement::Failed { code: word->0, again }
        }
    }
}

pub open spec fn statistics_key_view(key: Option<&str>) -> Option<Seq<char>> {
    match key { Some(id) => Some(id@), None => None }
}

pub open spec fn statistics_keys_grouped(entries: Seq<(Option<&str>,Option<usize>)>) -> bool {
    forall|left:int, middle:int, right:int|
        #![trigger entries[left], entries[middle], entries[right]]
        0 <= left < middle < right < entries.len()
        && statistics_key_view(entries[left].0) == statistics_key_view(entries[right].0)
        ==> statistics_key_view(entries[middle].0) == statistics_key_view(entries[left].0)
}

pub open spec fn statistics_key_observation(entries: Seq<(Option<&str>,Option<usize>)>, i: int, flags: (bool,bool)) -> bool {
    &&& flags.0 == (exists|j:int| 0 <= j < i && #[trigger] statistics_key_view(entries[j].0) == statistics_key_view(entries[i].0) && entries[j].1 is Some)
    &&& flags.1 == (exists|j:int| 0 <= j < i && #[trigger] statistics_key_view(entries[j].0) == statistics_key_view(entries[i].0) && entries[j].1 is None)
}

pub open spec fn statistics_key_observations_result(entries: &[(Option<&str>,Option<usize>)], flags: Vec<(bool,bool)>) -> bool {
    &&& flags@.len() == entries@.len()
    &&& forall|i:int| 0 <= i < entries@.len() ==> statistics_key_observation(entries@,i,#[trigger] flags@[i])
}

pub open spec fn guild_open_use_binding_result(grant: &str, observed: Option<&str>, result: bool) -> bool {
    result == (observed is Some && observed->0@ == grant@)
}

pub open spec fn guild_approval_wait_result(turn: Option<u64>, awaiting: Option<u64>, since: Option<&str>, result: GuildApprovalWait) -> bool {
    let waiting = turn is Some && awaiting == turn;
    &&& (result is Record) == (waiting && since is None)
    &&& (result is Ignore) == (!waiting && since is None)
    &&& waiting && since is Some ==> result == GuildApprovalWait::Check(since->0)
    &&& !waiting && since is Some ==> result == GuildApprovalWait::Resume(since->0)
}

pub open spec fn guild_approval_overdue_result(now: u64, since: u64, limit: u64, result: bool) -> bool {
    result == (limit == 0 || now as int >= since as int + limit as int)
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

pub open spec fn nyxid_http_status_result(status: u16, missing: bool, result: NyxidHttpStatus) -> bool {
    let success = 200 <= status < 300;
    let absent = missing && status == 404;
    let unavailable = 500 <= status < 600 || set![408u16,425,429].contains(status);
    &&& (result is Success) == success
    &&& (result is NotFound) == absent
    &&& (result is Unavailable) == unavailable
    &&& (result is Refused) == (!success && !absent && !unavailable)
}

pub open spec fn nyxid_optional_text(text: Option<&str>, value: &str) -> bool {
    text is Some && text->0@ == value@
}

pub open spec fn nyxid_credential_result(id: &str, slug: &str, github: bool, value: NyxidCredentialObservation, result: NyxidCredentialDecision) -> bool {
    let bound = id@ == value.id@ && slug@ == value.slug@;
    let allowed = !(value.source is OrganizationDenied);
    let usable = bound && allowed && value.active;
    let missing = value.missing || !value.connected
        || set!["pending_auth"@,"expired"@,"revoked"@,"failed"@,"refresh_failed"@].contains(value.status@)
        || nyxid_optional_text(value.connection_status,"expired")
        || nyxid_optional_text(value.connection_status,"revoked")
        || nyxid_optional_text(value.connection_status,"pending_auth");
    let active = value.status@ == "active"@;
    let has_node = value.node_id is Some && value.node_id->0@.len() > 0;
    let node_online = nyxid_optional_text(value.node_status,"online");
    let node_offline = nyxid_optional_text(value.node_status,"offline")
        || nyxid_optional_text(value.node_status,"stale")
        || nyxid_optional_text(value.node_status,"disconnected")
        || nyxid_optional_text(value.node_status,"draining");
    let unbound_node = !has_node && nyxid_optional_text(value.credential_type,"node_managed");
    let direct = usable && !missing && active && !has_node && !unbound_node;
    let node_observed = usable && !missing && active && has_node;
    &&& (result is Malformed) == !bound
    &&& (result is Unknown) == (bound && !allowed || usable && !missing && !active || node_observed && !node_online && !node_offline)
    &&& (result is Inactive) == (bound && allowed && !value.active || node_observed && node_offline)
    &&& (result is Missing) == (usable && (missing || active && unbound_node))
    &&& (result is Satisfied) == (node_observed && node_online || direct && !github)
    &&& (result is ReadGitHub) == (direct && github)
}

pub open spec fn nyxid_readiness_single(slug: &str, rows: Seq<(&str,&str)>, end: int, i: int) -> bool {
    0 <= i < end && rows[i].0@ == slug@
        && forall|j:int| 0 <= j < end && j != i ==> (#[trigger] rows[j]).0@ != slug@
}

pub open spec fn nyxid_readiness_row_result(revision: &str, slug: &str, rows: &[(&str,&str)], result: Option<&str>) -> bool {
    let correct = revision@ == "nyxid-assistant-readiness.v1"@;
    let singleton = exists|i:int| #[trigger] nyxid_readiness_single(slug,rows@,rows@.len() as int,i);
    &&& (result is Some) == (correct && singleton)
    &&& correct ==> forall|i:int| #[trigger] nyxid_readiness_single(slug,rows@,rows@.len() as int,i) ==> result == Some(rows@[i].1)
}

pub open spec fn nyxid_readiness_state_result(state: &str, result: NyxidCredentialDecision) -> bool {
    let connected = state@ == "connected"@;
    let missing = set!["connecting"@,"disconnected"@,"expired"@,"revoked"@,"verifying"@].contains(state@);
    &&& (result is Satisfied) == connected
    &&& (result is Missing) == missing
    &&& (result is Unknown) == (!connected && !missing)
}


pub open spec fn nyxid_row_rank(row: NyxidServiceRowView) -> u8 {
    row.rank
}

pub open spec fn nyxid_row_precedes(left: NyxidServiceRowView, right: NyxidServiceRowView) -> bool {
    nyxid_row_rank(left) < nyxid_row_rank(right)
        || (nyxid_row_rank(left) == nyxid_row_rank(right)
            && discovery_lex_less(left.id.spec_bytes(),right.id.spec_bytes()))
}

pub open spec fn nyxid_exact_single(service: &str, rows: Seq<NyxidServiceRowView>, end: int, i: int) -> bool {
    0 <= i < end && rows[i].id@ == service@
        && forall|j:int| 0 <= j < end && j != i ==> (#[trigger] rows[j]).id@ != service@
}

pub open spec fn nyxid_best_slug(service: &str, rows: Seq<NyxidServiceRowView>, end: int, i: int) -> bool {
    0 <= i < end && rows[i].slug@ == service@
        && forall|j:int| 0 <= j < end && (#[trigger] rows[j]).slug@ == service@
            ==> !nyxid_row_precedes(rows[j], rows[i])
                && (j < i ==> nyxid_row_precedes(rows[i], rows[j]))
}

pub open spec fn nyxid_select_service_result(service: &str, rows: &[NyxidServiceRowView], result: NyxidServiceSelection) -> bool {
    let exact = exists|j:int| 0 <= j < rows@.len() && (#[trigger] rows@[j]).id@ == service@;
    let slug = exists|j:int| 0 <= j < rows@.len() && (#[trigger] rows@[j]).slug@ == service@;
    let busy = exists|j:int,k:int| 0 <= j < k < rows@.len()
        && (#[trigger] rows@[j]).id@ == service@ && (#[trigger] rows@[k]).id@ == service@;
    &&& (result is NoMatch) == (!exact && !slug)
    &&& (result is AmbiguousExactId) == busy
    &&& match result {
        NyxidServiceSelection::Selected(i) =>
            nyxid_exact_single(service,rows@,rows@.len() as int,i as int)
                || !exact && nyxid_best_slug(service,rows@,rows@.len() as int,i as int),
        _ => true,
    }
}

pub open spec fn nyxid_prefix_equal(a: Seq<u8>, b: Seq<u8>, n: int) -> bool {
    forall|j:int| 0 <= j < n ==> #[trigger] a[j] == b[j]
}

pub open spec fn nyxid_catalog_single(id: &str, rows: Seq<Option<&str>>, end:int, i:int) -> bool {
    0 <= i < end && nyxid_optional_text(rows[i],id)
        && forall|j:int| 0 <= j < end && j != i ==> !nyxid_optional_text(#[trigger] rows[j],id)
}

pub open spec fn nyxid_select_catalog_result(id: &str, rows: &[Option<&str>], result: Option<usize>) -> bool {
    &&& (result is Some) == (exists|i:int| #[trigger] nyxid_catalog_single(id,rows@,rows@.len() as int,i))
    &&& forall|i:usize| (result == Some(i)) == (#[trigger] nyxid_catalog_single(id,rows@,rows@.len() as int,i as int))
}

pub open spec fn nyxid_has_catalog_slug_result(present: bool, slug: Option<&str>, service: &str, result: bool) -> bool {
    result == (present && nyxid_optional_text(slug,service))
}

pub open spec fn nyxid_row_requirement_result(source: NyxidCredentialSource, active: Option<bool>, result: NyxidRequirement) -> bool {
    let allowed = !(source is OrganizationDenied);
    &&& (result is Satisfied) == (allowed && active == Some(true))
    &&& (result is Inactive) == (allowed && active == Some(false))
    &&& (result is Unknown) == (!allowed || active is None)
    &&& !(result is Missing)
}

pub open spec fn nyxid_listing_requirement_result(selection: NyxidServiceSelection, selected: Option<NyxidRequirement>, result: NyxidRequirement) -> bool {
    &&& (selection is NoMatch) ==> result is Missing
    &&& (selection is AmbiguousExactId || selection is Selected && selected is None) ==> result is Unknown
    &&& selection is Selected && selected is Some ==> result == selected->0
}

pub open spec fn nyxid_match_key(row: (&str,&str), exact: bool) -> Seq<char> {
    if exact { row.0@ } else { row.1@ }
}

pub open spec fn nyxid_match_indices(service: &str, rows: Seq<(&str,&str)>, end:int, exact:bool, items:Seq<usize>) -> bool {
    &&& forall|j:int| 0 <= j < items.len() ==> {
        let position = #[trigger] items[j] as int;
        0 <= position < end && nyxid_match_key(rows[position],exact) == service@
    }
    &&& forall|left:int,right:int| 0 <= left < right < items.len() ==> #[trigger] items[left] < #[trigger] items[right]
    &&& forall|j:int| 0 <= j < end && nyxid_match_key(#[trigger] rows[j],exact) == service@
        ==> exists|k:int| 0 <= k < items.len() && #[trigger] items[k] as int == j
}

pub open spec fn nyxid_matching_services_result(service:&str, rows:&[(&str,&str)], result:Vec<usize>) -> bool {
    let exact = exists|j:int| 0 <= j < rows@.len() && (#[trigger] rows@[j]).0@ == service@;
    nyxid_match_indices(service,rows@,rows@.len() as int,exact,result@)
}

pub open spec fn nyxid_source_allowed_result(source:NyxidCredentialSource, result:bool) -> bool {
    result == !(source is OrganizationDenied)
}

pub open spec fn nyxid_connect_token_result(value: &[u8], result: bool) -> bool {
    let prefix = seq![b'n', b'y', b'x', b'_', b'c', b'l', b'k', b'_'];
    result == (value@.len() == 72
        && (forall|i:int| 0 <= i < 8 ==> #[trigger] value@[i] == prefix[i])
        && (forall|i:int| 8 <= i < 72 ==> hex_byte(#[trigger] value@[i])))
}

pub open spec fn nyxid_connect_segments_result(segments: &[&[u8]], result: bool) -> bool {
    let shape = segments@.len() == 2 && segments@[0]@ =~= b"connect"@;
    &&& !shape ==> !result
    &&& shape ==> nyxid_connect_token_result(segments@[1],result)
}

pub open spec fn nyxid_id_scalar(values: Seq<char>, i:int) -> bool {
    let c = values[i] as u32;
    &&& 32 <= c && !(127 <= c <= 159)
    &&& (i == 0 || i == values.len()-1) ==> !launch_whitespace(c)
}

pub open spec fn nyxid_provider_id_result(values: &[char], bytes: usize, result: bool) -> bool {
    result == (values@.len() > 0 && 0 < bytes <= 256
        && forall|i:int| 0 <= i < values@.len() ==> #[trigger] nyxid_id_scalar(values@,i))
}

pub open spec fn nyxid_connected_service_result(id: &[char], bytes:usize, slug: &[char], result: bool) -> bool {
    let slug_nonblank = launch_text_has_nonblank(slug);
    &&& !slug_nonblank ==> !result
    &&& slug_nonblank ==> nyxid_provider_id_result(id,bytes,result)
}

pub open spec fn nyxid_browser_origin_result(input: &str, observed: NyxidBrowserOrigin, result: bool) -> bool {
    !result == (observed.scheme@ != "https"@ || !observed.has_host || observed.username@.len() > 0
        || observed.has_password || observed.path@ != "/"@ || observed.has_query
        || observed.has_fragment || observed.serialized@ != input@)
}

pub open spec fn nyxid_timestamp_result(millis: i64, canonical_ok: bool, result: bool) -> bool {
    !result == (millis < 0 || !canonical_ok)
}

pub open spec fn nyxid_body_failure_result<E>(limit: bool, malformed:E, unavailable:E, result:E) -> bool {
    &&& limit ==> result == malformed
    &&& !limit ==> result == unavailable
}

pub open spec fn nyxid_catalog_route_result(id: Option<&str>, active: Option<bool>, result: Option<&str>) -> bool {
    let usable = active == Some(true) && id is Some && id->0@.len() > 0;
    &&& (result is Some) == usable
    &&& usable ==> result == id
}

pub open spec fn nyxid_catalog_keys_grouped(keys: Seq<&str>) -> bool {
    forall|left:int,middle:int,right:int|
        #![trigger keys[left],keys[middle],keys[right]]
        0 <= left < middle < right < keys.len() && keys[left]@ == keys[right]@
        ==> keys[left]@ == keys[middle]@
}

pub open spec fn nyxid_catalog_keys_result(keys: &[&str], result: bool) -> bool {
    result == (forall|left:int,right:int| 0 <= left < right < keys@.len()
        ==> #[trigger] keys@[left]@ != #[trigger] keys@[right]@)
}

pub open spec fn nyxid_catalog_scalar(values: Seq<char>, index: int, trimmed: bool) -> bool {
    let value = values[index] as u32;
    &&& 32 <= value && !(127 <= value <= 159)
    &&& trimmed && (index == 0 || index == values.len()-1) ==> !launch_whitespace(value)
}

pub open spec fn nyxid_catalog_text_result(values: &[char], bytes: usize, limit: usize, trimmed: bool, result: bool) -> bool {
    result == (bytes <= limit && launch_text_has_nonblank(values)
        && forall|i:int| 0 <= i < values@.len() ==> #[trigger] nyxid_catalog_scalar(values@,i,trimmed))
}

pub open spec fn nyxid_catalog_guidance_result(existing: Option<&str>, slug: &str, name: Option<&str>, active: Option<bool>, kind: Option<&str>, result: NyxidCatalogGuidance) -> bool {
    let hosted = existing is None && active == Some(true) && nyxid_optional_text(kind,"http");
    let manual = existing is None && active == Some(true) && nyxid_optional_text(kind,"ssh");
    &&& (result.setup is Repair) == (existing is Some)
    &&& existing is Some ==> result.setup == NyxidCatalogSetup::Repair(existing->0)
    &&& (result.setup is Hosted) == hosted
    &&& (result.setup is Manual) == manual
    &&& (result.setup is Unknown) == (existing is None && !hosted && !manual)
    &&& (existing is Some && name is None) ==> result.display == Some(slug)
    &&& (existing is None || name is Some) ==> result.display == name
}

pub open spec fn worker_record_existing_ready_result<T>(
    existing: bool, record: &Option<T>, use_existing: bool,
) -> bool {
    use_existing == (existing && (*record) is None)
}

pub open spec fn worker_message_observation_result<T, E>(
    observed: Result<Option<T>, E>, record: Option<T>,
) -> bool {
    &&& observed is Ok ==> record == observed->Ok_0
    &&& observed is Err ==> record is None
}

pub open spec fn worker_legacy_message_refusal_result<E, R>(
    binding: Option<Result<(), E>>, verified: R, invalid: R, result: (bool, R),
) -> bool {
    let authorized = binding is Some && binding->0 is Ok;
    &&& result.0 == authorized
    &&& result.1 == if authorized { verified } else { invalid }
}

pub open spec fn worker_agent_creation_route_result(
    publisher_deleted: bool, route: AgentCreationRoute,
) -> bool {
    (route is RecoverRetained) == publisher_deleted
}

pub open spec fn worker_agent_creation_target_result<T>(
    assigned: bool, workspace: Option<T>, target: Option<T>,
) -> bool {
    &&& assigned ==> target is None
    &&& !assigned ==> target == workspace
}

pub open spec fn worker_agent_creation_inputs_result(
    policy: RepeatPolicy, message: &str, result: (Option<&str>, bool),
) -> bool {
    &&& result.1 == (policy is ResumeExisting)
    &&& result.0 == if message@.len() == 0 { None } else { Some(message) }
}

pub open spec fn worker_profile_skill_equal(
    expected: (usize, &str, Option<&str>), actual: (usize, &str, Option<&str>),
) -> bool {
    expected.0 == actual.0 && expected.1@ == actual.1@ && same_optional_resource(expected.2, actual.2)
}

pub open spec fn worker_agent_profile_result(
    expected: &AgentProfileContentView, actual: &AgentProfileContentView, matches: bool,
) -> bool {
    let same_settings = expected.pin.id@ == actual.pin.id@
        && expected.pin.revision == actual.pin.revision
        && expected.pin.digest@ == actual.pin.digest@
        && expected.isolated_agent == actual.isolated_agent
        && same_optional_resource(expected.model, actual.model)
        && expected.thinking_effort == actual.thinking_effort
        && expected.permission_level == actual.permission_level
        && expected.system_prompt@ == actual.system_prompt@;
    let same_skills = expected.skills@.len() == actual.skills@.len()
        && forall|i: int| 0 <= i < expected.skills@.len() ==>
            worker_profile_skill_equal(#[trigger] expected.skills@[i], actual.skills@[i]);
    matches == (same_settings && same_skills)
}

pub open spec fn worker_agent_finish_action_result<T>(
    state: AgentFinishState, agent: Option<T>, action: AgentFinishAction<T>,
) -> bool {
    &&& (action is FinishMessage) == (state is MessagePending)
    &&& (action is Refuse) == (state is Other)
    &&& state is Ready ==> match agent {
        Some(id) => action == AgentFinishAction::Observe(id),
        None => action is Defer,
    }
}

pub open spec fn worker_agent_readback_result<T, E>(
    readback: Result<Option<T>, E>, missing: E, result: Result<T, E>,
) -> bool {
    &&& readback is Err ==> result == Err(readback->Err_0)
    &&& readback is Ok && readback->Ok_0 is None ==> result == Err(missing)
    &&& readback is Ok && readback->Ok_0 is Some ==> result == Ok(readback->Ok_0->0)
}

pub open spec fn worker_agent_completion_result(status: AgentStatus, complete: bool) -> bool {
    complete == (status is Stopped || status is Deleted)
}

pub open spec fn worker_ready_message_result<T, E>(
    existing: bool, delivery: FirstMessageDelivery,
    observed: Result<Option<T>, E>, result: Result<Option<T>, E>,
) -> bool {
    let keep_existing = existing && (delivery is Completed || observed is Err);
    &&& keep_existing ==> result == Ok(None)
    &&& !keep_existing ==> result == observed
}

pub open spec fn worker_agent_readiness_evidence_result(
    status: AgentStatus, ready_at: Option<&str>, valid: bool,
) -> bool {
    !valid <==> (ready_at is None && (status is Ready || status is Working
        || status is WaitingApproval || status is Paused))
}

pub open spec fn worker_legacy_pre_dispatch_failure_result(
    protocol_present: bool, launch: FirstMessageDelivery, record: FirstMessageDelivery,
    attempt: u32, refused: bool,
) -> bool {
    refused <==> (!protocol_present && launch is Queued && record is Failed && attempt == 0)
}

pub open spec fn worker_agent_existing_conversation_result(
    reused: bool, input_bound: bool, command_recorded: bool, allowed: bool,
) -> bool {
    allowed == (reused && !(input_bound || command_recorded))
}

pub open spec fn worker_agent_previous_message_result(
    state: FirstMessageDelivery, delivered: bool, allowed: bool,
) -> bool {
    allowed == (state is Queued && !delivered)
}

pub open spec fn worker_agent_previous_origin_result(
    origin_launch: Option<&str>, launch: &str, previous: bool,
) -> bool {
    previous == (origin_launch is Some && origin_launch->0@ != launch@)
}

pub open spec fn worker_agent_wait_target_result<T>(
    effect_present: bool, assigned: Option<T>, target: Option<T>,
) -> bool {
    &&& effect_present ==> target is None
    &&& !effect_present ==> target == assigned
}

pub open spec fn worker_agent_wait_result(
    status: AgentStatus, ready_at: Option<&str>, result: AgentWaitAction,
) -> bool {
    if status is Ready || status is Working || status is WaitingApproval {
        result is RecordReady
    } else if status is Stopped || status is Deleted {
        (result is RecordReady && ready_at is Some) || (result is FailTerminal && ready_at is None)
    } else if status is Failed {
        result is FailTerminal
    } else {
        result is Defer
    }
}

pub open spec fn worker_agent_effect_reused_result(
    origin_launch: Option<&str>, launch: &str, reused: bool,
) -> bool {
    !reused <==> (origin_launch is Some && origin_launch->0@ == launch@)
}

}
