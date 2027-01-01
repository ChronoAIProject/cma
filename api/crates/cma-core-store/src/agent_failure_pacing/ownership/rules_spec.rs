verus! {

pub open spec fn hold_text(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(text) => Some(text@), None => None }
}

// Any lifecycle work of the Sandbox may change the runtime, so it ends the hold.
pub open spec fn hold_eligible_rule(agent: &HoldAgent, sandbox: &HoldSandbox, result: bool) -> bool {
    result <==> {
        &&& agent.reattachable && !agent.deleted
        &&& agent.sandbox@ == sandbox.id@ && agent.owner@ == sandbox.owner@
        &&& sandbox.status is Active && sandbox.runtime && !sandbox.operation
        &&& !sandbox.checkpoint_capture && !sandbox.runtime_update && !sandbox.runtime_provision
        &&& !sandbox.suspended_runtime && !sandbox.home_recovery && !sandbox.unpublished_recovery
        &&& !sandbox.archive_pending
    }
}

pub open spec fn hold_key_valid_rule(
    text_bytes: &[usize], boot_bytes: Option<usize>, numbers: &HoldNumbers, result: bool,
) -> bool {
    result <==> {
        &&& forall |i: int| 0 <= i < text_bytes@.len() ==> 1 <= #[trigger] text_bytes@[i] <= 512
        &&& boot_bytes matches Some(bytes) ==> 1 <= bytes <= 512
        &&& numbers.provision_generation matches Some(generation) ==> generation > 0
        &&& numbers.generation > 0 && numbers.command_generation >= 0 && numbers.high_water >= 0
        &&& 0 <= numbers.attempts <= 0xffff_ffff
    }
}

pub open spec fn hold_key_matches_rule(current: &HoldKey, stored: &HoldKey, result: bool) -> bool {
    result <==> {
        &&& current.owner@ == stored.owner@ && current.sandbox@ == stored.sandbox@
        &&& current.workspace@ == stored.workspace@ && current.worktree@ == stored.worktree@
        &&& current.conversation@ == stored.conversation@ && current.ready_at@ == stored.ready_at@
        &&& current.runtime_id@ == stored.runtime_id@ && current.runtime_version@ == stored.runtime_version@
        &&& current.bound_at@ == stored.bound_at@ && hold_text(current.boot_id) == hold_text(stored.boot_id)
        &&& current.numbers == stored.numbers
    }
}

pub open spec fn hold_shape_rule(fields: usize, key_fields: usize, bytes: usize, result: bool) -> bool {
    result <==> fields == 11 && key_fields == 15 && bytes <= 4096
}

pub open spec fn hold_hint_valid_rule(
    hint: &HoldHint, owner_protocol: i64, receiver_lease_ms: i64, result: bool,
) -> bool {
    result <==> {
        &&& hint.version == 1 && hint.classifier == 1
        &&& hint.owner_protocol == owner_protocol && hint.receiver_lease_ms == receiver_lease_ms
        &&& hint.owner_epoch > 0 && hint.claimed_revision > 0
        &&& hint.until_ms as int - hint.observed_at_ms as int == 60_000
    }
}

pub open spec fn hold_observation_rule(text: &[u8], canonical: bool, result: bool) -> bool {
    result <==> crate::rules::lower_hex_rule(text@, true) || canonical
}

pub open spec fn hold_hint_accepted_rule(
    hint: &HoldHint, owner_protocol: i64, receiver_lease_ms: i64, observation: bool, key: bool, result: bool,
) -> bool {
    result <==> {
        &&& hold_hint_valid_rule(hint, owner_protocol, receiver_lease_ms, true)
        &&& observation
        &&& key
    }
}

pub open spec fn hold_time_rule(observed_at_ms: i64, until_ms: i64, now_ms: i64, result: HoldTime) -> bool {
    match result {
        HoldTime::Expired => until_ms <= now_ms,
        HoldTime::Held => observed_at_ms <= now_ms < until_ms,
        HoldTime::Future => now_ms < until_ms && now_ms < observed_at_ms,
    }
}

}
