verus! {

pub open spec fn bot_job_effect_rule(job: Option<BotJob>, result: &Option<JobEffect>) -> bool {
    match result {
        None => job.is_none(),
        Some(JobEffect::Create) => job matches Some(BotJob::Create),
        Some(JobEffect::Cleanup) => job matches Some(BotJob::Cleanup | BotJob::Delete),
        Some(JobEffect::Configure { enabled }) => if *enabled { job matches Some(BotJob::Enable) } else { job matches Some(BotJob::Disable) },
        Some(JobEffect::Rotate) => job matches Some(BotJob::Rotate),
    }
}

pub open spec fn bot_credential_slot_rule(rotate: bool, result: CredentialSlot) -> bool {
    (result is Replacement) <==> rotate
}

pub open spec fn bot_rotation_fresh_rule(step: Option<&str>, result: bool) -> bool {
    result <==> (step matches Some(value) && value@ == "admitted"@)
}

pub open spec fn bot_cleanup_deleted_rule(job: Option<BotJob>, result: bool) -> bool {
    result <==> (job matches Some(BotJob::Delete))
}

pub open spec fn bot_disabled_route_lookup_rule(state: BotDeliveryState, connection: Option<&str>, result: Option<&str>) -> bool {
    match result {
        Some(step) => state is Disabled && connection.is_none() && step@ == "read_retained_route_key"@,
        None => !(state is Disabled) || connection.is_some(),
    }
}

pub open spec fn bot_cleanup_route_key_rule(role: BotKeyPurpose, key: &str, result: Option<&str>) -> bool {
    match result {
        Some(kept) => role is Route && kept@ == key@,
        None => role is Agent,
    }
}

pub open spec fn bot_cleanup_confirmed_rule(channel_present: bool, key_count: Option<usize>, result: bool) -> bool {
    !result <==> channel_present || key_count != Some(0)
}

pub open spec fn bot_run_start_rule(pending: bool, result: BotRunStart) -> bool {
    (result is RunPending) <==> pending
}

pub open spec fn bot_requires_relay_rule(connection: Option<&str>, result: bool) -> bool {
    !result <==> connection.is_some()
}

}
