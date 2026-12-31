verus! {
pub open spec fn recovery_source_binding_rule(runtime: &str, expected_runtime: &str, generation: Option<u64>, expected_generation: u64, boot: Option<&str>, expected_boot: &str, sandbox: &str, expected_sandbox: &str, result: bool) -> bool {
    result == (runtime@ == expected_runtime@ && generation == Some(expected_generation)
        && boot.is_some() && boot.unwrap()@ == expected_boot@ && sandbox@ == expected_sandbox@)
}
pub open spec fn recovery_source_observation_rule(runtime: &str, expected_runtime: &str, generation: u64, expected_generation: u64, sandbox: &str, expected_sandbox: &str, running: bool, result: bool) -> bool {
    result == (runtime@ == expected_runtime@ && generation == expected_generation && sandbox@ == expected_sandbox@ && running)
}
pub open spec fn recovery_source_home_rule(actual: &str, expected: &str, result: bool) -> bool {
    result == (actual@ == expected@)
}
pub open spec fn recovery_source_status_rule(boot: &str, original: &str, restore_pending: bool, result: RecoverySourceStatus) -> bool {
    match result {
        RecoverySourceStatus::Ready => boot@ == original@ && !restore_pending,
        RecoverySourceStatus::BootMismatch => boot@ != original@,
        RecoverySourceStatus::RestorePending => boot@ == original@ && restore_pending,
    }
}
pub open spec fn legacy_recovery_age_rule(now: u64, failed_at: u64, result: bool) -> bool {
    result == (now as int >= failed_at as int + 60)
}
pub open spec fn empty_recovery_evidence_rule(process_absent: bool, histories: usize, result: bool) -> bool {
    result == (process_absent && histories == 0)
}
pub open spec fn receiver_context_current_rule(context_matches: bool, original_expiry: i64, bound_expiry: i64, result: bool) -> bool {
    result == (context_matches && original_expiry <= bound_expiry)
}
pub open spec fn receiver_lease_live_rule(now: i64, expiry: i64, result: bool) -> bool {
    result == (now < expiry)
}
pub open spec fn revive_custody_estimate_rule(sample: i64, elapsed: i64, expiry: i64, deadline: i64, result: Option<i64>) -> bool {
    let time = sample as int + elapsed as int;
    let bounded = if time > i64::MAX as int { i64::MAX as int }
        else if time < i64::MIN as int { i64::MIN as int } else { time };
    match result {
        Some(now) => now as int == bounded && bounded < expiry as int && bounded < deadline as int,
        None => bounded >= expiry as int || bounded >= deadline as int,
    }
}

pub open spec fn recovery_diagnostic_matches_rule(scope: Option<&str>, sandbox: &str, matches: bool) -> bool {
    matches <==> (scope matches Some(id) && id@ == sandbox@)
}

pub open spec fn observe_legacy_recovery_generation_rule(legacy: bool, generation: u64, observed: Option<u64>) -> bool {
    &&& observed.is_some() <==> legacy
    &&& (observed matches Some(value) ==> value == generation)
}

pub open spec fn recovery_without_agents_rule(agents: usize, allowed: bool) -> bool {
    allowed <==> agents == 0
}

pub open spec fn recovery_conversation_id_rule(observed: Option<&str>, result: Result<&str, ()>) -> bool {
    match result {
        Ok(id) => observed == Some(id),
        Err(_) => observed.is_none(),
    }
}

pub open spec fn recovery_proof_diagnostic_rule(
    failure: Option<DirectStoreFailure>,
    result: RecoveryProofDiagnostic,
) -> bool {
    &&& (result is Success) <==> failure.is_none()
    &&& (result is Unavailable) <==> failure == Some(DirectStoreFailure::Unavailable)
    &&& (result is Ineligible) <==> failure.is_some() && failure != Some(DirectStoreFailure::Unavailable)
}
}
