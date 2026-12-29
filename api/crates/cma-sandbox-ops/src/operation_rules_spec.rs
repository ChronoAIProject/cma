verus! {
pub open spec fn replaced_runtime_rule(detail: &str, result: bool) -> bool {
    result == (detail@ == "bound runtime process was replaced; durable recovery is pending"@
        || detail@ == "retiring native runtime process was replaced"@)
}
pub open spec fn published_probe_rule(updated: u64, ready: u64, interval: u64, result: bool) -> bool {
    result == (interval == 0 || ready as int - updated as int >= interval as int)
}
pub open spec fn acquisition_delay_rule(sampled: bool, previous: Option<u64>, control: bool, result: u64) -> bool {
    let cap = if control { 4int } else { 30int };
    let expected = if previous.is_some() { 2 * previous.unwrap() as int } else { 2int };
    if !sampled { result == 0 }
    else { 2 <= result as int <= cap
        && (if expected <= 2 { result == 2 } else if expected >= cap { result as int == cap } else { result as int == expected }) }
}
pub open spec fn observation_progress_rule(original: (u64,u64), current: (u64,u64), result: bool) -> bool {
    result == (original.0 <= current.0 && original.1 <= current.1)
}
pub open spec fn cleanup_lease_rule(holder: &str, owner: &str, fence: u64, current_fence: u64, unexpired: bool, result: bool) -> bool {
    result == (holder@ == owner@ && fence > 0 && fence == current_fence && unexpired)
}
pub open spec fn batch_slot_rule(error_observed: bool, active: usize, limit: usize, result: bool) -> bool {
    result == (!error_observed && active < limit)
}
pub open spec fn binding_retry_rule(attempts: u32, result: u64) -> bool {
    (attempts <= 1 && result == 30)
    || (attempts == 2 && result == 60)
    || (attempts == 3 && result == 120)
    || (attempts == 4 && result == 240)
    || (attempts >= 5 && result == 300)
}
pub open spec fn direct_retry_rule(attempts: u32, result: u64) -> bool {
    (attempts <= 1 && result == 250)
    || (attempts == 2 && result == 500)
    || (attempts == 3 && result == 1000)
    || (attempts == 4 && result == 2000)
    || (attempts >= 5 && result == 5000)
}
pub open spec fn manual_update_rule(followup: Option<&str>, queued: Option<QueuedUpdate>, active: bool, paused: bool, in_flight: bool, retained: bool, result: ManualUpdate) -> bool {
    let pending = active && followup.is_some();
    let available = !in_flight && retained;
    let manual = queued.is_some() && !queued.unwrap().started && !queued.unwrap().failed && (active || paused);
    match result {
        ManualUpdate::Schedule { target, followup: is_followup } => available && (
            (pending && is_followup && target@ == followup.unwrap()@)
            || (!pending && !is_followup && manual && target@ == queued.unwrap().target@)),
        ManualUpdate::AlreadyActiveOrOpen => (pending && !available) || (!pending && queued.is_some() && (!available || !manual)),
        ManualUpdate::None => !pending && queued.is_none(),
    }
}
pub open spec fn runtime_hold_rule(class: &str, result: RuntimeHold) -> bool {
    match result {
        RuntimeHold::Startup => class@ == "agent_runtime_startup_hold"@,
        RuntimeHold::Ledger => class@ == "agent_runtime_ledger_hold"@,
        RuntimeHold::Other => class@ != "agent_runtime_startup_hold"@ && class@ != "agent_runtime_ledger_hold"@,
    }
}
pub open spec fn skill_locator_rule(bytes: usize, scheme: &str, host: bool, username_absent: bool, password_absent: bool, fragment_absent: bool, result: bool) -> bool {
    result == (bytes <= 2048 && scheme@ == "https"@ && host && username_absent && password_absent && fragment_absent)
}
pub open spec fn retire_binding_hold_rule(held_revision: u64, current_revision: u64, exact_owner: bool, handles: bool, volumes: bool, storage: bool, claims: bool, result: bool) -> bool {
    result == (held_revision <= current_revision && exact_owner && handles && volumes && storage && claims)
}
}
