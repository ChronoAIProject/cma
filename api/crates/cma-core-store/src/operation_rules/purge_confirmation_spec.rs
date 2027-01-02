verus! {

#[verifier::prophetic]
pub open spec fn purge_pair_answers<'a, L, R, F: FnOnce(&'a L, &'a R) -> bool>(
    left: &'a L, right: &'a R, same: F,
) -> bool {
    &&& same.requires((left, right))
    &&& exists |answer: bool| #[trigger] same.ensures((left, right), answer)
    &&& forall |a: bool, b: bool|
        #[trigger] same.ensures((left, right), a) && #[trigger] same.ensures((left, right), b) ==> a == b
}

pub open spec fn purge_header_bounds(header: &PurgeHeader<'_>) -> bool {
    header.operation@.len() > 0
        && 0 < header.observation_generation <= header.agent_revision
        && header.authority as int == header.agent_fence as int + 1
        && 0 < header.originating_fence <= header.agent_fence
}

#[verifier::prophetic]
pub open spec fn purge_header_result<'a, D, Same: FnOnce(&'a D, &'a D) -> bool>(
    observed: &'a D, settled: &'a D, header: &PurgeHeader<'_>, same: Same, valid: bool,
) -> bool {
    valid <==> same.ensures((observed, settled), true) && purge_header_bounds(header)
}

pub open spec fn purge_origin_result(origin: &PurgeOrigin<'_>, valid: bool) -> bool {
    valid <==> origin.stored_fence == origin.signed_fence
        && origin.receiver_sandbox@ == origin.agent_sandbox@
        && (origin.receiver_workspace matches Some(workspace) && workspace@ == origin.agent_workspace@)
        && origin.home@.len() > 0 && origin.boot@.len() > 0
}

pub open spec fn purge_boot_result(observed: &str, expected: &str, runtime: &str, valid: bool) -> bool {
    valid <==> observed@ == expected@ && runtime@.len() > 0
}

pub open spec fn purge_runtime_result(observed: &str, expected: &str, generation: u64, valid: bool) -> bool {
    valid <==> observed@ == expected@ && generation > 0
}

pub open spec fn purge_generation_result(observed: i64, expected: i64, epoch: i64, valid: bool) -> bool {
    valid <==> observed == expected && epoch > 0
}

pub open spec fn purge_field_result(field: PurgeField<'_>, valid: bool) -> bool {
    valid <==> match field {
        PurgeField::OwnerEpoch { observed, expected } => observed == expected,
        PurgeField::OwnerMember(member) => member@.len() > 0,
        PurgeField::ActionKey { observed, expected } => observed@ == expected@,
        PurgeField::AuthorityFence { observed, expected } => observed == expected,
        PurgeField::Kind(kind) => kind@ == "agent_slot"@,
        PurgeField::Slot { observed, expected } => observed@ == expected@,
        PurgeField::SurvivingProcesses(count) => count == 0,
    }
}

pub open spec fn purge_log_position<K>(log: &PurgeLog<'_, K>) -> bool {
    log.agent@ == log.expected_agent@ && 0 < log.sequence <= log.last_sequence
}

#[verifier::prophetic]
pub open spec fn purge_log_answers<'a, K, Same: FnOnce(&'a K, &'a K) -> bool>(
    log: &PurgeLog<'a, K>, same: Same,
) -> bool {
    purge_log_position(log) ==> purge_pair_answers(log.kind, log.expected_kind, same)
}

#[verifier::prophetic]
pub open spec fn purge_log_result<'a, K, Same: FnOnce(&'a K, &'a K) -> bool>(
    log: &PurgeLog<'a, K>, same: Same, valid: bool,
) -> bool {
    valid <==> purge_log_position(log) && same.ensures((log.kind, log.expected_kind), true)
}

pub open spec fn purge_event_position<K, A>(event: &PurgeEvent<'_, K, A>) -> bool {
    event.sandbox@ == event.expected_sandbox@ && event.sequence > 0
}

#[verifier::prophetic]
pub open spec fn purge_event_answers<'a, K, A, Match: FnOnce(&'a K, &'a A) -> bool>(
    event: &PurgeEvent<'a, K, A>, matches_kind: Match,
) -> bool {
    purge_event_position(event) ==> purge_pair_answers(event.kind, event.agent, matches_kind)
}

#[verifier::prophetic]
pub open spec fn purge_event_result<'a, K, A, Match: FnOnce(&'a K, &'a A) -> bool>(
    event: &PurgeEvent<'a, K, A>, matches_kind: Match, valid: bool,
) -> bool {
    valid <==> purge_event_position(event) && matches_kind.ensures((event.kind, event.agent), true)
}

#[verifier::prophetic]
pub open spec fn purge_failure_time_result<'a, C, Same: FnOnce(&'a C, &'a C) -> bool>(
    code: &'a C, expected_code: &'a C, same: Same,
    failure_at: &String, log_at: &str, event_at: &str, result: Option<String>,
) -> bool {
    let valid = same.ensures((code, expected_code), true) && failure_at@ == log_at@ && failure_at@ == event_at@;
    &&& (result is Some <==> valid)
    &&& (valid ==> result == Some(*failure_at))
}

}
