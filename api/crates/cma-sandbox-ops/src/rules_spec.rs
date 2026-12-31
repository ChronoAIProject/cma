verus! {
pub open spec fn warm_path_rule(claimed: bool, cleanup: bool, cleaned: bool, attached: bool, generation: Option<u64>, expected: u64, r: &str) -> bool {
    r@ == (if claimed && !cleanup && !cleaned && attached && generation == Some(expected) { "warm"@ } else { "unknown"@ })
}
pub open spec fn create_class_rule(desktop: Option<bool>, machine: Option<bool>, r: &str) -> bool {
    r@ == if desktop.is_none() || machine.is_none() { "unknown"@ } else if desktop == Some(true) || machine == Some(true) { "desktop"@ } else { "plain"@ }
}
pub open spec fn settlement_rule(status: Option<&str>, error_null: bool, model: Option<&str>, held_model: &str, input: Option<u64>, output: Option<u64>, input_bound: u64, output_bound: u64, r: SettlementPlan) -> bool {
    let qualified = status.is_some() && status.unwrap()@ == "completed"@ && error_null && model.is_some() && model.unwrap()@ == held_model@ && input.is_some() && output.is_some();
    if qualified {
        r == SettlementPlan::Settle { input: input.unwrap(), output: output.unwrap(), over_limit: input.unwrap() > input_bound || output.unwrap() > output_bound }
    } else { r == SettlementPlan::KeepHold }
}
pub open spec fn policy_limits_rule(owner: u32, visitor: u32, days: u32, r: PolicyLimits) -> bool {
    match r {
        PolicyLimits::OwnerOutOfRange => owner > 65535,
        PolicyLimits::VisitorOutOfRange => owner <= 65535 && visitor > 65535,
        PolicyLimits::Limits { owner: o, visitor: v, retention_seconds: seconds } => owner as int == o as int && visitor as int == v as int && seconds as int == days as int * 86400,
    }
}
pub open spec fn pause_grace_rule(enabled: bool, started: Option<u64>, now: Option<u64>, grace: u64, r: bool) -> bool {
    r == (enabled && started.is_some() && now.is_some() && now.unwrap() as int >= if started.unwrap() as int + grace as int > u64::MAX as int { u64::MAX as int } else { started.unwrap() as int + grace as int })
}
pub open spec fn closed_admission_rule(sandbox: &str, agent: &str, existing: Option<(&str, &str, u64)>, permit: Option<u64>, may_start: bool, probe_due: bool, reselect_due: bool, r: ClosedAdmission) -> bool {
    let retained = existing.is_some() && existing.unwrap().0@ == sandbox@ && existing.unwrap().1@ == agent@ && permit == Some(existing.unwrap().2);
    let available = permit.is_none() && may_start && probe_due && reselect_due;
    match r { ClosedAdmission::Proceed => retained, ClosedAdmission::Probe => !retained && available, ClosedAdmission::Hold => !retained && !available }
}
pub open spec fn startup_binding_rule(runtime: &str, process: Option<&str>, generation: Option<u64>, r: Option<u64>) -> bool {
    r == if runtime@.len() > 0 && process.is_some() && process.unwrap()@.len() > 0 && generation.is_some() && generation.unwrap() > 0 { generation } else { None }
}
pub open spec fn runtime_identity_rule(sandbox: &str, runtime: &str, generation: u64, observed_sandbox: &str, observed_runtime: &str, observed_generation: u64, r: bool) -> bool {
    r == (sandbox@ == observed_sandbox@ && runtime@ == observed_runtime@ && generation == observed_generation)
}
pub open spec fn inspection_header_rule(sandbox: &str, runtime: &str, generation: u64, observed_sandbox: &str, observed_runtime: &str, observed_generation: u64, running: bool, contract: &str, supported_contract: &str, r: InspectionHeader) -> bool {
    let exact = running && sandbox@ == observed_sandbox@ && runtime@ == observed_runtime@ && generation == observed_generation;
    match r { InspectionHeader::AuthorityChanged => !exact, InspectionHeader::UnsupportedImage => exact && contract@ != supported_contract@, InspectionHeader::Matching => exact && contract@ == supported_contract@ }
}
pub open spec fn suspension_scope_rule(reopening: bool, children: usize, r: bool) -> bool { r == (!reopening && children == 0) }
pub open spec fn recovery_process_rule(processes: u16, reopening: bool, credential_ready: bool, r: RecoveryProcess) -> bool {
    match r { RecoveryProcess::ChildActivity => processes > 0, RecoveryProcess::EvidenceUnavailable => processes == 0 && reopening && !credential_ready, RecoveryProcess::Quiet => processes == 0 && (!reopening || credential_ready) }
}
pub open spec fn recovery_status_rule(pending: bool, installed: bool, r: bool) -> bool { r == (!pending && installed) }
pub open spec fn control_rule(request: ControlRequest, reply: ControlReply, provenance: Option<ControlProvenance>, r: ControlValidation) -> bool {
    let matched = request.operation@.len() > 0 && request.operation@ == reply.operation@ && request.fence == reply.fence;
    let exact = provenance.is_some() && { let p = provenance.unwrap(); p.origin_fence > 0 && p.origin_fence <= reply.fence && p.generation > 0 && p.sandbox@.len() > 0 && p.home@.len() > 0 && p.boot@.len() > 0 && p.workspace.is_some() && p.workspace.unwrap()@.len() > 0 };
    match r { ControlValidation::OperationMismatch => !matched, ControlValidation::InvalidProvenance => matched && !exact, ControlValidation::Valid => matched && exact }
}
pub open spec fn stop_receipt_rule(requested: &str, received: &str, processes: u32, r: bool) -> bool { r == (requested@.len() > 0 && requested@ == received@ && processes == 0) }
pub open spec fn restart_receipt_rule(agent: &str, conversation: &str, received_agent: &str, received_conversation: &str, r: bool) -> bool { r == (agent@.len() > 0 && conversation@.len() > 0 && agent@ == received_agent@ && conversation@ == received_conversation@) }
pub open spec fn interruption_rule(explicit: bool, finished: Option<u64>, bound: Option<u64>, now: Option<u64>, r: bool) -> bool { r == (explicit && finished.is_some() && bound.is_some() && now.is_some() && bound.unwrap() <= finished.unwrap() && finished.unwrap() <= now.unwrap()) }
}

verus! {
pub open spec fn completion_time_rule(admission: Option<i64>, ready: Option<i64>, r: (&str, bool, Option<u64>)) -> bool {
    let both = admission.is_some() && ready.is_some();
    let elapsed = ready.unwrap() as int - admission.unwrap() as int;
    let valid = both && 0 <= elapsed <= i64::MAX as int;
    r.0@ == if both { "persisted_wall_ms"@ } else { "unavailable"@ } && r.1 == valid && (if valid { r.2.is_some() && r.2.unwrap() as int == elapsed } else { r.2.is_none() })
}
pub open spec fn tombstone_rule(home: &str, expected_home: &str, incarnation: &str, path: &[u8], r: bool) -> bool { r == (home@ == expected_home@ && incarnation@.len() > 0 && path@.len() > 0 && path@[0] == b'/') }
pub open spec fn lower_hex(byte: u8) -> bool { 48 <= byte <= 57 || 97 <= byte <= 102 }
pub open spec fn history_digest_rule(digest: &[u8], r: bool) -> bool { r == (digest@.len() == 64 && forall|j: int| 0 <= j < digest@.len() ==> lower_hex(digest@[j])) }
pub open spec fn policy_settings_error_rule(failure: SettingsReadFailure, result: SettingsStoreFailure) -> bool {
    match result {
        SettingsStoreFailure::Unavailable(detail) =>
            (match failure { SettingsReadFailure::RuntimeUnavailable(input) => detail@ == input@, _ => false }),
        SettingsStoreFailure::Malformed(detail) =>
            (match failure { SettingsReadFailure::Other(input) => detail@ == input@, _ => false }),
    }
}
pub open spec fn proof_current_rule(remaining: usize, fresh: bool, exact: Option<&str>, sandbox: &str, r: bool) -> bool { r == (remaining != 0 && fresh && (exact.is_none() || exact.unwrap()@ == sandbox@)) }
pub open spec fn candidate_expiry_rule(remaining: usize, exact: Option<&str>, sandbox: &str, expired: bool, r: bool) -> bool { r == (remaining != 0 && expired && exact.is_some() && exact.unwrap()@ == sandbox@) }
pub open spec fn fleet_expiry_rule(exact: Option<&str>, expired: bool, r: bool) -> bool { r == (exact.is_none() && expired) }
pub open spec fn hold_refresh_rule(same_binding: bool, same_observation: bool, r: bool) -> bool { r == (same_binding && same_observation) }
pub open spec fn hold_keep_rule(permit: Option<u64>, fresh: bool, r: bool) -> bool { r == (permit.is_some() || fresh) }
pub open spec fn probe_lane_rule(limit: u16, candidate: bool, previous: bool, r: (bool,bool)) -> bool { if limit == 1 && candidate { r.0 != previous && r.1 == r.0 } else { r.0 == previous && r.1 == candidate } }
pub open spec fn resume_delay_rule(hash: u64, r: u64) -> bool { r as int == hash as int % 30_000 && r < 30_000 }
}
verus! {
pub open spec fn window_already_compared(haystack: &[u8], needle: &[u8], start: usize) -> bool {
    needle@.len() > 0 && start as int + needle@.len() <= haystack@.len() && matching_window(haystack@, needle@, start as int)
}
pub open spec fn protected_payload(payload: &[u8], bearer: &[u8], proxy: Option<&[u8]>) -> bool {
    contains_bytes_rule(payload, bearer, true)
        || match proxy {
            Some(secret) => contains_bytes_rule(payload, secret, true),
            None => false,
        }
}

pub open spec fn protected_model_payload_rule(payload: &[u8], bearer: &[u8], proxy: Option<&[u8]>, result: bool) -> bool {
    result == protected_payload(payload, bearer, proxy)
}

pub open spec fn suggestion_request_body_rule(body: &[u8], bearer: &[u8], proxy: Option<&[u8]>, result: bool) -> bool {
    result <==> (body@.len() <= 20_480 && !protected_payload(body, bearer, proxy))
}

pub open spec fn protected_header(header: (&[u8], &[u8]), bearer: &[u8], proxy: Option<&[u8]>) -> bool {
    protected_payload(header.0, bearer, proxy) || protected_payload(header.1, bearer, proxy)
}

pub open spec fn protected_model_headers_rule(headers: &[(&[u8], &[u8])], bearer: &[u8], proxy: Option<&[u8]>, result: bool) -> bool {
    !result <==> forall|i: int| 0 <= i < headers@.len() ==> !protected_header(#[trigger] headers@[i], bearer, proxy)
}

pub open spec fn exact_model_success_rule(status: u16, result: bool) -> bool {
    (result ==> status == 200) && (status == 200 ==> result)
}

pub open spec fn got_window_rule(haystack: &[u8], needle: &[u8], start: usize, result: bool) -> bool {
    result && matching_window(haystack@, needle@, start as int) && contains_bytes_rule(haystack, needle, result)
}
pub open spec fn matching_window(haystack: Seq<u8>, needle: Seq<u8>, offset: int) -> bool {
    forall|j: int| 0 <= j < needle.len() ==> #[trigger] haystack[offset+j] == needle[j]
}
pub open spec fn contains_bytes_rule(haystack: &[u8], needle: &[u8], result: bool) -> bool {
    !result == (needle@.len() == 0 || forall|offset: int| 0 <= offset && offset + needle@.len() <= haystack@.len() ==> !matching_window(haystack@, needle@, offset))
}
}
verus! {
pub open spec fn reserve_rule(model: Option<&str>, output: Option<u64>, body_len: usize, r: Option<(&str,u64,u64)>) -> bool {
    if model.is_some() && output.is_some() { r.is_some() && r.unwrap().0@ == model.unwrap()@ && r.unwrap().1 as int == body_len as int && r.unwrap().2 == output.unwrap() } else { r.is_none() }
}
pub open spec fn completed_response_rule(status: Option<&str>, error_null: bool, r: bool) -> bool { r == (status.is_some() && status.unwrap()@ == "completed"@ && error_null) }
pub open spec fn title_failure_rule(status: u16, quota: bool, r: bool) -> bool { r == (quota || (400 <= status < 500 && status != 408 && status != 429)) }
pub open spec fn body_limit_rule(current: usize, chunk: usize, limit: usize, r: bool) -> bool { r == (current as int + chunk as int <= limit as int) }
}
verus! {
pub open spec fn hold_observation_rule(stale: bool, same_binding: bool, closed: bool, r: HoldObservation) -> bool {
    match r { HoldObservation::Stale => stale, HoldObservation::Extend => !stale && same_binding && closed, HoldObservation::Replace => !stale && !(same_binding && closed) }
}
pub open spec fn serving_rule(same_binding: bool, current: bool, closed: bool, r: bool) -> bool { r == (same_binding && current && closed) }
pub open spec fn hold_capacity_rule(entries: usize, limit: usize, r: bool) -> bool { r == (entries < limit) }
pub open spec fn probe_token_rule(token: u64, r: (u64,u64)) -> bool { r.0 == token && r.1 as int == (token as int + 1) % (u64::MAX as int + 1) }
pub open spec fn release_token_rule(permit: Option<u64>, token: u64, r: bool) -> bool { r == (permit == Some(token)) }
pub open spec fn maintenance_hold_rule(candidate_equal: bool, revision: u64, desired: u64, before_retry: bool, r: bool) -> bool { r == (candidate_equal && revision == desired && before_retry) }
pub open spec fn replaced_process_rule(active: bool, matches: Option<bool>, r: bool) -> bool { r == (active && matches == Some(false)) }
}
verus! {
pub open spec fn retained_observation_rule(running: Option<bool>, suspension: bool, reopening: bool, children: usize, r: RetainedObservation) -> bool {
    let stopped = suspension && !reopening && children == 0;
    match r { RetainedObservation::VerifiedStopped => stopped, RetainedObservation::Running => !stopped && running == Some(true), RetainedObservation::Unknown => !stopped && running != Some(true) }
}
pub open spec fn fresh_open_rule(active: bool, expected_generation: u64, expected_boot: &str, expected_home: &str, actual_runtime: &str, actual_generation: Option<u64>, actual_boot: Option<&str>, actual_home: &str, valid_boot: bool, r: bool) -> bool {
    r == (active && expected_generation > 0 && expected_boot@.len() > 0 && expected_home@.len() > 0 && actual_runtime@.len() > 0 && actual_generation == Some(expected_generation) && valid_boot && actual_boot.is_some() && actual_boot.unwrap()@ == expected_boot@ && actual_home@ == expected_home@)
}
pub open spec fn recorded_boot_rule(expected: &str, observed: &str, r: bool) -> bool { r == (expected@ == observed@) }
}
verus! {
pub open spec fn requested_prefix_rule<T>(page: &[(bool,T)], resume: bool, r: usize) -> bool {
    r <= page@.len() && if resume { r == page@.len() } else {
        (forall|j: int| 0 <= j < r ==> page@[j].0) && (r == page@.len() || !page@[r as int].0)
    }
}
pub open spec fn promoted_visit_rule(requested: bool, index: usize, prefix: usize, r: bool) -> bool { r == (requested && index >= prefix) }
pub open spec fn responses_path_rule(base_path: &str, r: &str) -> bool {
    r@ == if base_path@ == "/api/v1/proxy/s/chrono-llm-public"@ || base_path@ == "/api/v1/proxy/s/chrono-llm"@ { "/responses"@ } else { "/v1/responses"@ }
}
pub open spec fn refresh_action_rule(same_binding: Option<bool>, r: RefreshAction) -> bool {
    match r { RefreshAction::Keep => same_binding == Some(true), RefreshAction::Resume => same_binding == Some(false), RefreshAction::Remove => same_binding.is_none() }
}
pub open spec fn consume_proof_rule(remaining: usize, result: usize) -> bool { result as int + 1 == remaining as int }
}

verus! {
pub open spec fn orphan_phase_rule(phase: Phase, result: bool) -> bool {
    result == (phase == Phase::OrphanInventory || phase == Phase::OrphanAuthority || phase == Phase::Runtimes || phase == Phase::HomeInventory)
}
pub open spec fn finish_startup_phases_rule(
    before: StartupPhaseDurations,
    elapsed: u128,
    result: StartupPhaseDurations,
) -> bool {
    result.open_conversation_ms is Some
        && result.open_conversation_ms->Some_0 as int == elapsed as int % 18446744073709551616int
        && result.open_context_ms == before.open_context_ms
        && result.open_intent_ms == before.open_intent_ms
        && result.open_runtime_ms == before.open_runtime_ms
}

pub open spec fn startup_phase_rule(before: StartupPhaseDurations, phase: &str, elapsed: u64, result: StartupPhaseDurations) -> bool {
    result.open_conversation_ms == before.open_conversation_ms
        && result.open_context_ms == if phase@ == "open_context"@ { Some(elapsed) } else { before.open_context_ms }
        && result.open_intent_ms == if phase@ == "open_intent"@ { Some(elapsed) } else { before.open_intent_ms }
        && result.open_runtime_ms == if phase@ == "open_runtime"@ { Some(elapsed) } else { before.open_runtime_ms }
}
}
verus! {
pub open spec fn skill_step_rule(index: usize, count: usize, material: bool, previous: bool, installed: bool, r: SkillStep) -> bool {
    let current = index as int + 1 == count as int;
    match r {
        SkillStep::Skip => !material,
        SkillStep::New { current: selected, retain_receipt } => material && !previous && selected == current && retain_receipt == (!current && installed),
        SkillStep::Upgrade { current: selected, retain_receipt, sequence } => material && previous && selected == current && retain_receipt == (!current && installed) && sequence as int == index as int + 1,
    }
}
pub open spec fn model_endpoint_rule(scheme: &str, host: bool, username_empty: bool, password: bool, query: bool, fragment: bool, r: bool) -> bool {
    r == ((scheme@ == "http"@ || scheme@ == "https"@) && host && username_empty && !password && !query && !fragment)
}
pub open spec fn suggestion_identity_rule(model_nonblank: bool, model_bytes: usize, bearer_nonblank: bool, r: bool) -> bool { r == (model_nonblank && model_bytes <= 128 && bearer_nonblank) }
}

verus! {
pub open spec fn retained_generation_rule(generation: Option<u64>, result: Option<u64>) -> bool {
    match result {
        Some(known) => generation == Some(known) && known > 0,
        None => generation.is_none() || generation == Some(0),
    }
}
pub open spec fn retained_binding_rule(suspended: bool, current: bool, result: RetainedBindingSource) -> bool {
    match result {
        RetainedBindingSource::Suspended => suspended,
        RetainedBindingSource::Current => !suspended && current,
        RetainedBindingSource::Refused => !suspended && !current,
    }
}
pub open spec fn retained_credential_validation_rule(source: RetainedBindingSource, generation: Option<u64>, result: bool) -> bool {
    result <==> (source is Suspended && generation.is_some() && generation.unwrap() > 0)
}
pub open spec fn retained_request_route_rule(source: RetainedBindingSource, generation: Option<u64>, validation: Option<bool>, has_scope: bool, result: RetainedRequestRoute) -> bool {
    let suspended = source is Suspended;
    let authorized = generation.is_some() && generation.unwrap() > 0 && validation == Some(true);
    match result {
        RetainedRequestRoute::Rendered => source is Current,
        RetainedRequestRoute::Foreign => source is Refused,
        RetainedRequestRoute::InvalidCredential => suspended && !authorized,
        RetainedRequestRoute::Scoped => suspended && authorized && has_scope,
        RetainedRequestRoute::Historical(cutoff) => suspended && authorized && !has_scope && generation == Some(cutoff),
    }
}
pub open spec fn retained_grant_rule(floor: u64, generation: u64, result: bool) -> bool {
    result == (floor < generation)
}
pub open spec fn observed_generation_rule(sandbox: &str, observed_sandbox: &str, generation: u64, result: ObservedGeneration) -> bool {
    let same_identity = sandbox@ == observed_sandbox@;
    match result {
        ObservedGeneration::ForeignSandbox => !same_identity,
        ObservedGeneration::InvalidGeneration => same_identity && generation == 0,
        ObservedGeneration::Exact(known) => same_identity && generation > 0 && known == generation,
    }
}
pub open spec fn hydration_authority_rule(active: bool, expected_active: bool, owner: &str, expected_owner: &str, binding_equal: bool, home_equal: bool, high_water: u64, expected_high_water: u64, result: bool) -> bool {
    result == (active && expected_active && owner@ == expected_owner@ && binding_equal && home_equal && high_water == expected_high_water)
}
pub open spec fn recovery_read_rule(running: Option<bool>, reopening: bool, children: usize, result: RecoveryRead) -> bool {
    match result {
        RecoveryRead::History => running == Some(true),
        RecoveryRead::VerifySuspension => running != Some(true) && !reopening && children == 0,
        RecoveryRead::EvidenceUnavailable => running != Some(true) && (reopening || children > 0),
    }
}
pub open spec fn retained_request_image_rule(selected: Option<&str>, retained: &str, result: Option<&str>) -> bool {
    result.is_some() == selected.is_some() && (result.is_some() ==> result.unwrap()@ == retained@)
}

pub open spec fn exact_recovery_source_generation_rule(source: u64, requested: RuntimeBindingEvidence, suspended: Option<RuntimeBindingEvidence>, result: Option<u64>) -> bool {
    if binding_option_eq(suspended, Some(requested)) {
        result == Some(source)
    } else {
        result.is_none()
    }
}

pub open spec fn recovery_request_generation_rule(
    base: u64, observed: Option<Result<u64, ()>>, requested: RuntimeBindingEvidence<'_>,
    suspended: Option<RuntimeBindingEvidence<'_>>, result: Result<u64, RecoveryGenerationRefusal>,
) -> bool {
    let exact = binding_option_eq(suspended, Some(requested));
    match result {
        Ok(generation) => (observed.is_none() && generation == base)
            || (observed == Some(Ok(generation)) && exact),
        Err(RecoveryGenerationRefusal::InvalidAllocation) => observed == Some(Err(())),
        Err(RecoveryGenerationRefusal::ForeignSource) =>
            observed.is_some() && observed.unwrap().is_ok() && !exact,
    }
}

pub open spec fn reserved_recovery_image_rule(target: Option<&str>, retained: &str, result: bool) -> bool {
    result <==> match target {
        None => true,
        Some(target) => target@ == retained@,
    }
}

pub open spec fn recovery_history_digests_rule(digests: &[&[u8]], result: bool) -> bool {
    result <==> forall|i: int| 0 <= i < digests@.len() ==> history_digest_rule(#[trigger] digests@[i], true)
}

pub open spec fn recovery_plan_digest_rule(computed: &str, reported: &str, result: bool) -> bool {
    result <==> computed@ == reported@
}

pub open spec fn retained_proof_publication_rule(reopening: bool, result: bool) -> bool {
    result == reopening
}

pub open spec fn recovery_inspection_field_eq(before: RecoveryInspectionField, after: RecoveryInspectionField) -> bool {
    match before {
        RecoveryInspectionField::Text(a) => match after {
            RecoveryInspectionField::Text(b) => a@ == b@,
            _ => false,
        },
        RecoveryInspectionField::Counter(a) => after == RecoveryInspectionField::Counter(a),
        RecoveryInspectionField::Flag(a) => after == RecoveryInspectionField::Flag(a),
        RecoveryInspectionField::Absent => after is Absent,
    }
}

pub open spec fn unchanged_recovery_inspection_rule(before: &[RecoveryInspectionField], after: &[RecoveryInspectionField], result: bool) -> bool {
    result <==> (before@.len() == after@.len()
        && (forall|i: int| 0 <= i < before@.len()
            ==> recovery_inspection_field_eq(#[trigger] before@[i], after@[i])))
}

pub open spec fn live_recovery_positions(live: Seq<bool>) -> Seq<usize>
    decreases live.len(),
{
    if live.len() == 0 {
        Seq::empty()
    } else {
        let prior = live_recovery_positions(live.drop_last());
        if live.last() {
            prior.push((live.len() - 1) as usize)
        } else {
            prior
        }
    }
}

pub open spec fn retained_live_agents_rule(live: &[bool], result: Vec<usize>) -> bool {
    result@ == live_recovery_positions(live@)
}

pub open spec fn projected_binding_eq(left: RuntimeBindingEvidence, right: RuntimeBindingEvidence) -> bool {
    let boot = match (left.boot, right.boot) {
        (None, None) => true,
        (Some(a), Some(b)) => a@ == b@,
        _ => false,
    };
    boot && left.handle@ == right.handle@ && left.version@ == right.version@
        && left.generation == right.generation && left.bound_at@ == right.bound_at@
}

pub open spec fn binding_option_eq(left: Option<RuntimeBindingEvidence>, right: Option<RuntimeBindingEvidence>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => projected_binding_eq(a, b),
        _ => false,
    }
}

pub open spec fn retained_binding_exact_rule(left: Option<RuntimeBindingEvidence>, right: Option<RuntimeBindingEvidence>, result: bool) -> bool {
    result == binding_option_eq(left, right)
}

pub open spec fn exact_retained_binding_source_rule(requested: RuntimeBindingEvidence, suspended: Option<RuntimeBindingEvidence>, current: Option<RuntimeBindingEvidence>, result: RetainedBindingSource) -> bool {
    let from_suspension = binding_option_eq(suspended, Some(requested));
    let from_current = binding_option_eq(current, Some(requested));
    match result {
        RetainedBindingSource::Suspended => from_suspension,
        RetainedBindingSource::Current => !from_suspension && from_current,
        RetainedBindingSource::Refused => !from_suspension && !from_current,
    }
}

pub open spec fn history_identity_equal(expected: (&str, &str), actual: (&str, &str)) -> bool {
    expected.0@ == actual.0@ && expected.1@ == actual.1@
}
pub open spec fn history_identity_rule(expected: &[(&str, &str)], actual: &[(&str, &str)], reported_count: usize, result: bool) -> bool {
    result == (expected@.len() == actual@.len() && reported_count == actual@.len()
        && forall|j: int| 0 <= j < expected@.len() ==> history_identity_equal(#[trigger] expected@[j], actual@[j]))
}
}

verus! {
pub open spec fn phase_name_rule(phase: Phase, result: &str) -> bool {
    match phase {
        Phase::Inventory => result@ == "runtime_inventory"@,
        Phase::Authority => result@ == "authority"@,
        Phase::OrphanInventory => result@ == "orphan_inventory"@,
        Phase::OrphanAuthority => result@ == "orphan_authority"@,
        Phase::Runtimes => result@ == "runtime_cleanup"@,
        Phase::HomeInventory => result@ == "home_inventory"@,
        Phase::PlatformSpend => result@ == "platform_spend"@,
        Phase::Policy => result@ == "policy"@,
        Phase::Candidates => result@ == "maintenance_candidates"@,
        Phase::Profiles => result@ == "profiles"@,
        Phase::ManualUpdate => result@ == "manual_update"@,
        Phase::IdlePause => result@ == "idle_pause"@,
        Phase::Complete => result@ == "complete"@,
    }
}
}

verus! {
pub open spec fn prefix_matches(message: Seq<u8>, prefix: Seq<u8>) -> bool {
    prefix.len() <= message.len() && forall|j: int| 0 <= j < prefix.len() ==> message[j] == prefix[j]
}
pub open spec fn byte_prefix_rule(message: &[u8], prefix: &[u8], result: bool) -> bool {
    result == prefix_matches(message@, prefix@)
}
pub open spec fn inspection_generation_rule(recorded: Option<u64>, handle: &[u8], result: InspectionGeneration) -> bool {
    match result {
        InspectionGeneration::Recorded(generation) => recorded == Some(generation),
        InspectionGeneration::Discover { no_list } => recorded.is_none()
            && no_list == prefix_matches(handle@, b"agent-sandbox:"@),
    }
}

pub open spec fn first_observed_handle_rule(handles: &[&str], requested: &str, result: Option<usize>) -> bool {
    let before = match result {
        Some(index) => index as int,
        None => handles@.len() as int,
    };
    (forall|i: int| 0 <= i < before ==> #[trigger] handles@[i]@ != requested@)
        && match result {
            Some(index) => index < handles@.len() && handles@[index as int]@ == requested@,
            None => true,
        }
}

pub open spec fn fresh_open_recheck_rule(failure: FreshOpenFailure<'_>, result: bool) -> bool {
    result == match failure {
        FreshOpenFailure::AccessRevoked => true,
        FreshOpenFailure::Unavailable(message) => prefix_matches(message@, b"unknown runtime "@),
        FreshOpenFailure::Rejected(message) => prefix_matches(message@, b"runtime_mutation_identity:"@),
        FreshOpenFailure::Other => false,
    }
}
pub open spec fn bound_process_rule(home_required: bool, process: Option<Result<bool, ()>>, result: BoundProcessVerdict) -> bool {
    let verified = process is Some && process->Some_0 is Ok;
    match result {
        BoundProcessVerdict::Ready => !home_required || verified && process->Some_0->Ok_0,
        BoundProcessVerdict::MissingStatus => home_required && process.is_none(),
        BoundProcessVerdict::InvalidIdentity => home_required && process is Some && process->Some_0 is Err,
        BoundProcessVerdict::Replaced => home_required && verified && !process->Some_0->Ok_0,
    }
}
pub open spec fn journal_home_matches(home: Option<&str>, evidence_home: &str) -> bool {
    home.is_some() && home.unwrap()@ == evidence_home@
}
pub open spec fn retained_journal_rule(home: Option<&str>, evidence_home: &str, enabled: bool, result: Option<bool>) -> bool {
    match result {
        Some(flag) => journal_home_matches(home, evidence_home) && flag == enabled,
        None => !journal_home_matches(home, evidence_home),
    }
}
pub open spec fn retained_pool_image_rule(pool_image: &str, binding_image: Option<&str>, result: &str) -> bool {
    &&& binding_image.is_some() ==> result@ == binding_image.unwrap()@
    &&& binding_image.is_none() ==> result@ == pool_image@
}
}
