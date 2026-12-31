verus! {
pub open spec fn relative_create_retry_rule<Delay, Wake>(failure: &PhaseBError<Delay, Wake>, accepted: bool) -> bool {
    accepted <==> (*failure) is RetryAfter
}

pub open spec fn cold_home_unpublished_rule(confirmed: Option<bool>, accepted: bool) -> bool {
    accepted <==> confirmed == Some(false)
}

pub open spec fn cold_home_wake_rule(readiness: ColdHomeReadiness, class: Option<&str>, delay_nanos: u128, wake: ColdHomeWake) -> bool {
    match wake {
        ColdHomeWake::FromStart => readiness is Other || class is None,
        ColdHomeWake::FromObservation { class: selected, delay_nanos: capped } =>
            readiness is Pending && class == Some(selected) && capped <= 1_000_000_000 && capped as int <= delay_nanos as int
            && (capped as int == delay_nanos as int || capped == 1_000_000_000),
    }
}

pub open spec fn initial_native_home_rule(f: InitialNativeHome, result: bool) -> bool {
    let untouched_runtime = !f.runtime && !f.suspended && !f.retirement && !f.interruption
        && !f.home_recovery && !f.unpublished_recovery && !f.runtime_update && f.runtime_high_water <= 1;
    let untouched_credential = f.credential_generation == 0 && !f.credential_delivered && !f.credential_pending && !f.credential_current;
    result == (f.provisioning_execution && untouched_runtime && untouched_credential && f.retained_native_claim && f.native_vct)
}
pub open spec fn initial_native_class_rule(enabled: bool, attempt: u32, eligible: bool, machine: bool, result: Option<&str>) -> bool {
    let admitted = enabled && attempt < 5 && eligible;
    if !admitted { result.is_none() } else {
        result.is_some() && (if machine { result.unwrap()@ == "machine"@ } else { result.unwrap()@ == "plain"@ })
    }
}
pub open spec fn initial_home_recheck_rule(enabled: bool, retry: bool, receipt_absent: bool, claim_assigned: bool, result: bool) -> bool {
    result == (enabled && retry && receipt_absent && claim_assigned)
}
}
